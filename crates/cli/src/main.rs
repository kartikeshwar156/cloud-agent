//! `ca` — command-line client for the control plane (and, for debugging, the host agent).
//!
//! Exit codes (for scripts and agents):
//!   0  success; for `deploy`, the deployment is running
//!   1  failed (the deployment failed, the API returned an error, the API is unreachable)
//!   2  needs input: the request must change (e.g. no start command was detected; bad arguments)
//!
//! `--format json` prints exactly one JSON document on stdout: the result, or on failure
//! `{"error", "code", "hint"}` (a failed deploy prints the deployment, which has `error` and
//! `error_code`). Progress lines go to stderr only in text mode.

use std::process::ExitCode;

use clap::{Parser, Subcommand, ValueEnum};
use proto::error_code;
use serde_json::{json, Value};

#[derive(Parser)]
#[command(name = "ca", about = "cloud-agent: deploy apps into Firecracker microVMs")]
struct Cli {
    #[arg(long, env = "CA_API_URL", default_value = "http://127.0.0.1:8080")]
    api: String,
    #[arg(long, env = "CA_HOSTAGENT_URL", default_value = "http://127.0.0.1:7070")]
    hostagent: String,
    #[arg(long, env = "CA_API_TOKEN", hide_env_values = true)]
    token: Option<String>,
    /// Output format. `json`: one JSON document on stdout, nothing on stderr.
    #[arg(long, global = true, value_enum, default_value_t = Format::Text, env = "CA_FORMAT")]
    format: Format,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Format {
    Text,
    Json,
}

#[derive(Clone, Copy, ValueEnum)]
enum Kind {
    Web,
    Worker,
}

#[derive(Clone, Copy, ValueEnum)]
enum LogKindArg {
    Runtime,
    Build,
    Deploy,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show what the platform would provision for a directory (runs locally, deploys nothing).
    Analyze { path: String },
    /// Register a project directory.
    Create { name: String, path: String },
    /// Deploy (or redeploy) a project and wait until it is running or has failed.
    Deploy {
        name: String,
        /// web (has a port and a URL) or worker (background process, no port).
        #[arg(long, value_enum)]
        kind: Option<Kind>,
        #[arg(long)]
        start: Option<String>,
        /// Override the detected build command (runs in a build VM before the app boots).
        #[arg(long, conflicts_with = "no_build")]
        build: Option<String>,
        /// Skip the build step.
        #[arg(long)]
        no_build: bool,
        #[arg(long)]
        port: Option<u16>,
        /// Memory of the app's VM, e.g. 1024 (MB) or 2G. Kept for later deploys (default 512).
        #[arg(long, value_parser = parse_size)]
        memory: Option<u32>,
        /// CPUs of the app's VM. Kept for later deploys (default 1).
        #[arg(long)]
        cpus: Option<u8>,
        /// Return as soon as the deploy is queued.
        #[arg(long)]
        no_wait: bool,
    },
    /// Deployment history of a project, newest first; or one deployment with --id.
    Deployments {
        name: String,
        #[arg(long)]
        id: Option<String>,
    },
    /// Show a project and its deployment.
    Status { name: String },
    /// Logs of a deployment: the VM console (runtime), the build output, or the pipeline steps.
    Logs {
        name: String,
        #[arg(long, value_enum, default_value_t = LogKindArg::Runtime)]
        kind: LogKindArg,
        /// A deployment id (default: the newest one that has this kind of log).
        #[arg(long)]
        deployment: Option<String>,
        #[arg(long)]
        lines: Option<u32>,
    },
    /// Stop a project's deployment.
    Stop { name: String },
    /// A project's databases (each in its own VM): list them, or add/show/logs/remove one.
    Services {
        name: String,
        #[command(subcommand)]
        action: Option<ServiceCmd>,
    },
    /// The app's own persistent disk: show it, or add/resize/remove it.
    Volume {
        name: String,
        #[command(subcommand)]
        action: Option<VolumeCmd>,
    },
    /// Storage for the app's files (photos, uploads): a private S3-compatible bucket. Show it,
    /// or add/remove it.
    Storage {
        name: String,
        #[command(subcommand)]
        action: Option<StorageCmd>,
    },
    /// Backups of a project's databases and volume: list them, or create/restore/delete one.
    /// Also works after the project was deleted.
    Backups {
        name: String,
        #[command(subcommand)]
        action: Option<BackupCmd>,
    },
    /// Delete a project: its app VM and its database VMs. The data (volumes, files in its
    /// bucket) and the passwords are kept, unless --delete-data.
    Delete {
        name: String,
        /// Also delete the databases' and the app's volumes, the files, and the passwords. Backups are
        /// kept until they expire (see `ca backups`).
        #[arg(long, requires = "confirm")]
        delete_data: bool,
        /// Required with --delete-data.
        #[arg(long)]
        confirm: bool,
    },
    /// Kill switch: stop every VM of every project (apps, databases, storage) and end running
    /// deploys. Data, passwords and addresses are kept. Databases start again only with the next
    /// deploy of their project.
    StopAll {
        /// Required.
        #[arg(long, required = true)]
        confirm: bool,
    },
    /// List projects.
    Projects,
    /// List VMs on the host agent (debugging).
    Vms,
}

#[derive(Subcommand)]
enum VolumeCmd {
    /// Add a disk that is kept across deploys. The next deploy mounts it.
    Add {
        /// Where the app sees it, e.g. /data.
        mount: String,
        /// e.g. 512M, 2G.
        #[arg(long, default_value = "1G", value_parser = parse_size)]
        size: u32,
    },
    /// Grow it (it can't shrink). A running app is restarted.
    Resize {
        #[arg(long, value_parser = parse_size)]
        size: u32,
    },
    /// Take it away from the next deploy. The data is kept unless --delete-data.
    Remove {
        /// Also delete the data. The app must be stopped.
        #[arg(long, requires = "confirm")]
        delete_data: bool,
        /// Required with --delete-data.
        #[arg(long)]
        confirm: bool,
    },
}

#[derive(Subcommand)]
enum StorageCmd {
    /// Add a bucket, or change the limit of the one it has. The next deploy gets its S3_* and
    /// AWS_* env vars.
    Add {
        /// The most it may hold, e.g. 500M, 5G. Default: 1G, or unchanged.
        #[arg(long, value_parser = parse_size)]
        limit: Option<u32>,
    },
    /// Its size, limit, addresses and env var names (never the secret key). The default.
    Show,
    /// Take the bucket away; the app loses access at once. The files are kept unless
    /// --delete-data.
    Remove {
        /// Also delete all its files. Cannot be undone.
        #[arg(long, requires = "confirm")]
        delete_data: bool,
        /// Required with --delete-data.
        #[arg(long)]
        confirm: bool,
    },
}

#[derive(Subcommand)]
enum BackupCmd {
    /// Back up now: everything, or one of postgres, redis, mysql, mongo, volume.
    Create { source: Option<String> },
    /// Replace the data with a backup's. What is there now is backed up first. The database (or
    /// the app, for its volume) restarts.
    Restore {
        id: String,
        /// Required: the current data is replaced.
        #[arg(long, required = true)]
        confirm: bool,
    },
    Delete {
        id: String,
        #[arg(long, required = true)]
        confirm: bool,
    },
}

/// `512M`, `2G`, or a plain number of MiB -> MiB.
fn parse_size(s: &str) -> Result<u32, String> {
    let upper = s.trim().to_ascii_uppercase();
    let upper = upper.trim_end_matches('B').trim_end_matches('I');
    let (digits, unit) = match upper.strip_suffix('G') {
        Some(d) => (d, 1024),
        None => (upper.strip_suffix('M').unwrap_or(upper), 1),
    };
    let n: u32 = digits.parse().map_err(|_| format!("{s:?} is not a size; use e.g. 512M or 2G"))?;
    n.checked_mul(unit).filter(|n| *n > 0).ok_or_else(|| format!("{s:?} is out of range"))
}

#[derive(Subcommand)]
enum ServiceCmd {
    /// Add a database VM even if the analyzer did not detect one: postgres, redis (Valkey),
    /// mysql or mongo (FerretDB).
    /// Waits until it is ready; the next deploy gets its env vars.
    Add { kind: String },
    /// One service: VM, address, state, env var names, connection URL (password masked).
    Show { kind: String },
    /// The database VM's console.
    Logs {
        kind: String,
        #[arg(long)]
        lines: Option<u32>,
    },
    /// Grow the database's volume (it can't shrink). The database restarts.
    Resize {
        kind: String,
        /// The new size, e.g. 4G.
        #[arg(long, value_parser = parse_size)]
        size: u32,
    },
    /// Stop and remove the database VM. Its data and password are kept unless --delete-data.
    Remove {
        kind: String,
        /// Also delete its volume and password. Cannot be undone.
        #[arg(long, requires = "confirm")]
        delete_data: bool,
        /// Required with --delete-data.
        #[arg(long)]
        confirm: bool,
    },
}

/// Why a command failed: the error body to print and the exit code.
struct Failure {
    exit: u8,
    body: Value,
}

impl Failure {
    fn new(code: &str, error: impl Into<String>, hint: Option<&str>) -> Self {
        let mut body = json!({ "error": error.into(), "code": code });
        if let Some(h) = hint {
            body["hint"] = json!(h);
        }
        Self { exit: exit_for(code), body }
    }
}

fn exit_for(code: &str) -> u8 {
    if error_code::needs_input(code) {
        2
    } else {
        1
    }
}

/// What a successful command prints.
enum Output {
    Json(Value),
    /// Log lines: printed one per line in text mode, as the whole object in JSON mode.
    Lines(Value),
    Message(String, Value),
    /// A table in text mode.
    Backups(Value),
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli).await {
        Ok(out) => {
            print_output(cli.format, out);
            ExitCode::SUCCESS
        }
        Err(f) => {
            match cli.format {
                Format::Json => println!("{}", f.body),
                Format::Text => {
                    eprintln!("error: {}", f.body["error"].as_str().unwrap_or("unknown error"));
                    if let Some(hint) = f.body["hint"].as_str() {
                        eprintln!("hint: {hint}");
                    }
                }
            }
            ExitCode::from(f.exit)
        }
    }
}

async fn run(cli: &Cli) -> Result<Output, Failure> {
    let http = reqwest::Client::new();
    match &cli.cmd {
        Cmd::Analyze { path } => {
            let manifest = analyzer::analyze(std::path::Path::new(path))
                .map_err(|e| Failure::new(error_code::INVALID_REQUEST, format!("{e:#}"), None))?;
            Ok(Output::Json(serde_json::to_value(manifest).unwrap_or_default()))
        }
        Cmd::Create { name, path } => {
            let path = std::fs::canonicalize(path)
                .map_err(|_| Failure::new(error_code::INVALID_REQUEST, format!("{path} not found"), None))?;
            let body = json!({ "name": name, "path": path.to_string_lossy() });
            Ok(Output::Json(call(cli, &http, reqwest::Method::POST, "/projects", Some(body)).await?))
        }
        Cmd::Deploy { name, kind, start, build, no_build, port, memory, cpus, no_wait } => {
            let mut body = json!({ "start_command": start, "port": port, "mem_mib": memory, "vcpus": cpus });
            if let Some(k) = kind {
                body["kind"] = json!(match k {
                    Kind::Web => "web",
                    Kind::Worker => "worker",
                });
            }
            if *no_build {
                body["build_command"] = json!("");
            } else if let Some(b) = build {
                body["build_command"] = json!(b);
            }
            let path = format!("/projects/{name}/deploy");
            let queued = call(cli, &http, reqwest::Method::POST, &path, Some(body)).await?;
            if *no_wait {
                return Ok(Output::Json(queued));
            }
            let id = queued["id"].as_str().unwrap_or_default().to_string();
            let done = wait_for_deployment(cli, &http, name, &id).await?;
            if done["status"] == "running" {
                return Ok(Output::Json(done));
            }
            // Failed (or stopped/cancelled meanwhile): print the deployment, exit non-zero.
            let code = done["error_code"].as_str().unwrap_or(error_code::DEPLOY_FAILED).to_string();
            if cli.format == Format::Text {
                println!("{}", serde_json::to_string_pretty(&done).unwrap_or_default());
                let hint = match code.as_str() {
                    error_code::BUILD_FAILED => format!("see the build output: ca logs {name} --kind build"),
                    error_code::OUT_OF_MEMORY => format!("`error` above says how much memory to try; its console: ca logs {name} --deployment {id}"),
                    error_code::IMAGE_MISSING => "an operator must install the runtime image on the host".into(),
                    error_code::SERVICE_FAILED => format!("`error` above says which service; a database's console: ca services {name} logs <kind>"),
                    _ => format!("see the console: ca logs {name} --deployment {id}"),
                };
                let status = done["status"].as_str().unwrap_or_default();
                return Err(Failure::new(&code, format!("deployment {id} {status} ({code})"), Some(&hint)));
            }
            Err(Failure { exit: exit_for(&code), body: done })
        }
        Cmd::Deployments { name, id } => {
            let path = match id {
                Some(id) => format!("/projects/{name}/deployments/{id}"),
                None => format!("/projects/{name}/deployments"),
            };
            Ok(Output::Json(call(cli, &http, reqwest::Method::GET, &path, None).await?))
        }
        Cmd::Status { name } => {
            Ok(Output::Json(call(cli, &http, reqwest::Method::GET, &format!("/projects/{name}"), None).await?))
        }
        Cmd::Logs { name, kind, deployment, lines } => {
            let kind = match kind {
                LogKindArg::Runtime => "runtime",
                LogKindArg::Build => "build",
                LogKindArg::Deploy => "deploy",
            };
            let mut path = format!("/projects/{name}/logs?kind={kind}");
            if let Some(d) = deployment {
                path.push_str(&format!("&deployment={d}"));
            }
            if let Some(n) = lines {
                path.push_str(&format!("&lines={n}"));
            }
            Ok(Output::Lines(call(cli, &http, reqwest::Method::GET, &path, None).await?))
        }
        Cmd::Stop { name } => {
            call(cli, &http, reqwest::Method::DELETE, &format!("/projects/{name}/deploy"), None).await?;
            Ok(Output::Message(format!("stopped {name}"), json!({ "stopped": name })))
        }
        Cmd::Services { name, action } => {
            let base = format!("/projects/{name}/services");
            match action {
                None => Ok(Output::Json(call(cli, &http, reqwest::Method::GET, &base, None).await?)),
                Some(ServiceCmd::Add { kind }) => {
                    if cli.format == Format::Text {
                        eprintln!("starting the {kind} VM of {name} (the first boot can take a minute)...");
                    }
                    let body = json!({ "kind": kind });
                    Ok(Output::Json(call(cli, &http, reqwest::Method::POST, &base, Some(body)).await?))
                }
                Some(ServiceCmd::Show { kind }) => {
                    Ok(Output::Json(call(cli, &http, reqwest::Method::GET, &format!("{base}/{kind}"), None).await?))
                }
                Some(ServiceCmd::Logs { kind, lines }) => {
                    let mut path = format!("{base}/{kind}/logs");
                    if let Some(n) = lines {
                        path.push_str(&format!("?lines={n}"));
                    }
                    Ok(Output::Lines(call(cli, &http, reqwest::Method::GET, &path, None).await?))
                }
                Some(ServiceCmd::Resize { kind, size }) => {
                    let body = json!({ "size_mib": size });
                    Ok(Output::Json(call(cli, &http, reqwest::Method::POST, &format!("{base}/{kind}/resize"), Some(body)).await?))
                }
                Some(ServiceCmd::Remove { kind, delete_data, .. }) => {
                    let path = format!("{base}/{kind}?delete_data={delete_data}");
                    call(cli, &http, reqwest::Method::DELETE, &path, None).await?;
                    let what = if *delete_data { "removed, data deleted" } else { "removed, data kept" };
                    Ok(Output::Message(
                        format!("{kind} of {name}: {what}"),
                        json!({ "removed": kind, "project": name, "data_deleted": delete_data }),
                    ))
                }
            }
        }
        Cmd::Volume { name, action } => {
            let base = format!("/projects/{name}/volume");
            match action {
                None => Ok(Output::Json(call(cli, &http, reqwest::Method::GET, &base, None).await?)),
                Some(VolumeCmd::Add { mount, size }) => {
                    let body = json!({ "mount": mount, "size_mib": size });
                    let v = call(cli, &http, reqwest::Method::PUT, &base, Some(body)).await?;
                    if cli.format == Format::Text {
                        eprintln!("the next deploy mounts it: ca deploy {name}");
                    }
                    Ok(Output::Json(v))
                }
                Some(VolumeCmd::Resize { size }) => {
                    let body = json!({ "size_mib": size });
                    Ok(Output::Json(call(cli, &http, reqwest::Method::POST, &format!("{base}/resize"), Some(body)).await?))
                }
                Some(VolumeCmd::Remove { delete_data, .. }) => {
                    call(cli, &http, reqwest::Method::DELETE, &format!("{base}?delete_data={delete_data}"), None).await?;
                    let what = if *delete_data { "removed, data deleted" } else { "removed from the next deploy, data kept" };
                    Ok(Output::Message(
                        format!("volume of {name}: {what}"),
                        json!({ "removed": "volume", "project": name, "data_deleted": delete_data }),
                    ))
                }
            }
        }
        Cmd::Storage { name, action } => {
            let base = format!("/projects/{name}/storage");
            match action {
                None | Some(StorageCmd::Show) => Ok(Output::Json(call(cli, &http, reqwest::Method::GET, &base, None).await?)),
                Some(StorageCmd::Add { limit }) => {
                    if cli.format == Format::Text {
                        eprintln!("preparing the bucket of {name} (the first one starts the storage VM)...");
                    }
                    let body = json!({ "limit_mib": limit });
                    let v = call(cli, &http, reqwest::Method::PUT, &base, Some(body)).await?;
                    if cli.format == Format::Text {
                        eprintln!("a new bucket reaches the app with the next deploy: ca deploy {name}");
                    }
                    Ok(Output::Json(v))
                }
                Some(StorageCmd::Remove { delete_data, .. }) => {
                    call(cli, &http, reqwest::Method::DELETE, &format!("{base}?delete_data={delete_data}"), None).await?;
                    let what = if *delete_data { "removed, files deleted" } else { "removed, files kept" };
                    Ok(Output::Message(
                        format!("storage of {name}: {what}"),
                        json!({ "removed": "storage", "project": name, "data_deleted": delete_data }),
                    ))
                }
            }
        }
        Cmd::Backups { name, action } => {
            let base = format!("/projects/{name}/backups");
            match action {
                None => Ok(Output::Backups(call(cli, &http, reqwest::Method::GET, &base, None).await?)),
                Some(BackupCmd::Create { source }) => {
                    let body = json!({ "source": source });
                    Ok(Output::Backups(call(cli, &http, reqwest::Method::POST, &base, Some(body)).await?))
                }
                Some(BackupCmd::Restore { id, .. }) => {
                    let r = call(cli, &http, reqwest::Method::POST, &format!("{base}/{id}/restore"), None).await?;
                    let mut msg = format!("restored {id}");
                    if let Some(vm) = r["restarted_vm"].as_str() {
                        msg.push_str(&format!("; restarted {vm}"));
                    }
                    if let Some(prev) = r["previous"]["id"].as_str() {
                        msg.push_str(&format!("\nthe data it replaced is in backup {prev}"));
                    }
                    Ok(Output::Message(msg, r))
                }
                Some(BackupCmd::Delete { id, .. }) => {
                    call(cli, &http, reqwest::Method::DELETE, &format!("{base}/{id}"), None).await?;
                    Ok(Output::Message(format!("deleted backup {id}"), json!({ "deleted": id })))
                }
            }
        }
        Cmd::Delete { name, delete_data, .. } => {
            let path = format!("/projects/{name}?delete_data={delete_data}");
            call(cli, &http, reqwest::Method::DELETE, &path, None).await?;
            let what = if *delete_data { "data deleted; backups are kept until they expire" } else { "data kept" };
            Ok(Output::Message(format!("deleted {name} ({what})"), json!({ "deleted": name, "data_deleted": delete_data })))
        }
        Cmd::StopAll { .. } => {
            if cli.format == Format::Text {
                eprintln!("stopping all VMs (databases get time to shut down cleanly)...");
            }
            let r = call(cli, &http, reqwest::Method::POST, "/admin/stop-all", None).await?;
            let names = |key: &str| -> Vec<String> {
                let list = r[key].as_array().into_iter().flatten();
                list.filter_map(|v| v.as_str().map(str::to_owned)).collect()
            };
            let (unreachable, failed) = (names("unreachable_hosts"), names("failed"));
            if !unreachable.is_empty() || !failed.is_empty() {
                let mut body = r.clone();
                body["error"] = json!(format!("not everything was stopped: hosts not reached {unreachable:?}, VMs left {failed:?}"));
                body["code"] = json!(error_code::INTERNAL);
                body["hint"] = json!("check that the host agent runs, then run the command again");
                return Err(Failure { exit: 1, body });
            }
            let stopped = names("stopped");
            let mut msg = format!("stopped {} VMs", stopped.len());
            for id in &stopped {
                msg.push_str(&format!("\n  {id}"));
            }
            msg.push_str("\nthe data is kept; `ca deploy NAME` starts a project again");
            Ok(Output::Message(msg, r))
        }
        Cmd::Projects => Ok(Output::Json(call(cli, &http, reqwest::Method::GET, "/projects", None).await?)),
        Cmd::Vms => {
            let url = format!("{}/vms", cli.hostagent);
            let resp = http.get(&url).send().await.map_err(|e| {
                Failure::new("unreachable", format!("is the host agent running at {}? {e}", cli.hostagent), None)
            })?;
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            if !status.is_success() {
                return Err(Failure::new(error_code::INTERNAL, format!("{status}: {text}"), None));
            }
            Ok(Output::Json(serde_json::from_str(&text).unwrap_or(Value::Null)))
        }
    }
}

async fn call(
    cli: &Cli,
    http: &reqwest::Client,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> Result<Value, Failure> {
    let mut req = http.request(method, format!("{}{path}", cli.api));
    if let Some(token) = &cli.token {
        req = req.bearer_auth(token);
    }
    if let Some(body) = body {
        req = req.json(&body);
    }
    let resp = req.send().await.map_err(|e| {
        Failure::new(
            "unreachable",
            format!("is the control plane running at {}? {e}", cli.api),
            Some("start it with ./scripts/dev-api.sh"),
        )
    })?;
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        // The control plane answers {"error", "code", "hint"}; anything else is wrapped.
        let body: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        let code = body["code"].as_str().unwrap_or(error_code::INTERNAL).to_string();
        let error = body["error"].as_str().map_or_else(|| format!("{status}: {text}"), str::to_owned);
        return Err(Failure::new(&code, error, body["hint"].as_str()));
    }
    Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
}

/// Polls until the deployment is no longer in progress (max 30 minutes: builds can be long).
async fn wait_for_deployment(cli: &Cli, http: &reqwest::Client, name: &str, id: &str) -> Result<Value, Failure> {
    let path = format!("/projects/{name}/deployments/{id}");
    let mut last_status = String::new();
    for _ in 0..3600 {
        let d = call(cli, http, reqwest::Method::GET, &path, None).await?;
        let status = d["status"].as_str().unwrap_or_default().to_string();
        if status != last_status {
            if cli.format == Format::Text {
                eprintln!("{id}: {status}");
            }
            last_status = status.clone();
        }
        let in_progress = proto::DeploymentStatus::parse(&status).is_some_and(|s| s.in_progress());
        if !in_progress {
            return Ok(d);
        }
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
    Err(Failure::new(
        "timeout",
        format!("deployment {id} still {last_status} after 30 minutes"),
        Some(&format!("check it with: ca deployments {name} --id {id}")),
    ))
}

fn print_backups(v: &Value) {
    let rows = v.as_array().cloned().unwrap_or_default();
    if rows.is_empty() {
        println!("no backups");
        return;
    }
    println!("{:<46} {:<9} {:<12} {:>9} {:>10} {:>8}", "ID", "SOURCE", "REASON", "AGE", "STORED", "PAUSED");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    for b in &rows {
        let age = now.saturating_sub(b["created_at_unix"].as_u64().unwrap_or(now));
        let age = match age {
            0..=119 => format!("{age}s"),
            120..=7199 => format!("{}m", age / 60),
            7200..=172_799 => format!("{}h", age / 3600),
            _ => format!("{}d", age / 86_400),
        };
        println!(
            "{:<46} {:<9} {:<12} {:>9} {:>6} MiB {:>5} ms",
            b["id"].as_str().unwrap_or_default(),
            b["source"].as_str().unwrap_or_default(),
            b["reason"].as_str().unwrap_or_default(),
            age,
            b["stored_bytes"].as_u64().unwrap_or(0).div_ceil(1024 * 1024),
            b["paused_ms"].as_u64().unwrap_or(0),
        );
    }
}

fn print_output(format: Format, out: Output) {
    match (format, out) {
        (Format::Json, Output::Json(v) | Output::Lines(v) | Output::Message(_, v) | Output::Backups(v)) => println!("{v}"),
        (Format::Text, Output::Backups(v)) => print_backups(&v),
        (Format::Text, Output::Json(v)) => {
            if !v.is_null() {
                println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
            }
        }
        (Format::Text, Output::Lines(v)) => {
            for line in v["lines"].as_array().into_iter().flatten() {
                println!("{}", line.as_str().unwrap_or_default());
            }
        }
        (Format::Text, Output::Message(m, _)) => println!("{m}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(parse_size("2G"), Ok(2048));
        assert_eq!(parse_size("512m"), Ok(512));
        assert_eq!(parse_size("1GiB"), Ok(1024));
        assert_eq!(parse_size("300"), Ok(300));
        for bad in ["", "0", "big", "1T", "9999999G", "-1G"] {
            assert!(parse_size(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn deploy_takes_a_size() {
        let cli = Cli::try_parse_from(["ca", "deploy", "web", "--memory", "1G", "--cpus", "2"]).unwrap();
        assert!(matches!(cli.cmd, Cmd::Deploy { memory: Some(1024), cpus: Some(2), .. }));
    }

    #[test]
    fn replacing_or_deleting_data_needs_confirm() {
        let parse = |args: &[&str]| Cli::try_parse_from([&["ca"], args].concat()).is_ok();
        assert!(!parse(&["backups", "shop", "restore", "shop-postgres-1"]));
        assert!(parse(&["backups", "shop", "restore", "shop-postgres-1", "--confirm"]));
        assert!(!parse(&["volume", "shop", "remove", "--delete-data"]));
        assert!(parse(&["volume", "shop", "remove"]));
        assert!(parse(&["volume", "shop", "add", "/data", "--size", "2G"]));
        assert!(!parse(&["stop-all"]) && parse(&["stop-all", "--confirm"]));
        assert!(!parse(&["storage", "shop", "remove", "--delete-data"]));
        assert!(parse(&["storage", "shop", "remove", "--delete-data", "--confirm"]));
        assert!(parse(&["storage", "shop", "add", "--limit", "5G"]) && parse(&["storage", "shop"]));
    }
}
