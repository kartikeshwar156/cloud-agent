//! `ca` — command-line client for the control plane (and, for debugging, the host agent).

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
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
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Show what the platform would provision for a directory (runs locally, deploys nothing).
    Analyze { path: String },
    /// Register a project directory.
    Create { name: String, path: String },
    /// Deploy (or redeploy) a project.
    Deploy {
        name: String,
        #[arg(long)]
        start: Option<String>,
        #[arg(long)]
        port: Option<u16>,
    },
    /// Show a project and its deployment.
    Status { name: String },
    /// Tail the VM console of a project.
    Logs { name: String },
    /// Stop a project's deployment.
    Stop { name: String },
    /// List projects.
    Projects,
    /// List VMs on the host agent (debugging).
    Vms,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let http = reqwest::Client::new();

    match &cli.cmd {
        Cmd::Analyze { path } => {
            let manifest = analyzer::analyze(std::path::Path::new(path))?;
            println!("{}", serde_json::to_string_pretty(&manifest)?);
        }
        Cmd::Create { name, path } => {
            let path = std::fs::canonicalize(path).with_context(|| format!("{path} not found"))?;
            let body = json!({ "name": name, "path": path.to_string_lossy() });
            print(call(&cli, &http, reqwest::Method::POST, "/projects", Some(body)).await?);
        }
        Cmd::Deploy { name, start, port } => {
            let body = json!({ "start_command": start, "port": port });
            let path = format!("/projects/{name}/deploy");
            print(call(&cli, &http, reqwest::Method::POST, &path, Some(body)).await?);
        }
        Cmd::Status { name } => {
            print(call(&cli, &http, reqwest::Method::GET, &format!("/projects/{name}"), None).await?)
        }
        Cmd::Logs { name } => {
            let v = call(&cli, &http, reqwest::Method::GET, &format!("/projects/{name}/logs"), None).await?;
            for line in v["lines"].as_array().into_iter().flatten() {
                println!("{}", line.as_str().unwrap_or_default());
            }
        }
        Cmd::Stop { name } => {
            call(&cli, &http, reqwest::Method::DELETE, &format!("/projects/{name}/deploy"), None).await?;
            println!("stopped {name}");
        }
        Cmd::Projects => print(call(&cli, &http, reqwest::Method::GET, "/projects", None).await?),
        Cmd::Vms => {
            let v: Value = http
                .get(format!("{}/vms", cli.hostagent))
                .send()
                .await?
                .error_for_status()?
                .json()
                .await?;
            print(v);
        }
    }
    Ok(())
}

async fn call(
    cli: &Cli,
    http: &reqwest::Client,
    method: reqwest::Method,
    path: &str,
    body: Option<Value>,
) -> Result<Value> {
    let mut req = http.request(method, format!("{}{path}", cli.api));
    if let Some(token) = &cli.token {
        req = req.bearer_auth(token);
    }
    if let Some(body) = body {
        req = req.json(&body);
    }
    let resp = req
        .send()
        .await
        .with_context(|| format!("is the control plane running at {}?", cli.api))?;
    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        bail!("{status}: {text}");
    }
    Ok(serde_json::from_str(&text).unwrap_or(Value::Null))
}

fn print(v: Value) {
    if !v.is_null() {
        println!("{}", serde_json::to_string_pretty(&v).unwrap_or_default());
    }
}
