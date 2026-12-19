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
    /// Delete a project: its app VM and its database VMs. The databases' data (volumes) and
    /// passwords are kept, unless --delete-data.
    Delete {
        name: String,
        /// Also delete the databases' volumes and passwords. Cannot be undone.
        #[arg(long, requires = "confirm")]
        delete_data: bool,
        /// Required with --delete-data.
        #[arg(long)]
        confirm: bool,
    },
    /// List projects.
    Projects,
    /// List VMs on the host agent (debugging).
    Vms,
}

#[derive(Subcommand)]
enum ServiceCmd {
    /// Add a database VM even if the analyzer did not detect one (postgres, redis/valkey).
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
        Cmd::Deploy { name, kind, start, build, no_build, port, no_wait } => {
            let mut body = json!({ "start_command": start, "port": port });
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
                    error_code::IMAGE_MISSING => "an operator must install the runtime image on the host".into(),
                    error_code::SERVICE_FAILED => format!("see the database console: ca services {name} logs <kind>"),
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
        Cmd::Delete { name, delete_data, .. } => {
            let path = format!("/projects/{name}?delete_data={delete_data}");
            call(cli, &http, reqwest::Method::DELETE, &path, None).await?;
            let what = if *delete_data { "database data deleted" } else { "database data kept" };
            Ok(Output::Message(format!("deleted {name} ({what})"), json!({ "deleted": name, "data_deleted": delete_data })))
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

fn print_output(format: Format, out: Output) {
    match (format, out) {
        (Format::Json, Output::Json(v) | Output::Lines(v) | Output::Message(_, v)) => println!("{v}"),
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
