//! Transactional email for user apps.
//!
//! Plan:
//! - your own HTTP API (and SMTP relay) in front of Amazon SES or Postmark at first
//! - per-project sending domain; create SPF, DKIM and DMARC records automatically through your DNS
//! - per-project quotas, bounce/complaint tracking, auto-suspend on abuse
//! - inject EMAIL_API_URL, EMAIL_API_KEY, SMTP_HOST, SMTP_PORT, SMTP_USER, SMTP_PASS, EMAIL_FROM

use std::collections::BTreeMap;

use anyhow::{bail, Result};

use crate::ServicesConfig;

pub async fn provision(_project: &str, _cfg: &ServicesConfig) -> Result<BTreeMap<String, String>> {
    bail!("email provisioning is not implemented yet (crates/services/src/email.rs)")
}
