//! Client for a host agent's HTTP API (`crates/hostagent`).

use anyhow::{bail, Context, Result};
use proto::{CreateVmRequest, LogsResponse, VmInfo};
use reqwest::StatusCode;

pub async fn create_vm(http: &reqwest::Client, agent_url: &str, req: &CreateVmRequest) -> Result<VmInfo> {
    let resp = http
        .post(format!("{agent_url}/vms"))
        .json(req)
        .send()
        .await
        .with_context(|| format!("calling the host agent at {agent_url}"))?;
    if !resp.status().is_success() {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        bail!("host agent returned {status}: {body}");
    }
    Ok(resp.json().await?)
}

/// Succeeds if the VM is gone afterwards, including when it never existed.
pub async fn delete_vm(http: &reqwest::Client, agent_url: &str, id: &str) -> Result<()> {
    let resp = http
        .delete(format!("{agent_url}/vms/{id}"))
        .send()
        .await
        .with_context(|| format!("calling the host agent at {agent_url}"))?;
    if !resp.status().is_success() && resp.status() != StatusCode::NOT_FOUND {
        let status = resp.status();
        let body = resp.text().await.unwrap_or_default();
        bail!("stopping VM {id}: host agent returned {status}: {body}");
    }
    Ok(())
}

pub async fn list_vms(http: &reqwest::Client, agent_url: &str) -> Result<Vec<VmInfo>> {
    Ok(http
        .get(format!("{agent_url}/vms"))
        .send()
        .await
        .with_context(|| format!("calling the host agent at {agent_url}"))?
        .error_for_status()?
        .json()
        .await?)
}

pub async fn logs(http: &reqwest::Client, agent_url: &str, id: &str) -> Result<LogsResponse> {
    Ok(http
        .get(format!("{agent_url}/vms/{id}/logs"))
        .send()
        .await
        .with_context(|| format!("calling the host agent at {agent_url}"))?
        .error_for_status()?
        .json()
        .await?)
}
