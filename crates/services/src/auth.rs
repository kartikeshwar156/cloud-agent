//! Auth-as-a-service for user apps (separate from platform login, see crates/api/src/auth.rs).
//!
//! Plan:
//! - run Zitadel or Ory (Kratos + Hydra); one organisation/OIDC client per project
//! - providers: Google, GitHub, email magic links (sent through the email service)
//! - inject AUTH_ISSUER_URL, AUTH_CLIENT_ID, AUTH_CLIENT_SECRET, AUTH_REDIRECT_URL

use std::collections::BTreeMap;

use anyhow::{bail, Result};

use crate::ServicesConfig;

pub async fn provision(_project: &str, _cfg: &ServicesConfig) -> Result<BTreeMap<String, String>> {
    bail!("auth provisioning is not implemented yet (crates/services/src/auth.rs)")
}
