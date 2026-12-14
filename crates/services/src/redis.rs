//! Redis-compatible cache/queue. Use Valkey: Redis changed its license in 2024.
//!
//! Plan:
//! - run one shared Valkey with ACL users per project (`ACL SETUSER app_x on >pass ~app_x:* +@all`)
//! - inject REDIS_URL=redis://app_x:pass@__HOST_GATEWAY__:6379
//! - paid plans: a dedicated Valkey microVM with persistence

use std::collections::BTreeMap;

use anyhow::{bail, Result};

use crate::ServicesConfig;

pub async fn provision(_project: &str, _cfg: &ServicesConfig) -> Result<BTreeMap<String, String>> {
    bail!("redis provisioning is not implemented yet (crates/services/src/redis.rs)")
}
