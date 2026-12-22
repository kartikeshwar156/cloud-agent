//! Client for a host agent's HTTP API (`crates/hostagent`).

use anyhow::{Context, Result};
use proto::{
    error_code, BackupInfo, BuildRequest, BuildResult, CreateBackupRequest, CreateVmRequest, LogsResponse,
    ReadyResponse, ResizeVolumeRequest, RestoreResult, StopAllResult, VmInfo, VolumeInfo, VolumeRequest,
};
use reqwest::{Response, StatusCode};
use serde::de::DeserializeOwned;

use crate::error::{Coded, Refused};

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

/// None: the host agent has no such VM.
pub async fn get_vm(http: &reqwest::Client, agent_url: &str, id: &str) -> Result<Option<VmInfo>> {
    let resp = http
        .get(format!("{agent_url}/vms/{id}"))
        .send()
        .await
        .with_context(|| format!("calling the host agent at {agent_url}"))?;
    if resp.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    json(resp).await.map(Some)
}

/// Creates a volume, or returns the existing one.
pub async fn create_volume(http: &reqwest::Client, agent_url: &str, req: &VolumeRequest) -> Result<VolumeInfo> {
    let resp = http
        .post(format!("{agent_url}/volumes"))
        .json(req)
        .send()
        .await
        .with_context(|| format!("calling the host agent at {agent_url}"))?;
    json(resp).await
}

/// Deletes a volume and its data. Succeeds if it is gone afterwards; false: it did not exist.
pub async fn delete_volume(http: &reqwest::Client, agent_url: &str, id: &str) -> Result<bool> {
    let resp = http
        .delete(format!("{agent_url}/volumes/{id}"))
        .send()
        .await
        .with_context(|| format!("calling the host agent at {agent_url}"))?;
    if resp.status().is_success() {
        return Ok(true);
    }
    if resp.status() == StatusCode::NOT_FOUND {
        return Ok(false);
    }
    Err(agent_error(resp).await.context(format!("deleting volume {id}")))
}

/// None: there is no such volume.
pub async fn get_volume(http: &reqwest::Client, agent_url: &str, id: &str) -> Result<Option<VolumeInfo>> {
    let resp = send(http.get(format!("{agent_url}/volumes/{id}")), agent_url).await?;
    if resp.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    json(resp).await.map(Some)
}

pub async fn list_volumes(http: &reqwest::Client, agent_url: &str) -> Result<Vec<VolumeInfo>> {
    json(send(http.get(format!("{agent_url}/volumes")), agent_url).await?).await
}

/// Grows a volume; the VM that uses it is booted again.
pub async fn resize_volume(http: &reqwest::Client, agent_url: &str, id: &str, size_mib: u32) -> Result<VolumeInfo> {
    let req = http.post(format!("{agent_url}/volumes/{id}/resize")).json(&ResizeVolumeRequest { size_mib });
    json_or_refused(send(req, agent_url).await?).await
}

/// Newest first, of every volume on the host.
pub async fn list_backups(http: &reqwest::Client, agent_url: &str) -> Result<Vec<BackupInfo>> {
    json(send(http.get(format!("{agent_url}/backups")), agent_url).await?).await
}

pub async fn create_backup(http: &reqwest::Client, agent_url: &str, volume: &str, reason: &str) -> Result<BackupInfo> {
    let body = CreateBackupRequest { volume: volume.into(), reason: reason.into() };
    json_or_refused(send(http.post(format!("{agent_url}/backups")).json(&body), agent_url).await?).await
}

/// Replaces the volume's data with the backup's; the VM that uses it is booted again.
pub async fn restore_backup(http: &reqwest::Client, agent_url: &str, id: &str) -> Result<RestoreResult> {
    json_or_refused(send(http.post(format!("{agent_url}/backups/{id}/restore")), agent_url).await?).await
}

/// Succeeds if it is gone afterwards.
pub async fn delete_backup(http: &reqwest::Client, agent_url: &str, id: &str) -> Result<()> {
    let resp = send(http.delete(format!("{agent_url}/backups/{id}")), agent_url).await?;
    if resp.status().is_success() || resp.status() == StatusCode::NOT_FOUND {
        return Ok(());
    }
    Err(agent_error(resp).await)
}

/// Stops an app VM but keeps its disk and IP, so [`start_vm`] can bring it back.
pub async fn stop_vm(http: &reqwest::Client, agent_url: &str, id: &str) -> Result<VmInfo> {
    json(send(http.post(format!("{agent_url}/vms/{id}/stop")), agent_url).await?).await
}

pub async fn start_vm(http: &reqwest::Client, agent_url: &str, id: &str) -> Result<VmInfo> {
    json(send(http.post(format!("{agent_url}/vms/{id}/start")), agent_url).await?).await
}

async fn send(req: reqwest::RequestBuilder, agent_url: &str) -> Result<Response> {
    req.send().await.with_context(|| format!("calling the host agent at {agent_url}"))
}

async fn json_or_refused<T: DeserializeOwned>(resp: Response) -> Result<T> {
    let status = resp.status();
    if !matches!(status, StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND | StatusCode::CONFLICT) {
        return json(resp).await;
    }
    let text = resp.text().await.unwrap_or_default();
    let body: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    Err(Refused { status, message: body["error"].as_str().map(str::to_owned).unwrap_or(text) }.into())
}

/// The kill switch of one host. Takes as long as its databases need to shut down.
pub async fn stop_all(http: &reqwest::Client, agent_url: &str) -> Result<StopAllResult> {
    let resp = http
        .post(format!("{agent_url}/admin/stop-all"))
        .send()
        .await
        .with_context(|| format!("calling the host agent at {agent_url}"))?;
    json(resp).await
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
