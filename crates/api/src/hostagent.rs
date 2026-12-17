//! Client for a host agent's HTTP API (`crates/hostagent`).

use anyhow::{Context, Result};
use proto::{error_code, BuildRequest, BuildResult, CreateVmRequest, LogsResponse, ReadyResponse, VmInfo};
use reqwest::{Response, StatusCode};
use serde::de::DeserializeOwned;

use crate::error::Coded;

pub async fn create_vm(http: &reqwest::Client, agent_url: &str, req: &CreateVmRequest) -> Result<VmInfo> {
    let resp = http
        .post(format!("{agent_url}/vms"))
        .json(req)
        .send()
        .await
        .with_context(|| format!("calling the host agent at {agent_url}"))?;
    json(resp).await
}

/// Runs a build VM on the host and waits for it. `ok: false` is a failed build command;
/// `Err` means the build could not be run.
pub async fn build(http: &reqwest::Client, agent_url: &str, req: &BuildRequest) -> Result<BuildResult> {
    let resp = http
        .post(format!("{agent_url}/builds"))
        .json(req)
        .send()
        .await
        .with_context(|| format!("calling the host agent at {agent_url}"))?;
    json(resp).await
}

/// Deletes a build artifact that will not be booted. Succeeds if it is gone afterwards.
pub async fn delete_build(http: &reqwest::Client, agent_url: &str, id: &str) -> Result<()> {
    let resp = http
        .delete(format!("{agent_url}/builds/{id}"))
        .send()
        .await
        .with_context(|| format!("calling the host agent at {agent_url}"))?;
    if resp.status().is_success() || resp.status() == StatusCode::NOT_FOUND {
        return Ok(());
    }
    Err(agent_error(resp).await)
}

pub async fn ready(http: &reqwest::Client, agent_url: &str, id: &str) -> Result<ReadyResponse> {
    let resp = http
        .get(format!("{agent_url}/vms/{id}/ready"))
        .send()
        .await
        .with_context(|| format!("calling the host agent at {agent_url}"))?;
    json(resp).await
}

/// Succeeds if the VM is gone afterwards, including when it never existed.
pub async fn delete_vm(http: &reqwest::Client, agent_url: &str, id: &str) -> Result<()> {
    let resp = http
        .delete(format!("{agent_url}/vms/{id}"))
        .send()
        .await
        .with_context(|| format!("calling the host agent at {agent_url}"))?;
    if !resp.status().is_success() && resp.status() != StatusCode::NOT_FOUND {
        return Err(agent_error(resp).await.context(format!("stopping VM {id}")));
    }
    Ok(())
}

pub async fn list_vms(http: &reqwest::Client, agent_url: &str) -> Result<Vec<VmInfo>> {
    let resp = http
        .get(format!("{agent_url}/vms"))
        .send()
        .await
        .with_context(|| format!("calling the host agent at {agent_url}"))?;
    json(resp).await
}

pub async fn logs(http: &reqwest::Client, agent_url: &str, id: &str) -> Result<LogsResponse> {
    let resp = http
        .get(format!("{agent_url}/vms/{id}/logs"))
        .send()
        .await
        .with_context(|| format!("calling the host agent at {agent_url}"))?;
    json(resp).await
}

async fn json<T: DeserializeOwned>(resp: Response) -> Result<T> {
    if !resp.status().is_success() {
        return Err(agent_error(resp).await);
    }
    Ok(resp.json().await?)
}

/// `host agent returned 500: <its error>`; a missing runtime image keeps its code, because
/// it needs an operator, not a code change.
async fn agent_error(resp: Response) -> anyhow::Error {
    let status = resp.status();
    let text = resp.text().await.unwrap_or_default();
    let body: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let message = body["error"].as_str().map(str::to_owned).unwrap_or(text);
    let full = format!("host agent returned {status}: {message}");
    match body["code"].as_str() {
        Some("image_missing") => Coded::err(error_code::IMAGE_MISSING, full),
        _ => anyhow::anyhow!(full),
    }
}
