//! S3-compatible object storage.
//!
//! Plan:
//! - start by reselling Cloudflare R2 or Backblaze B2: one bucket + scoped key per project
//! - later self-host Garage or SeaweedFS
//! - inject S3_ENDPOINT, S3_BUCKET, S3_ACCESS_KEY_ID, S3_SECRET_ACCESS_KEY, S3_REGION

use std::collections::BTreeMap;

use anyhow::{bail, Result};

use crate::ServicesConfig;

pub async fn provision(_project: &str, _cfg: &ServicesConfig) -> Result<BTreeMap<String, String>> {
    bail!("storage provisioning is not implemented yet (crates/services/src/storage.rs)")
}
