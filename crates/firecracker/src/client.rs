use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use serde::Serialize;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

/// Minimal HTTP/1.1 client for the Firecracker API socket.
///
/// Firecracker's API is tiny (a few PUT/PATCH/GET calls with JSON bodies), so this avoids
/// pulling in a full HTTP stack: one connection per request, response read by Content-Length.
#[derive(Debug, Clone)]
pub struct Client {
    socket: PathBuf,
}

impl Client {
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        Self {
            socket: socket.into(),
        }
    }

    pub fn socket(&self) -> &Path {
        &self.socket
    }

    pub async fn put<T: Serialize>(&self, path: &str, body: &T) -> Result<()> {
        self.send("PUT", path, body).await
    }

    pub async fn patch<T: Serialize>(&self, path: &str, body: &T) -> Result<()> {
        self.send("PATCH", path, body).await
    }

    /// `GET /` returns instance info, e.g. `{"state": "Running", ...}`.
    pub async fn get(&self, path: &str) -> Result<serde_json::Value> {
        let (status, body) = self.request("GET", path, "").await?;
        if !(200..300).contains(&status) {
            bail!("firecracker GET {path} returned {status}: {body}");
        }
        serde_json::from_str(&body).with_context(|| format!("parsing response of GET {path}"))
    }

    async fn send<T: Serialize>(&self, method: &str, path: &str, body: &T) -> Result<()> {
        let json = serde_json::to_string(body)?;
        let (status, resp) = self.request(method, path, &json).await?;
        if !(200..300).contains(&status) {
            bail!("firecracker {method} {path} returned {status}: {resp}");
        }
        tracing::debug!(%method, %path, %status, "firecracker api call ok");
        Ok(())
    }

    async fn request(&self, method: &str, path: &str, body: &str) -> Result<(u16, String)> {
        let mut stream = UnixStream::connect(&self.socket)
            .await
            .with_context(|| format!("connecting to {}", self.socket.display()))?;

        let request = format!(
            "{method} {path} HTTP/1.1\r\n\
             Host: localhost\r\n\
             Accept: application/json\r\n\
             Content-Type: application/json\r\n\
             Content-Length: {}\r\n\
             \r\n\
             {body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).await?;

        let mut buf: Vec<u8> = Vec::with_capacity(1024);
        let mut chunk = [0u8; 4096];
        let header_end = loop {
            let n = stream.read(&mut chunk).await?;
            if n == 0 {
                bail!("firecracker closed the connection before sending a full response");
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };

        let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
        let status: u16 = head
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .context("malformed HTTP status line from firecracker")?;
        let content_length = head
            .lines()
            .find_map(|line| {
                let (key, value) = line.split_once(':')?;
                if key.trim().eq_ignore_ascii_case("content-length") {
                    value.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);

        while buf.len() < header_end + content_length {
            let n = stream.read(&mut chunk).await?;
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
        }
        let end = (header_end + content_length).min(buf.len());
        let body = String::from_utf8_lossy(&buf[header_end..end]).into_owned();
        Ok((status, body))
    }
}
