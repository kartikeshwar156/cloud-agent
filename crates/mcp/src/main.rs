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
                    "instructions": "Deploy web apps: call analyze_project, then create_project, then deploy. Use get_logs to debug, then redeploy."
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
            "description": "Provision the services the project needs and boot it in a fresh microVM, replacing the previous deployment. Waits (up to 5 minutes) and returns the deployment with status `running` or `failed` (with `error`). On failure, call get_logs.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string" },
                    "start_command": { "type": "string", "description": "override the detected start command" },
                    "port": { "type": "integer", "description": "override the detected port" }
                },
                "required": ["name"]
            }
        },
        { "name": "get_status", "description": "Project manifest and current deployment.", "inputSchema": name_only.clone() },
        { "name": "get_logs", "description": "Last 200 lines of the VM console (boot + app output).", "inputSchema": name_only.clone() },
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
            if let Some(cmd) = args["start_command"].as_str() {
                body["start_command"] = json!(cmd);
            }
            if let Some(port) = args["port"].as_u64() {
                body["port"] = json!(port);
            }
            let name = arg("name")?;
            let queued = api(ctx, reqwest::Method::POST, &format!("/projects/{name}/deploy"), Some(body)).await?;
            let id = serde_json::from_str::<Value>(&queued)?["id"].as_str().unwrap_or_default().to_string();
            let path = format!("/projects/{name}/deployments/{id}");
            for _ in 0..300 {
                let text = api(ctx, reqwest::Method::GET, &path, None).await?;
                let status = serde_json::from_str::<Value>(&text)?["status"].as_str().unwrap_or_default().to_string();
                if !matches!(status.as_str(), "queued" | "provisioning" | "booting") {
                    return Ok(text);
                }
                tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            }
            Ok(format!("deployment {id} is still in progress after 5 minutes; check it with list_deployments"))
        }
        "get_status" => api(ctx, reqwest::Method::GET, &format!("/projects/{}", arg("name")?), None).await,
        "get_logs" => api(ctx, reqwest::Method::GET, &format!("/projects/{}/logs", arg("name")?), None).await,
        "stop" => {
            let path = format!("/projects/{}/deploy", arg("name")?);
            api(ctx, reqwest::Method::DELETE, &path, None).await?;
            Ok("stopped".into())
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
