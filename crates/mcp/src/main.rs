//! MCP server over stdio (newline-delimited JSON-RPC 2.0), for local agents such as
//! Claude Code, Cursor and Codex. It forwards tool calls to the control plane API.
//!
//! Register with Claude Code:
//!   claude mcp add cloud-agent -e CA_API_URL=http://127.0.0.1:8080 -- /path/to/target/debug/ca-mcp
//!
//! This hand-rolls the few MCP messages needed so it has no SDK version churn. Next steps:
//! - move to the official Rust SDK (`rmcp`)
//! - a remote (Streamable HTTP) transport with OAuth 2.1, for Claude.ai / ChatGPT connectors
//!
//! stdout carries protocol messages only; diagnostics go to stderr.

use anyhow::Result;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

const SERVER_NAME: &str = "cloud-agent";
const DEFAULT_PROTOCOL: &str = "2025-06-18";

struct Ctx {
    api: String,
    token: Option<String>,
    http: reqwest::Client,
}

#[tokio::main]
async fn main() -> Result<()> {
    let ctx = Ctx {
        api: std::env::var("CA_API_URL").unwrap_or_else(|_| "http://127.0.0.1:8080".into()),
        token: std::env::var("CA_API_TOKEN").ok().filter(|t| !t.is_empty()),
        http: reqwest::Client::new(),
    };
    eprintln!("{SERVER_NAME} MCP server ready (control plane: {})", ctx.api);

    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::stdout();

    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(e) => {
                write(&mut stdout, &rpc_error(Value::Null, -32700, &format!("parse error: {e}"))).await?;
                continue;
            }
        };
        // Notifications have no id and get no response.
        let Some(id) = msg.get("id").cloned() else {
            continue;
        };
        let method = msg["method"].as_str().unwrap_or_default();
        let params = &msg["params"];

        let response = match method {
            "initialize" => rpc_result(
                id,
                json!({
                    "protocolVersion": params["protocolVersion"].as_str().unwrap_or(DEFAULT_PROTOCOL),
                    "capabilities": { "tools": {} },
                    "serverInfo": { "name": SERVER_NAME, "version": env!("CARGO_PKG_VERSION") },
                    "instructions": "Deploy apps: call analyze_project, then create_project, then deploy. Dependencies are installed by a build step (build_command, detected from package.json / requirements.txt). A deploy is `running` only once the app answers on its port (workers: once the process stays up). On failure, read `error_code`: build_failed -> get_logs kind=build; health_check_failed -> get_logs kind=runtime; no_start_command -> pass start_command. Fix and redeploy; the previous deployment keeps serving until a new one is healthy."
                }),
            ),
            "ping" => rpc_result(id, json!({})),
            "tools/list" => rpc_result(id, json!({ "tools": tools() })),
            "tools/call" => {
                let name = params["name"].as_str().unwrap_or_default();
                let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
                let (text, is_error) = match call_tool(&ctx, name, &args).await {
                    Ok(text) => (text, false),
                    Err(e) => (format!("{e:#}"), true),
                };
                rpc_result(
                    id,
                    json!({ "content": [{ "type": "text", "text": text }], "isError": is_error }),
                )
            }
            other => rpc_error(id, -32601, &format!("method not found: {other}")),
        };
        write(&mut stdout, &response).await?;
    }
    Ok(())
}

fn tools() -> Value {
    let name_only = json!({
        "type": "object",
        "properties": { "name": { "type": "string", "description": "project name" } },
        "required": ["name"]
    });
    json!([
        {
            "name": "analyze_project",
            "description": "Scan a local project directory and report runtime, start command, port and the databases/services it needs. Does not deploy.",
            "inputSchema": {
                "type": "object",
                "properties": { "path": { "type": "string", "description": "absolute path to the project" } },
                "required": ["path"]
            }
        },
        {
            "name": "create_project",
            "description": "Register a project directory with the platform.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "lowercase letters, digits, '-' (max 32)" },
                    "path": { "type": "string", "description": "absolute path to the project" }
                },
                "required": ["name", "path"]
            }
        },
        {
            "name": "deploy",
            "description": "Provision the services the project needs, install its dependencies in a build VM, boot it in a fresh microVM and wait for its health check; then it replaces the previous deployment (which keeps serving if this one fails). Waits up to 10 minutes and returns the deployment: status `running`, or `failed` with `error` and `error_code` (build_failed, health_check_failed, boot_failed, image_missing, service_failed, no_start_command, ...).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "kind": { "type": "string", "enum": ["web", "worker"], "description": "web (default): listens on a port. worker: background process, no port" },
                    "start_command": { "type": "string", "description": "override the detected start command" },
                    "build_command": { "type": "string", "description": "override the detected build command, e.g. \"npm ci && npm run build\"; \"\" skips the build" },
                    "port": { "type": "integer", "description": "override the detected port (web only)" }
                },
                "required": ["name"]
            }
        },
        { "name": "get_status", "description": "Project manifest and current deployment.", "inputSchema": name_only.clone() },
        {
            "name": "get_logs",
            "description": "Logs of a deployment. kind=runtime (default): the VM console (boot + app output), live while the VM exists. kind=build: output of the build command (pip/npm errors). kind=deploy: what the pipeline did, step by step.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "kind": { "type": "string", "enum": ["runtime", "build", "deploy"] },
                    "deployment": { "type": "string", "description": "a deployment id (default: the newest that has this kind of log)" }
                },
                "required": ["name"]
            }
        },
        { "name": "stop", "description": "Stop the project's running deployment.", "inputSchema": name_only.clone() },
        {
            "name": "list_deployments",
            "description": "Deployment history of a project, newest first (status, error, VM, URLs). Pass `id` for one deployment.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "id": { "type": "string", "description": "a deployment id, e.g. from deploy" }
                },
                "required": ["name"]
            }
        },
        {
            "name": "list_services",
            "description": "The project's databases. Each runs in its own microVM with its own volume (data survives redeploys and restarts); only the project's app VMs can reach it. Shows VM, address, state, the env var names the app gets (DATABASE_URL, REDIS_URL, ...) and the connection URL with the password masked.",
            "inputSchema": name_only.clone()
        },
        {
            "name": "provision_service",
            "description": "Add a database to a project even if it was not detected: kind postgres (PostgreSQL 18 with pgvector) or redis (Valkey, Redis-compatible). Waits until it is ready; deploy again so the app gets its env vars.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "kind": { "type": "string", "enum": ["postgres", "redis", "valkey"] }
                },
                "required": ["name", "kind"]
            }
        },
        {
            "name": "get_service",
            "description": "One service of a project (see list_services).",
            "inputSchema": {
                "type": "object",
                "properties": { "name": { "type": "string" }, "kind": { "type": "string" } },
                "required": ["name", "kind"]
            }
        },
        {
            "name": "service_logs",
            "description": "Console of a database VM: its start script and the database's own log (use it when a deploy fails with service_failed).",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "kind": { "type": "string" },
                    "lines": { "type": "integer", "description": "most recent lines (default 200)" }
                },
                "required": ["name", "kind"]
            }
        },
        {
            "name": "list_projects",
            "description": "List all projects.",
            "inputSchema": { "type": "object", "properties": {} }
        }
    ])
}

async fn call_tool(ctx: &Ctx, name: &str, args: &Value) -> Result<String> {
    let arg = |k: &str| -> Result<String> {
        args[k]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| anyhow::anyhow!("missing string argument `{k}`"))
    };
    match name {
        "analyze_project" => {
            let manifest = analyzer::analyze(std::path::Path::new(&arg("path")?))?;
            Ok(serde_json::to_string_pretty(&manifest)?)
        }
        "create_project" => {
            let body = json!({ "name": arg("name")?, "path": arg("path")? });
            api(ctx, reqwest::Method::POST, "/projects", Some(body)).await
        }
        "deploy" => {
            let mut body = json!({});
            for key in ["kind", "start_command", "build_command"] {
                if let Some(v) = args[key].as_str() {
                    body[key] = json!(v);
                }
            }
            if let Some(port) = args["port"].as_u64() {
                body["port"] = json!(port);
            }
            let name = arg("name")?;
            let queued = api(ctx, reqwest::Method::POST, &format!("/projects/{name}/deploy"), Some(body)).await?;
            let id = serde_json::from_str::<Value>(&queued)?["id"].as_str().unwrap_or_default().to_string();
            let path = format!("/projects/{name}/deployments/{id}");
            for _ in 0..600 {
                let text = api(ctx, reqwest::Method::GET, &path, None).await?;
                let d: Value = serde_json::from_str(&text)?;
                let status = d["status"].as_str().unwrap_or_default();
                if proto::DeploymentStatus::parse(status).is_some_and(|s| s.in_progress()) {
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    continue;
                }
                if status == "running" {
                    return Ok(text);
                }
                // Failed: an error result, so the agent reacts to it.
                anyhow::bail!("deployment {id} {status}:\n{text}");
            }
            Ok(format!("deployment {id} is still in progress after 10 minutes; check it with list_deployments"))
        }
        "get_status" => api(ctx, reqwest::Method::GET, &format!("/projects/{}", arg("name")?), None).await,
        "get_logs" => {
            let mut path = format!("/projects/{}/logs?kind={}", arg("name")?, args["kind"].as_str().unwrap_or("runtime"));
            if let Some(d) = args["deployment"].as_str() {
                path.push_str(&format!("&deployment={d}"));
            }
            api(ctx, reqwest::Method::GET, &path, None).await
        }
        "stop" => {
            let path = format!("/projects/{}/deploy", arg("name")?);
            api(ctx, reqwest::Method::DELETE, &path, None).await?;
            Ok("stopped".into())
        }
        "list_services" => api(ctx, reqwest::Method::GET, &format!("/projects/{}/services", arg("name")?), None).await,
        "provision_service" => {
            let path = format!("/projects/{}/services", arg("name")?);
            api(ctx, reqwest::Method::POST, &path, Some(json!({ "kind": arg("kind")? }))).await
        }
        "get_service" => {
            let path = format!("/projects/{}/services/{}", arg("name")?, arg("kind")?);
            api(ctx, reqwest::Method::GET, &path, None).await
        }
        "service_logs" => {
            let mut path = format!("/projects/{}/services/{}/logs", arg("name")?, arg("kind")?);
            if let Some(n) = args["lines"].as_u64() {
                path.push_str(&format!("?lines={n}"));
            }
            api(ctx, reqwest::Method::GET, &path, None).await
        }
        "list_projects" => api(ctx, reqwest::Method::GET, "/projects", None).await,
        "list_deployments" => {
            let name = arg("name")?;
            let path = match args["id"].as_str() {
                Some(id) => format!("/projects/{name}/deployments/{id}"),
                None => format!("/projects/{name}/deployments"),
            };
            api(ctx, reqwest::Method::GET, &path, None).await
        }
        other => anyhow::bail!("unknown tool `{other}`"),
    }
}

async fn api(ctx: &Ctx, method: reqwest::Method, path: &str, body: Option<Value>) -> Result<String> {
    let mut req = ctx.http.request(method, format!("{}{path}", ctx.api));
    if let Some(token) = &ctx.token {
        req = req.bearer_auth(token);
    }
    if let Some(body) = body {
        req = req.json(&body);
    }
    let resp = req.send().await?;
    let status = resp.status();
    let text = resp.text().await?;
    if !status.is_success() {
        anyhow::bail!("control plane returned {status}: {text}");
    }
    // Pretty-print JSON so the agent can read it easily.
    Ok(serde_json::from_str::<Value>(&text)
        .and_then(|v| serde_json::to_string_pretty(&v))
        .unwrap_or(text))
}

fn rpc_result(id: Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn rpc_error(id: Value, code: i64, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

async fn write(out: &mut tokio::io::Stdout, msg: &Value) -> Result<()> {
    let mut line = serde_json::to_vec(msg)?;
    line.push(b'\n');
    out.write_all(&line).await?;
    out.flush().await?;
    Ok(())
}
