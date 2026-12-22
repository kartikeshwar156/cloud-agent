//! End-to-end tests of the control plane against a fake host agent and a real Postgres.
//!
//! Needs `CA_TEST_DATABASE_URL`: a URL of a Postgres role that may CREATE DATABASE, e.g.
//! `postgres://postgres@127.0.0.1:5432/postgres`. Each test creates its own database named `ca_test_*` (safe to drop afterwards).
//! Without it, these tests print SKIPPED and pass.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use api::{Config, Running};
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{any, delete, get, post};
use axum::{Json, Router};
use proto::{
    BackupInfo, BuildRequest, BuildResult, CreateBackupRequest, CreateVmRequest, LogsResponse, ReadyResponse,
    ResizeVolumeRequest, RestoreResult, StopAllResult, VmInfo, VolumeInfo, VolumeRequest, WorkloadKind,
};
use serde_json::{json, Value};
use sqlx::{Connection, PgConnection};

// ---------------------------------------------------------------- fake host agent

/// The analyzer's build command for examples/python-fastapi-postgres.
const PY_BUILD: &str = "python3 -m venv .venv && .venv/bin/pip install -r requirements.txt";

#[derive(Default)]
struct Fake {
    vms: BTreeMap<String, VmInfo>,
    next_index: u8,
    /// When set, POST /vms fails with this message.
    fail_create: Option<String>,
    /// When set, POST /vms answers this status and body (e.g. a coded error).
    create_error: Option<(u16, Value)>,
    /// The last create request (to check env, start command, ...).
    last_create: Option<CreateVmRequest>,
    /// Every build request, in order.
    builds: Vec<BuildRequest>,
    /// The build command fails (exit code 1).
    fail_build: bool,
    /// Successful builds not booted yet. Booting one uses it up, like the real host agent.
    artifacts: BTreeSet<String>,
    ready: ReadyMode,
    ready_calls: u32,
    volumes: BTreeMap<String, VolumeInfo>,
    /// Every successful POST /vms, in order: (id, request).
    created: Vec<(String, CreateVmRequest)>,
    /// Images that are "not installed": creating a VM from one fails with image_missing.
    missing_images: BTreeSet<String>,
    /// Newest last.
    backups: Vec<BackupInfo>,
    /// Stops and starts of VMs, in order, e.g. `stop shop-123`.
    switches: Vec<String>,
    /// Database VMs never become ready.
    services_never_ready: bool,
    /// Every app VM reports that its app ran out of memory.
    out_of_memory: bool,
    /// When set, DELETE /vms/{id} of a database VM answers only after this is notified; the VM
    /// is off the list at once, like on the real host agent while the guest shuts down.
    hold_vm_delete: Option<Arc<tokio::sync::Notify>>,
    /// DELETE /volumes/{id} fails.
    fail_volume_delete: bool,
}

impl Fake {
    /// The VM that has the volume now. A stopped VM gave it back.
    fn holder(&self, volume: &str) -> Option<String> {
        let has = |v: &&VmInfo| v.state != "stopped" && v.volumes.iter().any(|x| x == volume);
        self.vms.values().find(has).map(|v| v.id.clone())
    }

    fn volume(&self, id: &str) -> Option<VolumeInfo> {
        let attached_to = self.holder(id);
        self.volumes.get(id).cloned().map(|v| VolumeInfo { attached_to, ..v })
    }

    fn add_backup(&mut self, volume: &str, reason: &str) -> BackupInfo {
        let v = self.volumes[volume].clone();
        let b = BackupInfo {
            id: format!("{volume}-{}", 1000 + self.backups.len()),
            volume: volume.into(),
            reason: reason.into(),
            size_mib: v.size_mib,
            stored_bytes: 1 << 20,
            paused_ms: 5,
            created_at_unix: unix_now(),
            uuid: v.uuid,
        };
        self.backups.push(b.clone());
        b
    }

    fn creates_of(&self, id: &str) -> usize {
        self.created.iter().filter(|(i, _)| i == id).count()
    }

    fn create_req(&self, id: &str) -> CreateVmRequest {
        self.created.iter().rev().find(|(i, _)| i == id).map(|(_, r)| r.clone()).expect("created")
    }
}

#[derive(Default, Clone, Copy)]
enum ReadyMode {
    /// Healthy at once (web: port open; worker: active, no restarts).
    #[default]
    Ready,
    /// The port never opens / the worker is never active.
    Never,
    /// The VM process is gone.
    Exited,
    /// Active, but systemd restarts it on every probe.
    Crashloop,
}

type FakeState = Arc<Mutex<Fake>>;

type FakeError = (StatusCode, Json<Value>);

fn refuse(status: StatusCode, msg: impl Into<String>) -> FakeError {
    (status, Json(json!({ "error": msg.into() })))
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

fn vm_info(id: &str, index: u8, port: Option<u16>) -> VmInfo {
    VmInfo {
        id: id.into(),
        kind: if port.is_some() { WorkloadKind::Web } else { WorkloadKind::Worker },
        durable: false,
        volumes: vec![],
        restarts: 0,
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

fn volume_info(id: &str, size_mib: u32) -> VolumeInfo {
    VolumeInfo {
        id: id.into(),
        size_mib,
        uuid: format!("uuid-{id}"),
        path: format!("/volumes/{id}.ext4"),
        attached_to: None,
        created_at_unix: unix_now(),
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
                if let Some((status, body)) = f.create_error.clone() {
                    return Err((StatusCode::from_u16(status).unwrap(), Json(body)));
                }
                if f.vms.contains_key(&req.id) {
                    return Err((StatusCode::CONFLICT, Json(json!({ "error": "exists" }))));
                }
                if let Some(image) = req.image.as_ref().filter(|i| f.missing_images.contains(*i)) {
                    let body = json!({
                        "error": format!("runtime image {image} is not installed on this host; build it with `sudo images/build-runtime.sh {image}`"),
                        "code": "image_missing",
                    });
                    return Err((StatusCode::UNPROCESSABLE_ENTITY, Json(body)));
                }
                for m in &req.volumes {
                    if !f.volumes.contains_key(&m.volume) {
                        return Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": format!("volume {} does not exist", m.volume) }))));
                    }
                    if let Some(vm) = f.holder(&m.volume) {
                        return Err(refuse(StatusCode::CONFLICT, format!("volume {} is attached to VM {vm}", m.volume)));
                    }
                }
                for l in &req.links {
                    if !f.vms.contains_key(&l.vm) {
                        return Err((StatusCode::INTERNAL_SERVER_ERROR, Json(json!({ "error": format!("link target VM {} does not exist", l.vm) }))));
                    }
                }
                if let Some(a) = &req.artifact {
                    if !f.artifacts.remove(a) {
                        let body = json!({ "error": format!("build artifact {a} does not exist"), "code": "artifact_missing" });
                        return Err((StatusCode::UNPROCESSABLE_ENTITY, Json(body)));
                    }
                }
                let used: BTreeSet<u8> = f.vms.values().map(|v| v.index).collect();
                let index = match req.index.filter(|i| !used.contains(i)) {
                    Some(i) => i,
                    None => {
                        f.next_index += 1;
                        while used.contains(&f.next_index) {
                            f.next_index += 1;
                        }
                        f.next_index
                    }
                };
                let port = if req.kind == WorkloadKind::Worker { None } else { req.port };
                let mut vm = vm_info(&req.id, index, port);
                vm.kind = req.kind;
                if req.id == "ca-storage" {
                    vm.guest_ip = "127.0.0.1".into(); // the fake Garage
                }
                vm.durable = req.durable;
                vm.volumes = req.volumes.iter().map(|m| m.volume.clone()).collect();
                f.vms.insert(req.id.clone(), vm.clone());
                f.created.push((req.id.clone(), req));
                Ok((StatusCode::CREATED, Json(vm)))
            }),
        )
        .route(
            "/builds",
            post(|State(f): State<FakeState>, Json(req): Json<BuildRequest>| async move {
                let mut f = f.lock().unwrap();
                f.builds.push(req.clone());
                let mut log = vec![format!("+ {}", req.command)];
                let result = if f.fail_build {
                    log.push("ERROR: No matching distribution found for nope==9.9".into());
                    BuildResult { id: req.id, ok: false, exit_code: Some(1), duration_ms: 1200, log, error: Some("build command exited with code 1".into()) }
                } else {
                    log.push("Successfully installed fastapi uvicorn psycopg2-binary".into());
                    f.artifacts.insert(req.id.clone());
                    BuildResult { id: req.id, ok: true, exit_code: Some(0), duration_ms: 3400, log, error: None }
                };
                Json(result)
            }),
        )
        .route(
            "/builds/{id}",
            delete(|State(f): State<FakeState>, Path(id): Path<String>| async move {
                if f.lock().unwrap().artifacts.remove(&id) { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
            }),
        )
        .route(
            "/vms/{id}/ready",
            get(|State(f): State<FakeState>, Path(id): Path<String>| async move {
                let mut f = f.lock().unwrap();
                let Some(vm) = f.vms.get(&id).cloned() else { return Err(StatusCode::NOT_FOUND) };
                f.ready_calls += 1;
                let mut r = ReadyResponse { id, ready: true, exited: false, app_restarts: Some(0), out_of_memory: f.out_of_memory, detail: "ok".into() };
                if vm.kind == WorkloadKind::Service {
                    if f.services_never_ready {
                        r.ready = false;
                        r.detail = "port 5432 is open; the service is still starting".into();
                    }
                    return Ok(Json(r));
                }
                match f.ready {
                    ReadyMode::Ready => {}
                    ReadyMode::Never => {
                        r.ready = false;
                        r.detail = format!("nothing answers on {}:{} yet (connection refused)", vm.guest_ip, vm.port.unwrap_or(0));
                    }
                    ReadyMode::Exited => {
                        r.ready = false;
                        r.exited = true;
                    }
                    ReadyMode::Crashloop => r.app_restarts = Some(f.ready_calls),
                }
                Ok(Json(r))
            }),
        )
        .route(
            "/vms/{id}",
            get(|State(f): State<FakeState>, Path(id): Path<String>| async move {
                f.lock().unwrap().vms.get(&id).cloned().map(Json).ok_or(StatusCode::NOT_FOUND)
            })
            .delete(|State(f): State<FakeState>, Path(id): Path<String>| async move {
                let (vm, hold) = {
                    let mut f = f.lock().unwrap();
                    (f.vms.remove(&id), f.hold_vm_delete.clone())
                };
                let Some(vm) = vm else { return StatusCode::NOT_FOUND };
                if let Some(hold) = hold.filter(|_| vm.durable) {
                    hold.notified().await;
                }
                StatusCode::NO_CONTENT
            }),
        )
        .route(
            "/admin/stop-all",
            post(|State(f): State<FakeState>| async move {
                let mut f = f.lock().unwrap();
                let stopped = std::mem::take(&mut f.vms).into_keys().collect();
                Json(StopAllResult { stopped, ..Default::default() })
            }),
        )
        .route(
            "/vms/{id}/stop",
            post(|State(f): State<FakeState>, Path(id): Path<String>| async move {
                let mut f = f.lock().unwrap();
                f.switches.push(format!("stop {id}"));
                let vm = f.vms.get_mut(&id).ok_or(StatusCode::NOT_FOUND)?;
                vm.state = "stopped".into();
                Ok::<_, StatusCode>(Json(vm.clone()))
            }),
        )
        .route(
            "/vms/{id}/start",
            post(|State(f): State<FakeState>, Path(id): Path<String>| async move {
                let mut f = f.lock().unwrap();
                f.switches.push(format!("start {id}"));
                let volumes = f.vms.get(&id).ok_or(refuse(StatusCode::NOT_FOUND, "no such VM"))?.volumes.clone();
                if let Some(vm) = volumes.iter().find_map(|v| f.holder(v)).filter(|vm| *vm != id) {
                    return Err(refuse(StatusCode::CONFLICT, format!("its volume is attached to VM {vm}")));
                }
                let vm = f.vms.get_mut(&id).unwrap();
                vm.state = "running".into();
                Ok(Json(vm.clone()))
            }),
        )
        .route(
            "/volumes",
            get(|State(f): State<FakeState>| async move {
                let f = f.lock().unwrap();
                Json(f.volumes.keys().filter_map(|id| f.volume(id)).collect::<Vec<_>>())
            })
            .post(|State(f): State<FakeState>, Json(req): Json<VolumeRequest>| async move {
                let mut f = f.lock().unwrap();
                if let Some(v) = f.volumes.get(&req.id) {
                    return (StatusCode::OK, Json(v.clone()));
                }
                let v = volume_info(&req.id, req.size_mib);
                f.volumes.insert(req.id, v.clone());
                (StatusCode::CREATED, Json(v))
            }),
        )
        .route(
            "/volumes/{id}/resize",
            post(|State(f): State<FakeState>, Path(id): Path<String>, Json(req): Json<ResizeVolumeRequest>| async move {
                let mut f = f.lock().unwrap();
                let v = f.volumes.get_mut(&id).ok_or(refuse(StatusCode::NOT_FOUND, "no such volume"))?;
                if req.size_mib < v.size_mib {
                    return Err(refuse(StatusCode::CONFLICT, "volumes can only grow"));
                }
                v.size_mib = req.size_mib;
                Ok(Json(f.volume(&id)))
            }),
        )
        .route(
            "/backups",
            get(|State(f): State<FakeState>| async move {
                Json(f.lock().unwrap().backups.iter().rev().cloned().collect::<Vec<_>>())
            })
            .post(|State(f): State<FakeState>, Json(req): Json<CreateBackupRequest>| async move {
                let mut f = f.lock().unwrap();
                if !f.volumes.contains_key(&req.volume) {
                    return Err(refuse(StatusCode::NOT_FOUND, "no such volume"));
                }
                Ok((StatusCode::CREATED, Json(f.add_backup(&req.volume, &req.reason))))
            }),
        )
        .route(
            "/backups/{id}",
            delete(|State(f): State<FakeState>, Path(id): Path<String>| async move {
                f.lock().unwrap().backups.retain(|b| b.id != id);
                StatusCode::NO_CONTENT
            }),
        )
        .route(
            "/backups/{id}/restore",
            post(|State(f): State<FakeState>, Path(id): Path<String>| async move {
                let mut f = f.lock().unwrap();
                let b = f.backups.iter().find(|b| b.id == id).cloned().ok_or(refuse(StatusCode::NOT_FOUND, "no such backup"))?;
                let previous = f.volumes.contains_key(&b.volume).then(|| f.add_backup(&b.volume, "pre-restore"));
                let size_mib = b.size_mib;
                f.volumes
                    .entry(b.volume.clone())
                    .and_modify(|v| v.size_mib = v.size_mib.max(size_mib))
                    .or_insert_with(|| volume_info(&b.volume, size_mib));
                let restarted_vm = f.holder(&b.volume);
                Ok::<_, FakeError>(Json(RestoreResult { restored: b, previous, restarted_vm }))
            }),
        )
        .route(
            "/volumes/{id}",
            get(|State(f): State<FakeState>, Path(id): Path<String>| async move {
                f.lock().unwrap().volume(&id).map(Json).ok_or(StatusCode::NOT_FOUND)
            })
            .delete(|State(f): State<FakeState>, Path(id): Path<String>| async move {
                let mut f = f.lock().unwrap();
                if f.fail_volume_delete {
                    return StatusCode::INTERNAL_SERVER_ERROR;
                }
                if f.holder(&id).is_some() {
                    return StatusCode::CONFLICT;
                }
                if f.volumes.remove(&id).is_some() { StatusCode::NO_CONTENT } else { StatusCode::NOT_FOUND }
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

// ---------------------------------------------------------------- fake Garage (storage VM)

#[derive(Default, Debug)]
struct FakeBucket {
    id: String,
    /// Key id -> may read and write.
    keys: BTreeSet<String>,
    max_size: Option<u64>,
    cors: bool,
    files: BTreeSet<String>,
}

#[derive(Default)]
struct FakeGarage {
    buckets: BTreeMap<String, FakeBucket>,
    /// Key id -> secret.
    keys: BTreeMap<String, String>,
    deleted_keys: BTreeSet<String>,
    made: usize,
    token: Option<String>,
    broken: bool,
}

type GarageState = Arc<Mutex<FakeGarage>>;

/// The admin API and the S3 API on one port. Like the real one, it never takes a deleted key's
/// id again and does not delete a bucket that still has files.
async fn fake_garage(
    State(g): State<GarageState>,
    req: axum::extract::Request,
) -> Result<String, (StatusCode, String)> {
    let (parts, body) = req.into_parts();
    let body = axum::body::to_bytes(body, 1 << 20).await.unwrap();
    let text = String::from_utf8(body.to_vec()).unwrap();
    let query = parts.uri.query().unwrap_or_default().to_string();
    let auth = parts.headers.get("authorization").map(|v| v.to_str().unwrap().to_string()).unwrap_or_default();
    let mut g = g.lock().unwrap();
    let err = |status: u16, code: &str| {
        Err((StatusCode::from_u16(status).unwrap(), json!({ "code": code, "message": format!("{code}!") }).to_string()))
    };
    if g.broken {
        return err(503, "Unavailable");
    }
    let param = |k: &str| query.split('&').find_map(|p| p.strip_prefix(&format!("{k}="))).unwrap_or_default().to_string();
    let Some(call) = parts.uri.path().strip_prefix("/v2/") else {
        // S3: /bucket?list-type=2 or ?delete=, signed with a key that may open the bucket.
        let name = parts.uri.path().trim_matches('/').to_string();
        let key = auth.split("Credential=").nth(1).and_then(|c| c.split('/').next()).unwrap_or_default().to_string();
        assert!(auth.starts_with("AWS4-HMAC-SHA256 ") && g.keys.contains_key(&key), "{auth}");
        let b = g.buckets.get_mut(&name).expect("bucket");
        assert!(b.keys.contains(&key), "{key} may not open {name}");
        if query.starts_with("delete=") {
            b.files.retain(|f| !text.contains(&format!("<Key>{}</Key>", f.replace('&', "&amp;"))));
            return Ok("<DeleteResult></DeleteResult>".into());
        }
        // Two at a time, so that emptying a bucket takes several rounds.
        let files: String = b.files.iter().take(2).map(|f| format!("<Key>{}</Key>", f.replace('&', "%26").replace(' ', "%20"))).collect();
        return Ok(format!("<ListBucketResult>{files}</ListBucketResult>"));
    };
    let token = auth.strip_prefix("Bearer ").expect("a token").to_string();
    assert_eq!(*g.token.get_or_insert(token.clone()), token, "always the same admin token");
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    let of = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    let show = |name: &str, b: &FakeBucket| {
        let keys: Vec<Value> = b.keys.iter().map(|k| json!({ "accessKeyId": k })).collect();
        json!({ "id": b.id, "globalAliases": [name], "keys": keys, "objects": b.files.len(), "bytes": b.files.len() * 10,
                "quotas": { "maxSize": b.max_size, "maxObjects": null } })
            .to_string()
    };
    match call {
        "ListBuckets" => Ok(json!(g.buckets.values().map(|b| json!({ "id": b.id })).collect::<Vec<_>>()).to_string()),
        "GetBucketInfo" => match g.buckets.get(&param("globalAlias")) {
            Some(b) => Ok(show(&param("globalAlias"), b)),
            None => err(404, "NoSuchBucket"),
        },
        "CreateBucket" => {
            g.made += 1;
            let b = FakeBucket { id: format!("b{}", g.made), ..Default::default() };
            let text = show(&of("globalAlias"), &b);
            g.buckets.insert(of("globalAlias"), b);
            Ok(text)
        }
        "GetKeyInfo" if g.keys.contains_key(&param("id")) => Ok("{}".into()),
        "GetKeyInfo" => err(404, "NoSuchAccessKey"),
        "ImportKey" => {
            let id = of("accessKeyId");
            if g.deleted_keys.contains(&id) || g.keys.contains_key(&id) {
                return err(409, "KeyAlreadyExists");
            }
            g.keys.insert(id, of("secretAccessKey"));
            Ok("{}".into())
        }
        "DeleteKey" => {
            let id = param("id");
            if g.keys.remove(&id).is_none() {
                return err(404, "NoSuchAccessKey");
            }
            g.buckets.values_mut().for_each(|b| {
                b.keys.remove(&id);
            });
            g.deleted_keys.insert(id);
            Ok(String::new())
        }
        "UpdateBucket" | "AllowBucketKey" | "DenyBucketKey" | "CleanupIncompleteUploads" | "DeleteBucket" => {
            let id = if v["bucketId"].is_null() { param("id") } else { of("bucketId") };
            let Some(name) = g.buckets.iter().find(|(_, b)| b.id == id).map(|(n, _)| n.clone()) else {
                return err(404, "NoSuchBucket");
            };
            let b = g.buckets.get_mut(&name).unwrap();
            match call {
                "UpdateBucket" => {
                    b.max_size = v["quotas"]["maxSize"].as_u64();
                    b.cors = v["corsRules"][0]["AllowedOrigin"] == json!(["*"]);
                }
                "AllowBucketKey" => {
                    b.keys.insert(of("accessKeyId"));
                }
                "DenyBucketKey" => {
                    b.keys.remove(&of("accessKeyId"));
                }
                "DeleteBucket" if !b.files.is_empty() => return err(409, "BucketNotEmpty"),
                "DeleteBucket" => {
                    g.buckets.remove(&name);
                }
                _ => {}
            }
            Ok("{}".into())
        }
        other => panic!("unexpected call {other}"),
    }
}

async fn spawn_fake_garage() -> (u16, GarageState) {
    let garage: GarageState = Arc::default();
    let app = Router::new().fallback(any(fake_garage)).with_state(garage.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (port, garage)
}

/// [`harness_vm`] plus a fake Garage, which answers at the storage VM's address.
async fn harness_storage() -> Option<(Harness, GarageState)> {
    let db_url = fresh_database().await?;
    let (fake_url, fake) = spawn_fake_hostagent().await;
    let (port, garage) = spawn_fake_garage().await;
    let mut cfg = config_vm(&db_url, &fake_url, 1);
    (cfg.storage.s3_port, cfg.storage.admin_port) = (port, port);
    let (api, running) = serve(cfg).await;
    Some((Harness { api, http: reqwest::Client::new(), fake, fake_url, db_url, running }, garage))
}

/// Shared services mode: the Phase 1 / 1.5 tests are about deploys, not databases (the shared
/// Postgres is not configured, so services are only reported as pending). [`harness_vm`] gives
/// every project its own database VMs, the default outside tests.
fn config(db_url: &str, hostagent_url: &str, workers: usize) -> Config {
    let mut cfg = config_vm(db_url, hostagent_url, workers);
    cfg.services.mode = services::ServicesMode::Shared;
    cfg
}

fn config_vm(db_url: &str, hostagent_url: &str, workers: usize) -> Config {
    Config {
        listen: "127.0.0.1:0".into(),
        hostagent_url: hostagent_url.into(),
        database_url: db_url.into(),
        apps_domain: Some("apps.test".into()),
        api_token: None,
        services: Default::default(),
        storage: Default::default(),
        deploy_workers: workers,
        // Tests call /admin/reconcile themselves.
        reconcile_interval: Duration::from_secs(3600),
        health_timeout: Duration::from_secs(2),
        worker_stable: Duration::from_millis(300),
        build_timeout: Duration::from_secs(60),
        service_timeout: Duration::from_secs(2),
        // Tests call backups::run_due themselves.
        backup_interval: Duration::from_secs(86_400),
        max_app_mem_mib: 4096,
        max_app_vcpus: 4,
        backup_keep_days: 7,
        secret_key: api::secrets::SecretKey::from_bytes([7; 32]),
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

/// Database VMs per project (`CA_SERVICES_MODE=vm`, the default).
async fn harness_vm(workers: usize) -> Option<Harness> {
    let db_url = fresh_database().await?;
    let (fake_url, fake) = spawn_fake_hostagent().await;
    let (api, running) = serve(config_vm(&db_url, &fake_url, workers)).await;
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
        self.create(name, "hello-python").await;
    }

    async fn create(&self, name: &str, example: &str) {
        let (s, v) = self.post("/projects", json!({ "name": name, "path": example_dir(example) })).await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
    }

    /// Queues a deploy and returns its id.
    async fn deploy(&self, name: &str) -> String {
        self.deploy_with(name, json!({})).await
    }

    async fn deploy_with(&self, name: &str, body: Value) -> String {
        // Deployment ids carry the millisecond; keep them distinct.
        tokio::time::sleep(Duration::from_millis(3)).await;
        let (s, v) = self.post(&format!("/projects/{name}/deploy"), body).await;
        assert_eq!(s, StatusCode::ACCEPTED, "{v}");
        assert_eq!(v["status"], "queued");
        v["id"].as_str().unwrap().to_string()
    }

    async fn wait_settled(&self, name: &str, id: &str) -> Value {
        for _ in 0..100 {
            let (s, v) = self.get(&format!("/projects/{name}/deployments/{id}")).await;
            assert_eq!(s, StatusCode::OK, "{v}");
            let status = proto::DeploymentStatus::parse(v["status"].as_str().unwrap()).unwrap();
            if status.is_settled() {
                return v;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        panic!("deployment {id} did not settle");
    }

    async fn logs(&self, name: &str, query: &str) -> (StatusCode, Value) {
        self.get(&format!("/projects/{name}/logs?{query}")).await
    }

    /// App VMs on the fake host (database VMs left out).
    fn vm_ids(&self) -> Vec<String> {
        self.fake.lock().unwrap().vms.values().filter(|v| !v.durable).map(|v| v.id.clone()).collect()
    }

    async fn delete(&self, path: &str) -> (StatusCode, Value) {
        self.call(reqwest::Method::DELETE, path, None).await
    }
}

fn example_path() -> String {
    example_dir("hello-python")
}

fn example_dir(name: &str) -> String {
    let p = format!("{}/../../examples/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::canonicalize(p).unwrap().to_string_lossy().into_owned()
}

fn lines(v: &Value) -> Vec<String> {
    v["lines"].as_array().unwrap().iter().map(|l| l.as_str().unwrap().to_string()).collect()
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
    assert_eq!(logs["source"], "live");
    // hello-python has nothing to install: no build, booted straight from the runtime image.
    assert!(h.fake.lock().unwrap().builds.is_empty());
    let sent = h.fake.lock().unwrap().last_create.clone().unwrap();
    assert_eq!((sent.image.as_deref(), sent.artifact.as_deref()), (Some("python312"), None));
    assert!(d["build"].is_null());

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
    assert_eq!(d["error_code"], "boot_failed");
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
    assert_eq!(d["error_code"], "vm_lost");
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
    assert_eq!(v["code"], "no_start_command", "needs input: the caller must supply a start command");
    assert!(v["hint"].as_str().unwrap().contains("start_command"));

    // Every error has a code.
    let (s, v) = h.post("/projects/nope/deploy", json!({})).await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::NOT_FOUND, Some("not_found")));
    let (s, v) = h.post("/projects/v/deploy", json!({ "kind": "worker", "port": 80 })).await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_request")));
    let (s, v) = h.logs("v", "kind=nonsense").await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_request")));
    let (s, v) = h.logs("v", "kind=build").await;
    assert_eq!((s, v["code"].as_str()), (StatusCode::NOT_FOUND, Some("not_found")));
    let (s, _) = h.get("/projects/v/deployments/v-123").await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let _ = std::fs::remove_dir_all(empty);
}

#[tokio::test]
async fn dependencies_are_built_in_a_build_vm_and_the_app_boots_from_the_artifact() {
    let Some(h) = harness(1).await else { return };
    h.create("api", "python-fastapi-postgres").await;
    let id = h.deploy("api").await;
    let d = h.wait_settled("api", &id).await;
    assert_eq!(d["status"], "running", "{d}");

    // The build ran on the runtime image with the detected command, under the deployment id.
    let (build, create) = {
        let f = h.fake.lock().unwrap();
        (f.builds[0].clone(), f.last_create.clone().unwrap())
    };
    assert_eq!(build.id, id);
    assert_eq!(build.image.as_deref(), Some("python312"));
    assert_eq!(build.command, PY_BUILD);
    assert_eq!(build.app_dir, example_dir("python-fastapi-postgres"));
    // The VM booted the artifact, not the image; the artifact was used up.
    assert_eq!((create.artifact.as_deref(), create.image.as_deref()), (Some(id.as_str()), None));
    assert_eq!(create.start_command.as_deref(), Some("uvicorn main:app --host 0.0.0.0 --port 8000"));
    assert!(h.fake.lock().unwrap().artifacts.is_empty());

    assert_eq!(d["build"]["ok"], true);
    assert_eq!(d["build"]["exit_code"], 0);
    assert_eq!(d["build"]["command"], PY_BUILD);
    assert_eq!(d["build"]["duration_ms"], 3400);

    // Build output is kept; the deploy log tells the story.
    let (s, b) = h.logs("api", "kind=build").await;
    assert_eq!(s, StatusCode::OK, "{b}");
    assert_eq!((b["id"].as_str(), b["source"].as_str()), (Some(id.as_str()), Some("stored")));
    assert_eq!(lines(&b), vec![format!("+ {PY_BUILD}").as_str(), "Successfully installed fastapi uvicorn psycopg2-binary"]);
    let (_, ev) = h.logs("api", "kind=deploy").await;
    let ev = lines(&ev).join("\n");
    for step in ["building on local with image python312", "build succeeded in 3.4s", "VM booted", "healthy after", "now serving"] {
        assert!(ev.contains(step), "missing {step:?} in:\n{ev}");
    }

    // An explicit build command wins; "" skips the build.
    let id2 = h.deploy_with("api", json!({ "build_command": "pip install fastapi" })).await;
    assert_eq!(h.wait_settled("api", &id2).await["status"], "running");
    let id3 = h.deploy_with("api", json!({ "build_command": "" })).await;
    assert_eq!(h.wait_settled("api", &id3).await["status"], "running");
    let f = h.fake.lock().unwrap();
    let commands: Vec<&str> = f.builds.iter().map(|b| b.command.as_str()).collect();
    assert!(commands.contains(&"pip install fastapi"), "{commands:?}");
    assert_eq!(f.last_create.as_ref().unwrap().image.as_deref(), Some("python312"), "no build: boots the image");
    assert_eq!(f.last_create.as_ref().unwrap().artifact, None);
}

#[tokio::test]
async fn a_failed_build_reports_its_output_and_the_previous_deployment_keeps_serving() {
    let Some(h) = harness(1).await else { return };
    h.create("api", "python-fastapi-postgres").await;
    let good = h.deploy("api").await;
    assert_eq!(h.wait_settled("api", &good).await["status"], "running");

    h.fake.lock().unwrap().fail_build = true;
    let bad = h.deploy("api").await;
    let d = h.wait_settled("api", &bad).await;
    assert_eq!(d["status"], "failed");
    assert_eq!(d["error_code"], "build_failed");
    let err = d["error"].as_str().unwrap();
    assert!(err.contains("build command exited with code 1"), "{err}");
    assert!(err.contains("No matching distribution found for nope==9.9"), "the error carries the tail: {err}");
    assert_eq!(d["build"]["ok"], false);
    assert_eq!(d["build"]["exit_code"], 1);
    assert!(d["vm"].is_null(), "a failed build never boots a VM");

    // The app is untouched.
    let (_, p) = h.get("/projects/api").await;
    assert_eq!(p["deployment"]["id"], good.as_str());
    assert_eq!(p["deployment"]["status"], "running");
    assert_eq!(h.vm_ids(), vec![good.clone()]);

    // `ca logs --kind build` shows the newest build: the failed one.
    let (_, b) = h.logs("api", "kind=build").await;
    assert_eq!(b["id"], bad.as_str());
    assert!(lines(&b).iter().any(|l| l.contains("No matching distribution")));
    let (_, b) = h.logs("api", &format!("kind=build&deployment={good}")).await;
    assert!(lines(&b).iter().any(|l| l.contains("Successfully installed")));
    let (_, ev) = h.logs("api", "kind=deploy").await;
    assert!(lines(&ev).last().unwrap().contains("failed (build_failed)"), "{ev}");
}

#[tokio::test]
async fn an_app_that_never_answers_fails_its_health_check_and_keeps_its_console() {
    let Some(h) = harness(1).await else { return };
    h.create_hello("hc").await;
    let good = h.deploy("hc").await;
    assert_eq!(h.wait_settled("hc", &good).await["status"], "running");

    h.fake.lock().unwrap().ready = ReadyMode::Never;
    let bad = h.deploy_with("hc", json!({ "port": 9999 })).await;
    let d = h.wait_settled("hc", &bad).await;
    assert_eq!(d["status"], "failed", "{d}");
    assert_eq!(d["error_code"], "health_check_failed");
    let err = d["error"].as_str().unwrap();
    assert!(err.contains("did not answer on port 9999 within 2s"), "{err}");
    assert!(err.contains("nothing answers on"), "the last probe says why: {err}");
    assert!(err.contains(&format!("console of {bad}")), "and the console tail: {err}");

    // The previous deployment still serves; the failed VM is kept for its logs.
    let (_, p) = h.get("/projects/hc").await;
    assert_eq!(p["deployment"]["id"], good.as_str());
    assert_eq!(h.vm_ids(), vec![good.clone(), bad.clone()]);
    let (_, live) = h.logs("hc", &format!("deployment={bad}")).await;
    assert_eq!(live["source"], "live");

    // Once the VM is gone, the console kept at failure time is served instead.
    h.fake.lock().unwrap().vms.remove(&bad);
    let (s, stored) = h.logs("hc", &format!("kind=runtime&deployment={bad}")).await;
    assert_eq!(s, StatusCode::OK, "{stored}");
    assert_eq!(stored["source"], "stored");
    assert_eq!(lines(&stored), vec![format!("console of {bad}")]);

    // A VM that exits fails at once, without waiting for the timeout.
    h.fake.lock().unwrap().ready = ReadyMode::Exited;
    let gone = h.deploy("hc").await;
    let d = h.wait_settled("hc", &gone).await;
    assert_eq!(d["error_code"], "health_check_failed");
    assert!(d["error"].as_str().unwrap().contains("the VM exited"), "{d}");
}

#[tokio::test]
async fn the_size_of_an_app_is_chosen_checked_and_kept() {
    let Some(h) = harness(1).await else { return };
    h.create_hello("size").await;
    let size_sent = |id: &str| {
        let r = h.fake.lock().unwrap().create_req(id);
        (r.mem_mib, r.vcpus)
    };

    let id = h.deploy("size").await;
    let d = h.wait_settled("size", &id).await;
    assert_eq!((&d["mem_mib"], &d["vcpus"]), (&json!(512), &json!(1)), "{d}");
    assert_eq!(size_sent(&id), (512, 1));

    let id = h.deploy_with("size", json!({ "mem_mib": 1024, "vcpus": 2 })).await;
    assert_eq!(h.wait_settled("size", &id).await["status"], "running");
    assert_eq!(size_sent(&id), (1024, 2));

    // Later deploys keep it, and one value can change without the other.
    let id = h.deploy("size").await;
    h.wait_settled("size", &id).await;
    assert_eq!(size_sent(&id), (1024, 2));
    let id = h.deploy_with("size", json!({ "mem_mib": 2048 })).await;
    h.wait_settled("size", &id).await;
    assert_eq!(size_sent(&id), (2048, 2));

    for (body, want) in [
        (json!({ "mem_mib": 64 }), "memory must be 128 to 4096 MB"),
        (json!({ "mem_mib": 4097 }), "memory must be 128 to 4096 MB"),
        (json!({ "vcpus": 0 }), "cpus must be 1 to 4"),
        (json!({ "vcpus": 5, "mem_mib": 128 }), "cpus must be 1 to 4"),
    ] {
        let (s, e) = h.post("/projects/size/deploy", body).await;
        assert_eq!((s, e["error"].as_str()), (StatusCode::BAD_REQUEST, Some(want)));
    }
    let id = h.deploy("size").await;
    h.wait_settled("size", &id).await;
    assert_eq!(size_sent(&id), (2048, 2), "a refused request changes nothing");
}

#[tokio::test]
async fn running_out_of_memory_is_reported_with_what_to_do() {
    let Some(h) = harness(1).await else { return };
    h.create_hello("oom").await;
    let first = h.deploy("oom").await;
    assert_eq!(h.wait_settled("oom", &first).await["status"], "running");
    let st = &h.running.state;
    assert!(api::reconcile::run_once(st).await.unwrap().out_of_memory.is_empty());
    assert!(h.get("/projects/oom").await.1["deployment"]["warning"].is_null());

    // While it runs: a warning, once. It keeps serving.
    h.fake.lock().unwrap().out_of_memory = true;
    assert_eq!(api::reconcile::run_once(st).await.unwrap().out_of_memory, std::slice::from_ref(&first));
    assert!(api::reconcile::run_once(st).await.unwrap().out_of_memory.is_empty(), "said once");
    let (_, p) = h.get("/projects/oom").await;
    let want = "the app ran out of memory (512 MB); give it more with `ca deploy oom --memory 1024`";
    assert_eq!((&p["deployment"]["status"], &p["deployment"]["warning"]), (&json!("running"), &json!(want)));

    // During a deploy: the reason it failed.
    h.fake.lock().unwrap().ready = ReadyMode::Never;
    let bad = h.deploy_with("oom", json!({ "mem_mib": 4096 })).await;
    let d = h.wait_settled("oom", &bad).await;
    assert_eq!(d["error_code"], "out_of_memory", "{d}");
    let err = d["error"].as_str().unwrap();
    assert!(err.starts_with("the app ran out of memory (4096 MB, the most allowed)"), "{err}");
    assert!(err.contains("did not answer on port"), "{err}");

    // The next good deployment starts without a warning.
    {
        let mut f = h.fake.lock().unwrap();
        f.ready = ReadyMode::Ready;
        f.out_of_memory = false;
    }
    let id = h.deploy("oom").await;
    let d = h.wait_settled("oom", &id).await;
    assert!(d["status"] == "running" && d["warning"].is_null(), "{d}");
}

#[tokio::test]
async fn workers_have_no_port_and_must_stay_up() {
    let Some(h) = harness(1).await else { return };
    h.create("jobs", "python-worker").await;
    let id = h.deploy_with("jobs", json!({ "kind": "worker" })).await;
    let d = h.wait_settled("jobs", &id).await;
    assert_eq!(d["status"], "running", "{d}");
    assert_eq!(d["kind"], "worker");
    assert!(d["internal_url"].is_null() && d["public_url"].is_null(), "{d}");
    assert!(d["vm"]["port"].is_null());
    let sent = h.fake.lock().unwrap().last_create.clone().unwrap();
    assert_eq!((sent.kind, sent.port), (WorkloadKind::Worker, None));
    assert_eq!(sent.start_command.as_deref(), Some("python3 main.py"));
    assert!(h.fake.lock().unwrap().ready_calls >= 2, "stable for a while, not one probe");

    // A worker that systemd keeps restarting never counts as up.
    h.fake.lock().unwrap().ready = ReadyMode::Crashloop;
    let bad = h.deploy_with("jobs", json!({ "kind": "worker" })).await;
    let d = h.wait_settled("jobs", &bad).await;
    assert_eq!(d["error_code"], "health_check_failed", "{d}");
    assert!(d["error"].as_str().unwrap().contains("did not stay up"), "{d}");
    let (_, p) = h.get("/projects/jobs").await;
    assert_eq!(p["deployment"]["id"], id.as_str(), "the running worker was kept");
}

#[tokio::test]
async fn a_missing_runtime_image_is_reported_with_its_code() {
    let Some(h) = harness(1).await else { return };
    h.create_hello("img").await;
    h.fake.lock().unwrap().create_error = Some((
        422,
        json!({ "error": "runtime image python312 is not installed on this host", "code": "image_missing" }),
    ));
    let id = h.deploy("img").await;
    let d = h.wait_settled("img", &id).await;
    assert_eq!(d["error_code"], "image_missing", "{d}");
    assert!(d["error"].as_str().unwrap().contains("python312 is not installed"));
}

#[tokio::test]
async fn a_deploy_interrupted_while_building_builds_again_after_a_restart() {
    let Some(h) = harness(0).await else { return };
    h.create("api", "python-fastapi-postgres").await;
    let id = h.deploy("api").await;
    let db = h.running.state.db.clone();
    // As if a worker had claimed it and crashed during the build.
    api::jobs::claim(&db).await.unwrap().unwrap();
    sqlx::query("UPDATE deployments SET status = 'building' WHERE id = $1").bind(&id).execute(&db).await.unwrap();

    let Harness { db_url, fake_url, fake, running, http, .. } = h;
    drop(running);
    let (api2, running2) = serve(config(&db_url, &fake_url, 1)).await;
    let h2 = Harness { api: api2, http, fake, fake_url, db_url, running: running2 };
    let d = h2.wait_settled("api", &id).await;
    assert_eq!(d["status"], "running", "{d}");
    assert_eq!(h2.fake.lock().unwrap().builds.len(), 1);
}

// ---------------------------------------------------------------- Phase 2: database VMs

/// Password in a `postgres://user:password@host:port/db` URL.
fn url_password(url: &str) -> String {
    url.split("://").nth(1).unwrap().split('@').next().unwrap().split(':').nth(1).unwrap().to_string()
}

#[tokio::test]
async fn each_project_gets_its_own_database_vm_with_a_stable_url() {
    let Some(h) = harness_vm(1).await else { return };
    h.create("shop", "python-fastapi-postgres").await;
    let first = h.deploy("shop").await;
    let d = h.wait_settled("shop", &first).await;
    assert_eq!(d["status"], "running", "{d}");

    let (pg, app, volume) = {
        let f = h.fake.lock().unwrap();
        (f.create_req("shop-postgres"), f.create_req(&first), f.volumes.get("shop-postgres").cloned())
    };
    // A durable service VM from the postgres18 image, with its own volume mounted for the data.
    assert_eq!(pg.kind, WorkloadKind::Service);
    assert!(pg.durable);
    assert_eq!(pg.image.as_deref(), Some("postgres18"));
    assert_eq!(pg.port, Some(5432));
    assert_eq!(pg.start_command.as_deref(), Some("/usr/local/bin/ca-postgres"));
    assert_eq!(pg.volumes, vec![proto::VolumeMount { volume: "shop-postgres".into(), mount: "/var/lib/ca-data".into() }]);
    assert_eq!(volume.unwrap().size_mib, 1024);
    assert_eq!(pg.env["CA_DB_NAME"], "app_shop");
    let password = pg.env["CA_DB_PASSWORD"].clone();
    assert_eq!(password.len(), 48, "24 random bytes, hex");

    // The app gets the database VM's real address and a link through the firewall to it.
    let url = app.env["DATABASE_URL"].clone();
    assert_eq!(url, format!("postgres://app_shop:{password}@172.16.1.2:5432/app_shop"));
    assert_eq!(app.links, vec![proto::VmLink { vm: "shop-postgres".into(), port: 5432 }]);
    assert!(!app.durable && app.volumes.is_empty(), "the app VM stays disposable");

    // The deployment says so (names only, never the password).
    let svc = &d["services"][0];
    assert_eq!((svc["kind"].as_str(), svc["ready"].as_bool()), (Some("postgres"), Some(true)));
    let detail = svc["detail"].as_str().unwrap();
    assert!(detail.contains("database VM shop-postgres at 172.16.1.2:5432"), "{detail}");
    assert!(!d.to_string().contains(&password), "the password never shows up in the API");
    let (_, ev) = h.logs("shop", "kind=deploy").await;
    let ev = lines(&ev).join("\n");
    assert!(ev.contains("postgres: created database VM shop-postgres at 172.16.1.2:5432"), "{ev}");

    // A redeploy reuses the VM and the password: same DATABASE_URL, no second database VM.
    let second = h.deploy("shop").await;
    assert_eq!(h.wait_settled("shop", &second).await["status"], "running");
    let f = h.fake.lock().unwrap();
    assert_eq!(f.creates_of("shop-postgres"), 1);
    assert_eq!(f.create_req(&second).env["DATABASE_URL"], url);
    assert_eq!(h_vm_ids(&f), vec![second.clone(), "shop-postgres".to_string()], "the old app VM is gone, the database stays");
}

fn h_vm_ids(f: &Fake) -> Vec<String> {
    f.vms.keys().cloned().collect()
}

#[tokio::test]
async fn two_projects_get_separate_databases_and_links() {
    let Some(h) = harness_vm(2).await else { return };
    h.create("a", "python-fastapi-postgres").await;
    h.create("b", "node-express-pg").await;
    let (ia, ib) = (h.deploy("a").await, h.deploy("b").await);
    assert_eq!(h.wait_settled("a", &ia).await["status"], "running");
    assert_eq!(h.wait_settled("b", &ib).await["status"], "running");

    let f = h.fake.lock().unwrap();
    let (a, b) = (f.create_req(&ia), f.create_req(&ib));
    assert_eq!(a.links, vec![proto::VmLink { vm: "a-postgres".into(), port: 5432 }]);
    assert_eq!(b.links, vec![proto::VmLink { vm: "b-postgres".into(), port: 5432 }], "b may reach only its own database");
    assert_ne!(url_password(&a.env["DATABASE_URL"]), url_password(&b.env["DATABASE_URL"]));
    assert!(b.env["DATABASE_URL"].ends_with("/app_b"));
}

#[tokio::test]
async fn reconcile_recreates_a_missing_database_vm_on_its_volume_and_ip() {
    let Some(h) = harness_vm(1).await else { return };
    h.create("shop", "python-fastapi-postgres").await;
    let id = h.deploy("shop").await;
    assert_eq!(h.wait_settled("shop", &id).await["status"], "running");
    let before = h.fake.lock().unwrap().vms["shop-postgres"].clone();

    // The host agent lost it (its saved spec is gone). Another VM takes the next free index.
    h.fake.lock().unwrap().vms.remove("shop-postgres");
    let (_, r) = h.post("/admin/reconcile", json!({})).await;
    assert_eq!(r["repaired"], json!(["shop-postgres"]), "{r}");
    assert_eq!(r["lost"], json!([]), "the app is not touched");
    assert_eq!(r["unknown"], json!([]), "a database VM is not an unknown VM");

    let f = h.fake.lock().unwrap();
    let again = f.create_req("shop-postgres");
    assert_eq!(f.creates_of("shop-postgres"), 2);
    assert_eq!(again.index, Some(before.index), "asks for its old network index");
    assert_eq!(f.vms["shop-postgres"].guest_ip, before.guest_ip, "same IP, so running apps keep working");
    assert_eq!(again.volumes[0].volume, "shop-postgres", "the same volume: the data is still there");
    assert_eq!(f.volumes.len(), 1);
}

#[tokio::test]
async fn reconcile_leaves_a_database_alone_while_it_is_being_deleted() {
    let Some(h) = harness_vm(1).await else { return };
    for (project, query, volumes_left) in [("shop", "?delete_data=true", 0), ("kept", "", 1)] {
        h.create(project, "python-fastapi-postgres").await;
        let id = h.deploy(project).await;
        assert_eq!(h.wait_settled(project, &id).await["status"], "running");
        let vm = format!("{project}-postgres");

        // Reconcile runs while the database VM is shutting down.
        let hold = Arc::new(tokio::sync::Notify::new());
        h.fake.lock().unwrap().hold_vm_delete = Some(hold.clone());
        let path = format!("/projects/{project}{query}");
        let during = async {
            for _ in 0..100 {
                if !h.fake.lock().unwrap().vms.contains_key(&vm) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let (_, r) = h.post("/admin/reconcile", json!({})).await;
            hold.notify_one();
            r
        };
        let ((s, e), r) = tokio::join!(h.delete(&path), during);
        assert_eq!(r["repaired"], json!([]), "{r}");
        assert_eq!(s, StatusCode::NO_CONTENT, "{e}");
        let f = h.fake.lock().unwrap();
        assert_eq!(f.creates_of(&vm), 1, "not created again");
        assert!(f.vms.is_empty(), "{:?}", f.vms.keys());
        assert_eq!(f.volumes.len(), volumes_left);
    }
}

#[tokio::test]
async fn a_delete_that_failed_halfway_can_be_finished_or_undone() {
    let Some(h) = harness_vm(1).await else { return };
    h.create("shop", "python-fastapi-postgres").await;
    let id = h.deploy("shop").await;
    assert_eq!(h.wait_settled("shop", &id).await["status"], "running");

    h.fake.lock().unwrap().fail_volume_delete = true;
    let (s, _) = h.delete("/projects/shop?delete_data=true").await;
    assert!(s.is_server_error(), "{s}");
    let (_, r) = h.post("/admin/reconcile", json!({})).await;
    assert_eq!(r["repaired"], json!([]), "still being deleted: {r}");
    let (_, svc) = h.get("/projects/shop/services/postgres").await;
    assert_eq!(svc["ready"], false, "{svc}");
    assert!(svc["detail"].as_str().unwrap().contains("being deleted"), "{svc}");

    // A deploy wants the database again: from then on it is looked after as before.
    h.fake.lock().unwrap().fail_volume_delete = false;
    let id = h.deploy("shop").await;
    assert_eq!(h.wait_settled("shop", &id).await["status"], "running");
    h.fake.lock().unwrap().vms.remove("shop-postgres");
    let (_, r) = h.post("/admin/reconcile", json!({})).await;
    assert_eq!(r["repaired"], json!(["shop-postgres"]), "{r}");

    // Or the same delete again finishes it.
    h.fake.lock().unwrap().fail_volume_delete = true;
    h.delete("/projects/shop?delete_data=true").await;
    h.fake.lock().unwrap().fail_volume_delete = false;
    let (s, e) = h.delete("/projects/shop?delete_data=true").await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{e}");
    let f = h.fake.lock().unwrap();
    assert!(f.vms.is_empty() && f.volumes.is_empty());
}

#[tokio::test]
async fn services_can_be_listed_added_and_removed_with_or_without_their_data() {
    let Some(h) = harness_vm(1).await else { return };
    h.create("shop", "python-fastapi-postgres").await;
    let id = h.deploy("shop").await;
    assert_eq!(h.wait_settled("shop", &id).await["status"], "running");

    let (s, list) = h.get("/projects/shop/services").await;
    assert_eq!(s, StatusCode::OK, "{list}");
    let pg = &list[0];
    assert_eq!(pg["kind"], "postgres");
    assert_eq!(pg["mode"], "vm");
    assert_eq!(pg["ready"], true);
    assert_eq!(pg["vm"], "shop-postgres");
    assert_eq!(pg["address"], "172.16.1.2:5432");
    assert_eq!(pg["state"], "running");
    assert_eq!(pg["connection"], "postgres://app_shop:****@172.16.1.2:5432/app_shop");
    assert!(pg["env"].as_array().unwrap().iter().any(|e| e == "DATABASE_URL"));
    assert!(!list.to_string().contains(&h.fake.lock().unwrap().create_req("shop-postgres").env["CA_DB_PASSWORD"]));

    // Add a service the analyzer did not detect: a Valkey VM, and the next deploy links to it.
    let (s, v) = h.post("/projects/shop/services", json!({ "kind": "redis" })).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    assert_eq!((v["vm"].as_str(), v["requested"].as_bool()), (Some("shop-valkey"), Some(true)));
    assert_eq!(h.fake.lock().unwrap().create_req("shop-valkey").image.as_deref(), Some("valkey9"));
    let id2 = h.deploy("shop").await;
    assert_eq!(h.wait_settled("shop", &id2).await["status"], "running");
    let app = h.fake.lock().unwrap().create_req(&id2);
    assert!(app.env["REDIS_URL"].starts_with("redis://:"), "{:?}", app.env);
    assert_eq!(app.links.len(), 2);

    // Bad kinds and missing services are clear errors.
    let (s, e) = h.get("/projects/shop/services/nosql").await;
    assert_eq!((s, e["code"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_request")));
    let (s, _) = h.get("/projects/shop/services/mysql").await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, logs) = h.get("/projects/shop/services/postgres/logs").await;
    assert_eq!(s, StatusCode::OK, "{logs}");
    assert_eq!(lines(&logs), vec!["console of shop-postgres"]);

    // Removing a service without delete_data keeps its volume and password: it comes back with
    // the same data and credentials.
    let pw = h.fake.lock().unwrap().create_req("shop-valkey").env["CA_DB_PASSWORD"].clone();
    let (s, _) = h.delete("/projects/shop/services/redis").await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    assert!(!h.fake.lock().unwrap().vms.contains_key("shop-valkey"));
    assert!(h.fake.lock().unwrap().volumes.contains_key("shop-valkey"), "data kept");
    let (s, _) = h.post("/projects/shop/services", json!({ "kind": "redis" })).await;
    assert_eq!(s, StatusCode::CREATED);
    assert_eq!(h.fake.lock().unwrap().create_req("shop-valkey").env["CA_DB_PASSWORD"], pw, "same password");

    // Deleting the project without delete_data stops the database VMs but keeps their volumes...
    let (s, _) = h.delete("/projects/shop").await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    {
        let f = h.fake.lock().unwrap();
        assert!(f.vms.is_empty(), "{:?}", f.vms.keys());
        assert_eq!(f.volumes.keys().cloned().collect::<Vec<_>>(), vec!["shop-postgres", "shop-valkey"]);
    }
    // ...so the same project created again finds its data (same volume, new password).
    h.create("shop", "python-fastapi-postgres").await;
    let id3 = h.deploy("shop").await;
    assert_eq!(h.wait_settled("shop", &id3).await["status"], "running");
    assert_eq!(h.fake.lock().unwrap().create_req("shop-postgres").volumes[0].volume, "shop-postgres");

    // With delete_data the volumes and passwords go too, also those of valkey, which was not
    // added again and so has no service row.
    let (s, _) = h.delete("/projects/shop?delete_data=true").await;
    assert_eq!(s, StatusCode::NO_CONTENT);
    {
        let f = h.fake.lock().unwrap();
        assert!(f.vms.is_empty(), "{:?}", f.vms.keys());
        assert!(f.volumes.is_empty(), "{:?}", f.volumes.keys());
    }
    assert_eq!(secret_count(&h).await, 0);
}

async fn secret_count(h: &Harness) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM secrets").fetch_one(&h.running.state.db).await.unwrap()
}

#[tokio::test]
async fn data_kept_by_an_earlier_delete_can_still_be_deleted() {
    let Some(h) = harness_vm(1).await else { return };
    // Another project with a similar name, whose data must survive all of this.
    for name in ["store", "store-2"] {
        h.create(name, "node-express-pg").await;
        let id = h.deploy(name).await;
        assert_eq!(h.wait_settled(name, &id).await["status"], "running");
    }
    let volumes = || h.fake.lock().unwrap().volumes.keys().cloned().collect::<Vec<_>>();

    // Delete keeping the data, create again without a deploy, delete with the data.
    assert_eq!(h.delete("/projects/store").await.0, StatusCode::NO_CONTENT);
    assert_eq!(volumes(), vec!["store-2-postgres", "store-postgres"]);
    h.create("store", "node-express-pg").await;
    assert_eq!(h.delete("/projects/store?delete_data=true").await.0, StatusCode::NO_CONTENT);
    assert_eq!(volumes(), vec!["store-2-postgres"]);
    assert_eq!(secret_count(&h).await, 1, "only store-2's password is left");

    // The same for one service: removed with its data kept, then removed with its data.
    let path = "/projects/store-2/services/postgres";
    assert_eq!(h.delete(path).await.0, StatusCode::NO_CONTENT);
    assert_eq!(volumes(), vec!["store-2-postgres"]);
    assert_eq!(h.delete(path).await.0, StatusCode::NOT_FOUND, "already removed");
    assert_eq!(h.delete(&format!("{path}?delete_data=true")).await.0, StatusCode::NO_CONTENT);
    assert!(volumes().is_empty());
    assert_eq!(secret_count(&h).await, 0);
    assert_eq!(h.delete(&format!("{path}?delete_data=true")).await.0, StatusCode::NOT_FOUND, "nothing left");
}

#[tokio::test]
async fn a_missing_database_image_or_a_database_that_never_starts_fails_the_deploy() {
    let Some(h) = harness_vm(1).await else { return };
    h.create("shop", "python-fastapi-postgres").await;
    h.fake.lock().unwrap().missing_images.insert("postgres18".into());
    let id = h.deploy("shop").await;
    let d = h.wait_settled("shop", &id).await;
    assert_eq!(d["status"], "failed");
    assert_eq!(d["error_code"], "image_missing", "{d}");
    assert!(d["error"].as_str().unwrap().contains("build-runtime.sh postgres18"), "{d}");
    assert!(d["vm"].is_null(), "the app never boots without its database");
    assert!(h.fake.lock().unwrap().builds.is_empty(), "nor is it built");

    h.fake.lock().unwrap().missing_images.clear();
    h.fake.lock().unwrap().services_never_ready = true;
    let id = h.deploy("shop").await;
    let d = h.wait_settled("shop", &id).await;
    assert_eq!(d["error_code"], "service_failed", "{d}");
    let err = d["error"].as_str().unwrap();
    assert!(err.contains("database VM shop-postgres (postgres18) was not ready within 2s"), "{err}");
    assert!(err.contains("console of shop-postgres"), "the console tail is in the error: {err}");
    assert_eq!(d["services"][0]["ready"], false);
}

// ---------------------------------------------------------------- Phase 2 round 2

#[tokio::test]
async fn mysql_and_mongodb_apps_get_their_own_databases() {
    let Some(h) = harness_vm(1).await else { return };
    h.create("my", "python-mysql").await;
    let id = h.deploy("my").await;
    let d = h.wait_settled("my", &id).await;
    assert_eq!(d["status"], "running", "{d}");
    let (db, app) = {
        let f = h.fake.lock().unwrap();
        (f.create_req("my-mysql"), f.create_req(&id))
    };
    assert_eq!((db.image.as_deref(), db.port, db.durable), (Some("mysql84"), Some(3306), true));
    assert!(app.env["DATABASE_URL"].starts_with("mysql://app_my:"), "{:?}", app.env);
    assert_eq!(url_password(&app.env["MYSQL_URL"]), db.env["CA_DB_PASSWORD"]);
    assert_eq!((app.links[0].vm.as_str(), app.links[0].port), ("my-mysql", 3306));

    h.create("mg", "python-mongo").await;
    let id = h.deploy("mg").await;
    assert_eq!(h.wait_settled("mg", &id).await["status"], "running");
    let app = h.fake.lock().unwrap().create_req(&id);
    assert!(app.env["MONGODB_URI"].starts_with("mongodb://app_mg:"), "{:?}", app.env);
    assert_eq!(h.fake.lock().unwrap().create_req("mg-ferretdb").image.as_deref(), Some("ferretdb2"));

    // With Postgres too, DATABASE_URL is Postgres; MySQL is still in MYSQL_URL.
    let (s, v) = h.post("/projects/my/services", json!({ "kind": "postgres" })).await;
    assert_eq!(s, StatusCode::CREATED, "{v}");
    let id = h.deploy("my").await;
    assert_eq!(h.wait_settled("my", &id).await["status"], "running");
    let app = h.fake.lock().unwrap().create_req(&id);
    assert!(app.env["DATABASE_URL"].starts_with("postgres://"), "{:?}", app.env);
    assert!(app.env["MYSQL_URL"].starts_with("mysql://"));
    let (_, log) = h.logs("my", "kind=deploy").await;
    assert!(lines(&log).iter().any(|l| l.contains("DATABASE_URL is already set")), "{log}");
}

#[tokio::test]
async fn an_app_volume_moves_to_the_new_vm_and_back_if_it_fails() {
    let Some(h) = harness_vm(1).await else { return };
    h.create_hello("notes").await;
    let path = "/projects/notes/volume";
    let (s, e) = h.get(path).await;
    assert_eq!((s, e["code"].as_str()), (StatusCode::NOT_FOUND, Some("not_found")));
    let (s, _) = h.call(reqwest::Method::PUT, path, Some(json!({ "mount": "/etc" }))).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);

    // Added while a version without it runs: that one is only replaced, as always.
    let first = h.deploy("notes").await;
    assert_eq!(h.wait_settled("notes", &first).await["status"], "running");
    let (s, v) = h.call(reqwest::Method::PUT, path, Some(json!({ "mount": "/data/" }))).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!((v["volume"].as_str(), v["mount"].as_str(), v["size_mib"].as_u64()), (Some("notes-data"), Some("/data"), Some(1024)));
    assert!(v["attached_to"].is_null());
    let second = h.deploy("notes").await;
    assert_eq!(h.wait_settled("notes", &second).await["status"], "running");
    let req = h.fake.lock().unwrap().create_req(&second);
    assert_eq!((req.volumes[0].volume.as_str(), req.volumes[0].mount.as_str()), ("notes-data", "/data"));
    assert!(h.fake.lock().unwrap().switches.is_empty());
    assert_eq!(h.get(path).await.1["attached_to"], json!(second));

    // Now the old VM must let go of it first. It is removed once the new one is healthy.
    let third = h.deploy("notes").await;
    assert_eq!(h.wait_settled("notes", &third).await["status"], "running");
    assert_eq!(h.fake.lock().unwrap().switches, [format!("stop {second}")]);
    assert_eq!(h.get(path).await.1["attached_to"], json!(third));

    // The new version never answers: its VM goes, the old one runs again and still serves.
    h.fake.lock().unwrap().switches.clear();
    h.fake.lock().unwrap().ready = ReadyMode::Never;
    let broken = h.deploy("notes").await;
    let d = h.wait_settled("notes", &broken).await;
    assert_eq!(d["error_code"], "health_check_failed", "{d}");
    assert_eq!(h.fake.lock().unwrap().switches, [format!("stop {third}"), format!("start {third}")]);
    assert_eq!(h.get("/projects/notes").await.1["deployment"]["id"], json!(third));
    {
        let f = h.fake.lock().unwrap();
        assert!(!f.vms.contains_key(&broken));
        assert_eq!(f.vms[&third].state, "running");
    }
    let (s, log) = h.logs("notes", &format!("deployment={broken}")).await;
    assert_eq!((s, log["source"].as_str()), (StatusCode::OK, Some("stored")), "its console was kept");

    // The same when its VM can't even boot.
    h.fake.lock().unwrap().ready = ReadyMode::Ready;
    h.fake.lock().unwrap().fail_create = Some("no memory".into());
    let broken = h.deploy("notes").await;
    assert_eq!(h.wait_settled("notes", &broken).await["error_code"], "boot_failed");
    assert_eq!(h.fake.lock().unwrap().vms[&third].state, "running");
    h.fake.lock().unwrap().fail_create = None;

    // A control plane that died in between leaves it stopped: reconcile starts it.
    h.fake.lock().unwrap().vms.get_mut(&third).unwrap().state = "stopped".into();
    let (_, r) = h.post("/admin/reconcile", json!({})).await;
    assert_eq!(r["repaired"], json!([third]), "{r}");
    assert_eq!(r["lost"], json!([]));
    assert_eq!(h.fake.lock().unwrap().vms[&third].state, "running");
}

#[tokio::test]
async fn an_app_volume_keeps_its_data_unless_asked() {
    let Some(h) = harness_vm(1).await else { return };
    h.create_hello("notes").await;
    let path = "/projects/notes/volume";
    let put = |mib: u32| h.call(reqwest::Method::PUT, path, Some(json!({ "mount": "/data", "size_mib": mib })));
    let has_volume = || h.fake.lock().unwrap().volumes.contains_key("notes-data");
    assert_eq!(put(512).await.0, StatusCode::OK);
    let id = h.deploy("notes").await;
    assert_eq!(h.wait_settled("notes", &id).await["status"], "running");

    // Resizing: only up.
    let (s, v) = h.post(&format!("{path}/resize"), json!({ "size_mib": 2048 })).await;
    assert_eq!((s, v["size_mib"].as_u64()), (StatusCode::OK, Some(2048)), "{v}");
    let (s, e) = h.post(&format!("{path}/resize"), json!({ "size_mib": 100 })).await;
    assert_eq!((s, e["error"].as_str()), (StatusCode::CONFLICT, Some("volumes can only grow")));

    // Its data can't go while the app uses it.
    let (s, e) = h.delete(&format!("{path}?delete_data=true")).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(e["hint"], "stop it first: ca stop notes");
    assert!(has_volume());

    // Removed, data kept: the next deploy has no disk; added again, it has the same one, and
    // its real size, not the smaller one asked for.
    assert_eq!(h.delete(path).await.0, StatusCode::NO_CONTENT);
    assert_eq!(h.delete(path).await.0, StatusCode::NOT_FOUND);
    let id = h.deploy("notes").await;
    assert_eq!(h.wait_settled("notes", &id).await["status"], "running");
    assert!(h.fake.lock().unwrap().create_req(&id).volumes.is_empty());
    assert!(has_volume());
    assert_eq!(put(512).await.1["size_mib"], 2048);

    // Deleting the project keeps it, deleting it with its data does not, also when the volume
    // was not added again.
    assert_eq!(h.delete("/projects/notes").await.0, StatusCode::NO_CONTENT);
    assert!(has_volume());
    h.create_hello("notes").await;
    assert_eq!(h.delete("/projects/notes?delete_data=true").await.0, StatusCode::NO_CONTENT);
    assert!(!has_volume());
}

#[tokio::test]
async fn backups_are_made_restored_and_outlive_the_project() {
    let Some(h) = harness_vm(1).await else { return };
    // `shop-2`'s backups must never show up as `shop`'s.
    for name in ["shop", "shop-2"] {
        h.create(name, "python-fastapi-postgres").await;
        let id = h.deploy(name).await;
        assert_eq!(h.wait_settled(name, &id).await["status"], "running");
    }
    let path = "/projects/shop/backups";
    assert_eq!(h.get(path).await, (StatusCode::OK, json!([])));
    assert_eq!(h.post("/projects/shop-2/backups", json!({})).await.0, StatusCode::CREATED);

    let (s, _) = h.call(reqwest::Method::PUT, "/projects/shop/volume", Some(json!({ "mount": "/data" }))).await;
    assert_eq!(s, StatusCode::OK);
    let (s, all) = h.post(path, json!({})).await;
    assert_eq!(s, StatusCode::CREATED, "{all}");
    let sources: Vec<&str> = all.as_array().unwrap().iter().map(|b| b["source"].as_str().unwrap()).collect();
    assert_eq!(sources, ["volume", "postgres"]);
    let (s, one) = h.post(path, json!({ "source": "postgres" })).await;
    assert_eq!((s, one.as_array().unwrap().len()), (StatusCode::CREATED, 1));
    assert_eq!((one[0]["volume"].as_str(), one[0]["reason"].as_str()), (Some("shop-postgres"), Some("manual")));
    assert_eq!(h.post(path, json!({ "source": "mysql" })).await.0, StatusCode::NOT_FOUND);
    assert_eq!(h.post(path, json!({ "source": "email" })).await.0, StatusCode::BAD_REQUEST);

    // Restore: the old data is backed up first, and a grown volume keeps its size.
    let (s, v) = h.post("/projects/shop/services/postgres/resize", json!({ "size_mib": 4096 })).await;
    assert_eq!((s, v["size_mib"].as_u64()), (StatusCode::OK, Some(4096)), "{v}");
    let id = one[0]["id"].as_str().unwrap();
    let (s, r) = h.post(&format!("{path}/{id}/restore"), json!({})).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!((r["restarted_vm"].as_str(), r["previous"]["reason"].as_str()), (Some("shop-postgres"), Some("pre-restore")));
    assert_eq!(h.get("/projects/shop/services/postgres").await.1["size_mib"], 4096);

    // Another project's backup is not found through this one.
    let other = h.get("/projects/shop-2/backups").await.1[0]["id"].as_str().unwrap().to_string();
    assert_eq!(h.post(&format!("{path}/{other}/restore"), json!({})).await.0, StatusCode::NOT_FOUND);
    assert_eq!(h.delete(&format!("{path}/{other}")).await.0, StatusCode::NOT_FOUND);

    // The project and its data are deleted; its backups are still there to list, restore, delete.
    assert_eq!(h.delete("/projects/shop?delete_data=true").await.0, StatusCode::NO_CONTENT);
    let (s, left) = h.get(path).await;
    assert_eq!((s, left.as_array().unwrap().len()), (StatusCode::OK, 4));
    assert!(!h.fake.lock().unwrap().volumes.contains_key("shop-postgres"));
    assert_eq!(h.post(&format!("{path}/{id}/restore"), json!({})).await.0, StatusCode::OK);
    h.create("shop", "python-fastapi-postgres").await;
    let d = h.deploy("shop").await;
    assert_eq!(h.wait_settled("shop", &d).await["status"], "running", "runs on the restored volume");
    assert_eq!(h.delete("/projects/shop?delete_data=true").await.0, StatusCode::NO_CONTENT);
    for b in left.as_array().unwrap() {
        let id = b["id"].as_str().unwrap();
        assert_eq!(h.delete(&format!("{path}/{id}")).await.0, StatusCode::NO_CONTENT);
    }
    assert_eq!(h.get(path).await.0, StatusCode::NOT_FOUND, "neither project nor backups");
    assert_eq!(h.get("/projects/shop-2/backups").await.1.as_array().unwrap().len(), 1);
}

#[tokio::test]
async fn a_backup_is_made_every_day_and_old_ones_are_deleted() {
    let Some(h) = harness_vm(1).await else { return };
    h.create("shop", "python-fastapi-postgres").await;
    let id = h.deploy("shop").await;
    assert_eq!(h.wait_settled("shop", &id).await["status"], "running");
    let st = &h.running.state;
    let day = 86_400;
    let none: (Vec<String>, Vec<String>) = Default::default();
    assert_eq!(api::backups::run_due(st).await.unwrap(), none, "the volume is new");

    h.fake.lock().unwrap().volumes.get_mut("shop-postgres").unwrap().created_at_unix -= 2 * day;
    // Interval 0 (the default): nothing is made, although one would be due.
    let mut off = st.clone();
    let mut cfg = (*st.cfg).clone();
    cfg.backup_interval = Duration::ZERO;
    off.cfg = cfg.into();
    assert_eq!(api::backups::run_due(&off).await.unwrap(), none);

    let (made, _) = api::backups::run_due(st).await.unwrap();
    assert_eq!(made, ["shop-postgres-1000"]);
    assert_eq!(h.fake.lock().unwrap().backups[0].reason, "daily");
    assert_eq!(api::backups::run_due(st).await.unwrap(), none, "once a day");

    // A copy made by a restore is not the day's backup. And what is older than 7 days goes.
    {
        let mut f = h.fake.lock().unwrap();
        f.backups[0].created_at_unix -= 8 * day;
        f.add_backup("shop-postgres", "pre-restore");
    }
    let (made, deleted) = api::backups::run_due(st).await.unwrap();
    assert_eq!((made.len(), deleted), (1, vec!["shop-postgres-1000".to_string()]));
}

// ---------------------------------------------------------------- object storage

#[tokio::test]
async fn projects_get_their_own_bucket_in_one_shared_storage_vm() {
    let Some((h, garage)) = harness_storage().await else { return };
    h.create("photos", "python-photos").await;
    let id = h.deploy("photos").await;
    let d = h.wait_settled("photos", &id).await;
    assert_eq!(d["status"], "running", "{d}");

    let app = h.fake.lock().unwrap().create_req(&id);
    let key = app.env["S3_ACCESS_KEY_ID"].clone();
    assert_eq!(app.env["S3_BUCKET"], "app-photos-files");
    assert_eq!(app.env["AWS_ACCESS_KEY_ID"], key);
    assert!(app.env["DATABASE_URL"].starts_with("postgres://"), "its database works as before");
    assert!(app.links.iter().any(|l| l.vm == "ca-storage") && app.links.len() == 2, "{:?}", app.links);
    let node = h.fake.lock().unwrap().create_req("ca-storage");
    assert!(node.durable && node.image.as_deref() == Some("garage2") && node.volumes[0].volume == "ca-storage");
    {
        let g = garage.lock().unwrap();
        let b = &g.buckets["app-photos-files"];
        assert_eq!((b.max_size, b.cors), (Some(1 << 30), true));
        assert_eq!(b.keys, BTreeSet::from([key.clone()]));
        assert_eq!(g.keys[&key], app.env["S3_SECRET_ACCESS_KEY"]);
    }
    // The secret key is never shown.
    let (_, info) = h.get("/projects/photos/storage").await;
    assert_eq!((info["ready"].as_bool(), info["limit_mib"].as_u64(), info["files"].as_u64()), (Some(true), Some(1024), Some(0)), "{info}");
    let (_, services) = h.get("/projects/photos/services").await;
    for shown in [&info, &services, &d] {
        assert!(!shown.to_string().contains(&app.env["S3_SECRET_ACCESS_KEY"]), "{shown}");
    }

    // A redeploy finds the same bucket and key; a second project shares the VM, not the key.
    let id2 = h.deploy("photos").await;
    assert_eq!(h.wait_settled("photos", &id2).await["status"], "running");
    assert_eq!(h.fake.lock().unwrap().create_req(&id2).env, app.env);
    h.create("blog", "hello-python").await;
    let (s, v) = h.call(reqwest::Method::PUT, "/projects/blog/storage", Some(json!({ "limit_mib": 50 }))).await;
    assert_eq!((s, v["limit_mib"].as_u64(), v["requested"].as_bool()), (StatusCode::OK, Some(50), Some(true)), "{v}");
    let id3 = h.deploy("blog").await;
    assert_eq!(h.wait_settled("blog", &id3).await["status"], "running");
    let blog = h.fake.lock().unwrap().create_req(&id3);
    assert_ne!(blog.env["S3_ACCESS_KEY_ID"], key);
    assert_eq!(h.fake.lock().unwrap().creates_of("ca-storage"), 1);
    assert_eq!(garage.lock().unwrap().buckets["app-blog-files"].max_size, Some(50 << 20), "the deploy kept the limit");

    // Changing the limit, and limits that make no sense.
    let (_, v) = h.call(reqwest::Method::PUT, "/projects/photos/storage", Some(json!({ "limit_mib": 2048 }))).await;
    assert_eq!((v["limit_mib"].as_u64(), v["requested"].as_bool()), (Some(2048), Some(false)), "{v}");
    for bad in [0, 50_000] {
        let (s, e) = h.call(reqwest::Method::PUT, "/projects/photos/storage", Some(json!({ "limit_mib": bad }))).await;
        assert_eq!((s, e["code"].as_str()), (StatusCode::BAD_REQUEST, Some("invalid_request")), "{e}");
    }
    let (s, _) = h.post("/projects/photos/services/object_storage/resize", json!({ "size_mib": 4096 })).await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn files_are_kept_unless_asked_and_the_storage_vm_goes_with_the_last_bucket() {
    let Some((h, garage)) = harness_storage().await else { return };
    for p in ["shop", "blog"] {
        h.create(p, "hello-python").await;
        let (s, v) = h.call(reqwest::Method::PUT, &format!("/projects/{p}/storage"), Some(json!({}))).await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    let has_vm = || h.fake.lock().unwrap().vms.contains_key("ca-storage");
    let files = ["a.jpg", "b & c.jpg", "d.jpg"];
    garage.lock().unwrap().buckets.get_mut("app-shop-files").unwrap().files = files.map(str::to_owned).into();
    let key = garage.lock().unwrap().buckets["app-shop-files"].keys.first().unwrap().clone();

    // Files kept: the key no longer opens the bucket, until it is added again.
    let (s, e) = h.delete("/projects/shop/storage").await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{e}");
    assert!(garage.lock().unwrap().buckets["app-shop-files"].keys.is_empty());
    assert_eq!(h.get("/projects/shop/storage").await.0, StatusCode::NOT_FOUND);
    let (_, v) = h.call(reqwest::Method::PUT, "/projects/shop/storage", Some(json!({}))).await;
    assert_eq!(v["files"], 3, "{v}");
    assert_eq!(garage.lock().unwrap().buckets["app-shop-files"].keys, BTreeSet::from([key.clone()]), "the same key");

    // Deleting the project with its data; the other project is not touched.
    let (s, e) = h.delete("/projects/shop?delete_data=true").await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{e}");
    {
        let g = garage.lock().unwrap();
        assert_eq!(g.buckets.keys().collect::<Vec<_>>(), ["app-blog-files"]);
        assert_eq!(g.keys.len(), 1, "no key is left behind: {:?}", g.keys.keys());
        assert!(g.deleted_keys.contains(&key));
    }
    assert!(has_vm());

    // The last bucket in use: the VM goes, but not the volume with the kept files.
    h.delete("/projects/blog").await;
    assert!(!has_vm());
    assert!(h.fake.lock().unwrap().volumes.contains_key("ca-storage"));
    let (_, r) = h.post("/admin/reconcile", json!({})).await;
    assert_eq!(r["repaired"], json!([]), "it was removed on purpose: {r}");

    // Deleting kept files starts the VM for a moment; then nothing is left.
    h.create("blog", "hello-python").await;
    let (s, e) = h.delete("/projects/blog?delete_data=true").await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{e}");
    assert!(garage.lock().unwrap().buckets.is_empty());
    {
        let f = h.fake.lock().unwrap();
        assert!(f.vms.is_empty() && f.volumes.is_empty(), "{:?} {:?}", f.vms.keys(), f.volumes.keys());
    }
    assert_eq!(secret_count(&h).await, 0);
}

#[tokio::test]
async fn a_lost_storage_vm_is_repaired_and_a_cut_off_delete_can_be_finished() {
    let Some((h, garage)) = harness_storage().await else { return };
    h.create("shop", "hello-python").await;
    let put = || h.call(reqwest::Method::PUT, "/projects/shop/storage", Some(json!({})));
    assert_eq!(put().await.0, StatusCode::OK);
    let before = h.fake.lock().unwrap().vms.remove("ca-storage").unwrap();
    let (_, r) = h.post("/admin/reconcile", json!({})).await;
    assert_eq!((&r["repaired"], &r["unknown"]), (&json!(["ca-storage"]), &json!([])), "{r}");
    let again = h.fake.lock().unwrap().create_req("ca-storage");
    assert_eq!(again.index, Some(before.index), "its old IP");
    assert!(put().await.1["ready"].as_bool().unwrap(), "with the same admin token");

    // The storage service fails in the middle of a delete: nothing is lost, and it can be
    // finished or, as here, undone by adding the storage again.
    garage.lock().unwrap().broken = true;
    let (s, e) = h.delete("/projects/shop/storage?delete_data=true").await;
    assert!(s.is_server_error(), "{e}");
    assert_eq!(h.get("/projects/shop/storage").await.1["ready"], false);
    {
        let mut g = garage.lock().unwrap();
        g.broken = false;
        // It got as far as deleting the key, which can't come back under the same id.
        let key = g.keys.pop_first().unwrap().0;
        g.deleted_keys.insert(key.clone());
        g.buckets.get_mut("app-shop-files").unwrap().keys.clear();
    }
    let (s, v) = put().await;
    assert_eq!((s, v["ready"].as_bool()), (StatusCode::OK, Some(true)), "{v}");
    let b_keys = garage.lock().unwrap().buckets["app-shop-files"].keys.clone();
    assert_eq!(b_keys.len(), 1);
    assert!(!garage.lock().unwrap().deleted_keys.contains(b_keys.first().unwrap()), "a new key");
}

#[tokio::test]
async fn a_missing_storage_image_fails_the_deploy_with_what_to_do() {
    let Some((h, _)) = harness_storage().await else { return };
    h.create("photos", "python-photos").await;
    h.fake.lock().unwrap().missing_images.insert("garage2".into());
    let id = h.deploy("photos").await;
    let d = h.wait_settled("photos", &id).await;
    assert_eq!(d["error_code"], "image_missing", "{d}");
    assert!(d["error"].as_str().unwrap().contains("build-runtime.sh garage2"), "{d}");
    // Nothing was started, so the project can be deleted.
    assert_eq!(h.delete("/projects/photos?delete_data=true").await.0, StatusCode::NO_CONTENT);
}

// ---------------------------------------------------------------- round 4

#[tokio::test]
async fn the_kill_switch_stops_everything_until_the_next_deploy() {
    let Some(h) = harness_vm(2).await else { return };
    let mut first = BTreeMap::new();
    for p in ["shop", "blog"] {
        h.create(p, "python-fastapi-postgres").await;
        let id = h.deploy(p).await;
        assert_eq!(h.wait_settled(p, &id).await["status"], "running");
        first.insert(p, id);
    }
    let before = h.fake.lock().unwrap().vms["shop-postgres"].clone();
    // A third app is being deployed; it would wait for its health check.
    h.create_hello("slow").await;
    h.fake.lock().unwrap().ready = ReadyMode::Never;
    let slow = h.deploy("slow").await;
    for _ in 0..100 {
        if h.fake.lock().unwrap().vms.contains_key(&slow) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let (s, r) = h.post("/admin/stop-all", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["cancelled_deploys"], json!([slow]));
    assert_eq!(r["stopped"].as_array().unwrap().len(), 6, "3 apps and their databases: {r}");
    h.fake.lock().unwrap().ready = ReadyMode::Ready;
    assert_eq!(h.wait_settled("slow", &slow).await["status"], "cancelled");
    for p in ["shop", "blog"] {
        let (_, v) = h.get(&format!("/projects/{p}")).await;
        assert!(v["deployment"].is_null(), "{v}");
        assert_eq!(h.get(&format!("/projects/{p}/deployments/{}", first[p])).await.1["status"], "stopped");
        let (_, svc) = h.get(&format!("/projects/{p}/services/postgres")).await;
        assert_eq!((&svc["state"], &svc["ready"]), (&json!("stopped"), &json!(false)), "{svc}");
    }

    // Nothing comes back by itself, however often reconcile runs, or after a restart.
    for _ in 0..3 {
        let (_, r) = h.post("/admin/reconcile", json!({})).await;
        assert_eq!((&r["repaired"], &r["lost"]), (&json!([]), &json!([])), "{r}");
    }
    let (_, again) = serve(config_vm(&h.db_url, &h.fake_url, 1)).await;
    drop(again);
    {
        let f = h.fake.lock().unwrap();
        assert!(f.vms.is_empty(), "{:?}", f.vms.keys());
        assert_eq!(f.volumes.len(), 3, "the data is kept");
    }

    // A deploy starts its own project's database again, and no other.
    let url = h.fake.lock().unwrap().create_req(&first["shop"]).env["DATABASE_URL"].clone();
    let id = h.deploy("shop").await;
    assert_eq!(h.wait_settled("shop", &id).await["status"], "running");
    {
        let f = h.fake.lock().unwrap();
        assert_eq!(f.vms.keys().collect::<Vec<_>>(), [&id, "shop-postgres"]);
        assert_eq!(f.create_req("shop-postgres").volumes[0].volume, "shop-postgres");
        assert_eq!(f.create_req("shop-postgres").index, Some(before.index), "its old address");
        assert_eq!(f.create_req(&id).env["DATABASE_URL"], url, "the same password");
    }
    // From now on it is looked after as before.
    h.fake.lock().unwrap().vms.remove("shop-postgres");
    let (_, r) = h.post("/admin/reconcile", json!({})).await;
    assert_eq!(r["repaired"], json!(["shop-postgres"]), "{r}");
}

#[tokio::test]
async fn the_storage_vm_stays_stopped_until_a_project_with_a_bucket_is_deployed() {
    let Some((h, garage)) = harness_storage().await else { return };
    for p in ["shop", "blog"] {
        h.create(p, "hello-python").await;
        let (s, v) = h.call(reqwest::Method::PUT, &format!("/projects/{p}/storage"), Some(json!({}))).await;
        assert_eq!(s, StatusCode::OK, "{v}");
    }
    let has_vm = || h.fake.lock().unwrap().vms.contains_key("ca-storage");
    h.post("/admin/stop-all", json!({})).await;
    h.post("/admin/reconcile", json!({})).await;
    assert!(!has_vm());
    let (_, v) = h.get("/projects/shop/storage").await;
    assert_eq!((&v["state"], &v["ready"]), (&json!("stopped"), &json!(false)), "{v}");

    // Deleting one project's files needs the VM for a moment; then it is off again.
    let (s, e) = h.delete("/projects/blog?delete_data=true").await;
    assert_eq!(s, StatusCode::NO_CONTENT, "{e}");
    assert_eq!(garage.lock().unwrap().buckets.len(), 1);
    h.post("/admin/reconcile", json!({})).await;
    assert!(!has_vm(), "shop is not deployed");

    let id = h.deploy("shop").await;
    assert_eq!(h.wait_settled("shop", &id).await["status"], "running");
    assert!(has_vm());
    assert_eq!(h.get("/projects/shop/storage").await.1["ready"], true);
}

#[tokio::test]
async fn an_app_that_is_booted_again_after_a_reboot_is_not_lost() {
    let Some(h) = harness(1).await else { return };
    h.create_hello("web").await;
    let id = h.deploy("web").await;
    assert_eq!(h.wait_settled("web", &id).await["status"], "running");
    h.fake.lock().unwrap().vms.get_mut(&id).unwrap().state = "restarting".into();
    let (_, r) = h.post("/admin/reconcile", json!({})).await;
    assert_eq!((&r["lost"], &r["removed"]), (&json!([]), &json!([])), "{r}");

    // The host agent gave up on it.
    h.fake.lock().unwrap().vms.get_mut(&id).unwrap().state = "exited".into();
    let (_, r) = h.post("/admin/reconcile", json!({})).await;
    assert_eq!(r["lost"], json!([id]), "{r}");
}
