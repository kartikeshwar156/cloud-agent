//! End-to-end tests of the control plane against a fake host agent and a real Postgres.
//!
//! Needs `CA_TEST_DATABASE_URL`: a URL of a Postgres role that may CREATE DATABASE, e.g.
//! `postgres://postgres@127.0.0.1:5432/postgres`. Each test creates its own database named `ca_test_*` (safe to drop afterwards).
//! Without it, these tests print SKIPPED and pass.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use api::{Config, Running};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use proto::{CreateVmRequest, LogsResponse, VmInfo};
use serde_json::{json, Value};
use sqlx::{Connection, PgConnection};

// ---------------------------------------------------------------- fake host agent

#[derive(Default)]
struct Fake {
    vms: BTreeMap<String, VmInfo>,
    next_index: u8,
    /// When set, POST /vms fails with this message.
    fail_create: Option<String>,
    /// The last create request (to check env, start command, ...).
    last_create: Option<CreateVmRequest>,
}

type FakeState = Arc<Mutex<Fake>>;

fn vm_info(id: &str, index: u8, port: Option<u16>) -> VmInfo {
    VmInfo {
        id: id.into(),
        index,
        tap: format!("fc-tap{index}"),
        host_ip: format!("172.16.{index}.1"),
        guest_ip: format!("172.16.{index}.2"),
        guest_mac: format!("06:00:AC:10:{index:02X}:02"),
        port,
        pid: Some(1000 + index as u32),
        state: "running".into(),
        work_dir: format!("/tmp/{id}"),
    }
}

async fn spawn_fake_hostagent() -> (String, FakeState) {
    let fake: FakeState = Arc::default();
    let app = Router::new()
        .route(
            "/vms",
            get(|State(f): State<FakeState>| async move {
                Json(f.lock().unwrap().vms.values().cloned().collect::<Vec<_>>())
            })
            .post(|State(f): State<FakeState>, Json(req): Json<CreateVmRequest>| async move {
                let mut f = f.lock().unwrap();
                f.last_create = Some(req.clone());
                if let Some(msg) = f.fail_create.clone() {
                    return Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": msg }))));
                }
                if f.vms.contains_key(&req.id) {
                    return Err((StatusCode::CONFLICT, Json(json!({ "error": "exists" }))));
                }
                f.next_index += 1;
                let vm = vm_info(&req.id, f.next_index, req.port);
                f.vms.insert(req.id, vm.clone());
                Ok((StatusCode::CREATED, Json(vm)))
            }),
        )
        .route(
            "/vms/{id}",
            axum::routing::delete(|State(f): State<FakeState>, Path(id): Path<String>| async move {
                match f.lock().unwrap().vms.remove(&id) {
                    Some(_) => StatusCode::NO_CONTENT,
                    None => StatusCode::NOT_FOUND,
                }
            }),
        )
        .route(
            "/vms/{id}/logs",
            get(|State(f): State<FakeState>, Path(id): Path<String>| async move {
                if !f.lock().unwrap().vms.contains_key(&id) {
                    return Err(StatusCode::NOT_FOUND);
                }
                Ok(Json(LogsResponse { id: id.clone(), lines: vec![format!("console of {id}")] }))
            }),
        )
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (url, fake)
}

// ---------------------------------------------------------------- harness

static DB_COUNTER: AtomicU32 = AtomicU32::new(0);

/// Creates a fresh database; returns its URL. None when CA_TEST_DATABASE_URL is unset.
async fn fresh_database() -> Option<String> {
    let Ok(admin) = std::env::var("CA_TEST_DATABASE_URL") else {
        eprintln!("SKIPPED: set CA_TEST_DATABASE_URL to run control-plane tests");
        return None;
    };
    let name = format!("ca_test_{}_{}", std::process::id(), DB_COUNTER.fetch_add(1, Ordering::SeqCst));
    let mut conn = PgConnection::connect(&admin).await.expect("connect to CA_TEST_DATABASE_URL");
    sqlx::query(&format!("DROP DATABASE IF EXISTS {name}")).execute(&mut conn).await.unwrap();
    sqlx::query(&format!("CREATE DATABASE {name}")).execute(&mut conn).await.unwrap();
    let (base, _) = admin.rsplit_once('/').expect("URL ends in /dbname");
    Some(format!("{base}/{name}"))
}

struct Harness {
    api: String,
    http: reqwest::Client,
    fake: FakeState,
    fake_url: String,
    db_url: String,
    running: Running,
}

fn config(db_url: &str, hostagent_url: &str, workers: usize) -> Config {
    Config {
        listen: "127.0.0.1:0".into(),
        hostagent_url: hostagent_url.into(),
        database_url: db_url.into(),
        apps_domain: Some("apps.test".into()),
        api_token: None,
        services: Default::default(),
        deploy_workers: workers,
        // Tests call /admin/reconcile themselves.
        reconcile_interval: Duration::from_secs(3600),
    }
}

async fn serve(cfg: Config) -> (String, Running) {
    let running = api::start(cfg).await.expect("control plane starts");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let router = api::routes::router(running.state.clone());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (url, running)
}

async fn harness(workers: usize) -> Option<Harness> {
    let db_url = fresh_database().await?;
    let (fake_url, fake) = spawn_fake_hostagent().await;
    let (api, running) = serve(config(&db_url, &fake_url, workers)).await;
    Some(Harness { api, http: reqwest::Client::new(), fake, fake_url, db_url, running })
}

impl Harness {
    async fn call(&self, method: reqwest::Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let mut req = self.http.request(method, format!("{}{path}", self.api));
        if let Some(b) = body {
            req = req.json(&b);
        }
        let resp = req.send().await.unwrap();
        let status = StatusCode::from_u16(resp.status().as_u16()).unwrap();
        let text = resp.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    async fn get(&self, path: &str) -> (StatusCode, Value) {
        self.call(reqwest::Method::GET, path, None).await
    }

    async fn post(&self, path: &str, body: Value) -> (StatusCode, Value) {
        self.call(reqwest::Method::POST, path, Some(body)).await
    }

    async fn create_hello(&self, name: &str) {
        let (s, v) = self.post("/projects", json!({ "name": name, "path": example_path() })).await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
    }

    /// Queues a deploy and returns its id.
    async fn deploy(&self, name: &str) -> String {
        let (s, v) = self.post(&format!("/projects/{name}/deploy"), json!({})).await;
        assert_eq!(s, StatusCode::ACCEPTED, "{v}");
        assert_eq!(v["status"], "queued");
        v["id"].as_str().unwrap().to_string()
    }

    async fn wait_settled(&self, name: &str, id: &str) -> Value {
        for _ in 0..100 {
            let (s, v) = self.get(&format!("/projects/{name}/deployments/{id}")).await;
            assert_eq!(s, StatusCode::OK, "{v}");
            if !matches!(v["status"].as_str(), Some("queued" | "provisioning" | "booting")) {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("deployment {id} did not settle");
    }

    fn vm_ids(&self) -> Vec<String> {
        self.fake.lock().unwrap().vms.keys().cloned().collect()
    }
}

fn example_path() -> String {
    let p = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples/hello-python");
    std::fs::canonicalize(p).unwrap().to_string_lossy().into_owned()
}

// ---------------------------------------------------------------- tests

#[tokio::test]
async fn deploy_runs_in_background_and_replaces_the_previous_vm() {
    let Some(h) = harness(2).await else { return };
    h.create_hello("hello").await;

    let first = h.deploy("hello").await;
    let d = h.wait_settled("hello", &first).await;
    assert_eq!(d["status"], "running", "{d}");
    assert_eq!(d["host"], "local");
    assert_eq!(d["vm"]["id"], first.as_str());
    assert_eq!(d["internal_url"], "http://172.16.1.2:8000");
    assert_eq!(d["public_url"], "https://hello.apps.test");
    // hello-python needs postgres; with no admin URL configured it is reported, not faked.
    assert_eq!(d["services"][0]["kind"], "postgres");
    assert_eq!(d["services"][0]["ready"], false);
    let sent = h.fake.lock().unwrap().last_create.clone().unwrap();
    assert_eq!(sent.start_command.as_deref(), Some("python3 app.py"));
    assert_eq!(h.vm_ids(), vec![first.clone()]);

    let (_, p) = h.get("/projects/hello").await;
    assert_eq!(p["deployment"]["id"], first.as_str());

    // Redeploy: the old VM is replaced, history keeps both.
    tokio::time::sleep(Duration::from_millis(5)).await; // distinct millisecond id
    let second = h.deploy("hello").await;
    assert_eq!(h.wait_settled("hello", &second).await["status"], "running");
    assert_eq!(h.vm_ids(), vec![second.clone()]);
    let (_, history) = h.get("/projects/hello/deployments").await;
    let statuses: Vec<&str> = history.as_array().unwrap().iter().map(|d| d["status"].as_str().unwrap()).collect();
    assert_eq!(statuses, vec!["running", "stopped"]);
    assert_eq!(history[0]["id"], second.as_str());

    // Logs come from the current VM.
    let (s, logs) = h.get("/projects/hello/logs").await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(logs["lines"][0], format!("console of {second}"));

    // Stop: VM gone, project has no deployment, history says stopped.
    let (s, _) = h.call(reqwest::Method::DELETE, "/projects/hello/deploy", None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(h.vm_ids().is_empty());
    let (_, p) = h.get("/projects/hello").await;
    assert!(p["deployment"].is_null());
    let (_, history) = h.get("/projects/hello/deployments").await;
    assert_eq!(history[0]["status"], "stopped");

    // Delete: project and its history are gone.
    let (s, _) = h.call(reqwest::Method::DELETE, "/projects/hello", None).await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert_eq!(h.get("/projects/hello").await.0, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_failed_boot_is_recorded_with_its_error() {
    let Some(h) = harness(1).await else { return };
    h.create_hello("broken").await;
    h.fake.lock().unwrap().fail_create = Some("firecracker exploded".into());

    let id = h.deploy("broken").await;
    let d = h.wait_settled("broken", &id).await;
    assert_eq!(d["status"], "failed");
    assert!(d["error"].as_str().unwrap().contains("firecracker exploded"), "{d}");
    let (_, p) = h.get("/projects/broken").await;
    assert!(p["deployment"].is_null());

    // The job is recorded as failed too, with the same error.
    let (state, err): (String, Option<String>) =
        sqlx::query_as("SELECT state, last_error FROM jobs WHERE payload->>'deployment_id' = $1")
            .bind(&id)
            .fetch_one(&h.running.state.db)
            .await
            .unwrap();
    assert_eq!(state, "failed");
    assert!(err.unwrap().contains("firecracker exploded"));
}

#[tokio::test]
async fn projects_and_deployments_survive_a_restart() {
    let Some(h) = harness(1).await else { return };
    h.create_hello("keep").await;
    let id = h.deploy("keep").await;
    assert_eq!(h.wait_settled("keep", &id).await["status"], "running");

    // A second control plane on the same database (the first one's tasks are stopped).
    let Harness { db_url, fake_url, running, .. } = h;
    drop(running);
    let (api2, _running2) = serve(config(&db_url, &fake_url, 1)).await;
    let p: Value = reqwest::get(format!("{api2}/projects/keep")).await.unwrap().json().await.unwrap();
    assert_eq!(p["name"], "keep");
    assert_eq!(p["deployment"]["id"], id.as_str());
    assert_eq!(p["deployment"]["status"], "running");
    assert_eq!(p["manifest"]["runtime"], "python");
}

#[tokio::test]
async fn reconcile_marks_lost_vms_and_removes_leftovers() {
    let Some(h) = harness(1).await else { return };
    h.create_hello("rec").await;
    let old = h.deploy("rec").await;
    h.wait_settled("rec", &old).await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    let new = h.deploy("rec").await;
    assert_eq!(h.wait_settled("rec", &new).await["status"], "running");

    {
        let mut f = h.fake.lock().unwrap();
        f.vms.remove(&new); // the running VM vanished (host rebooted, crashed, ...)
        f.vms.insert(old.clone(), vm_info(&old, 50, Some(8000))); // a stopped one came back
        f.vms.insert("manual-test".into(), vm_info("manual-test", 51, None)); // made by hand
    }
    let (s, r) = h.post("/admin/reconcile", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["lost"], json!([new]));
    assert_eq!(r["removed"], json!([old]));
    assert_eq!(r["unknown"], json!(["manual-test"]));
    assert_eq!(h.vm_ids(), vec!["manual-test".to_string()], "unknown VMs are left alone");

    let d = h.wait_settled("rec", &new).await;
    assert_eq!(d["status"], "failed");
    assert!(d["error"].as_str().unwrap().contains("no longer on host"));
    let (_, p) = h.get("/projects/rec").await;
    assert!(p["deployment"].is_null());

    // An exited VM is also a lost deployment; its VM is kept so the logs can be read.
    let id = h.deploy("rec").await;
    h.wait_settled("rec", &id).await;
    h.fake.lock().unwrap().vms.get_mut(&id).unwrap().state = "exited".into();
    let (_, r) = h.post("/admin/reconcile", json!({})).await;
    assert_eq!(r["lost"], json!([id]));
    assert!(h.vm_ids().contains(&id));
    assert_eq!(h.get("/projects/rec/logs").await.0, StatusCode::OK);
}

#[tokio::test]
async fn queued_deploys_are_cancelled_by_newer_ones_and_interrupted_jobs_resume() {
    let Some(h) = harness(0).await else { return }; // no workers: jobs stay queued
    h.create_hello("q").await;
    let a = h.deploy("q").await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    let b = h.deploy("q").await;
    assert_eq!(h.get(&format!("/projects/q/deployments/{a}")).await.1["status"], "cancelled");
    assert_eq!(h.get(&format!("/projects/q/deployments/{b}")).await.1["status"], "queued");

    // Only one job per project may run at a time, whatever the number of workers.
    let db = h.running.state.db.clone();
    sqlx::query("INSERT INTO jobs (kind, project, payload) VALUES ('deploy', 'q', '{}')")
        .execute(&db)
        .await
        .unwrap();
    let claimed = api::jobs::claim(&db).await.unwrap().expect("one job claimable");
    assert_eq!(claimed.payload["deployment_id"], b.as_str());
    assert!(api::jobs::claim(&db).await.unwrap().is_none(), "second job of the same project waits");
    sqlx::query("DELETE FROM jobs WHERE payload = '{}'").execute(&db).await.unwrap();

    // Simulate a crash in the middle of booting, then restart with a worker.
    sqlx::query("UPDATE deployments SET status = 'booting' WHERE id = $1").bind(&b).execute(&db).await.unwrap();
    let Harness { db_url, fake_url, fake, running, http, .. } = h;
    drop(running);
    let (api2, running2) = serve(config(&db_url, &fake_url, 1)).await;
    let h2 = Harness { api: api2, http, fake, fake_url, db_url, running: running2 };
    let d = h2.wait_settled("q", &b).await;
    assert_eq!(d["status"], "running", "{d}");
    assert_eq!(h2.vm_ids(), vec![b]);
}

#[tokio::test]
async fn bad_requests_are_rejected_before_queueing() {
    let Some(h) = harness(1).await else { return };
    h.create_hello("v").await;
    let (s, _) = h.post("/projects", json!({ "name": "v", "path": example_path() })).await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (s, _) = h.post("/projects", json!({ "name": "Bad_Name", "path": example_path() })).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, _) = h.post("/projects/nope/deploy", json!({})).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, _) = h.post("/projects/v/deploy", json!({ "mem_mib": 64 })).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // A directory with nothing to run has no start command.
    let empty = std::env::temp_dir().join(format!("ca-empty-{}", std::process::id()));
    std::fs::create_dir_all(&empty).unwrap();
    let (s, _) = h.post("/projects", json!({ "name": "empty", "path": empty })).await;
    assert_eq!(s, StatusCode::CREATED);
    let (s, v) = h.post("/projects/empty/deploy", json!({})).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    assert!(v["error"].as_str().unwrap().contains("start command"));
    let (s, _) = h.get("/projects/v/deployments/v-123").await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let _ = std::fs::remove_dir_all(empty);
}
