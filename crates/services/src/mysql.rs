//! MySQL / MariaDB for apps that need it.
//!
//! Plan:
//! - shared MariaDB: CREATE DATABASE app_x; CREATE USER 'app_x'@'172.16.%' IDENTIFIED BY ...; GRANT ALL ON app_x.*
//! - inject DATABASE_URL=mysql://app_x:pass@__HOST_GATEWAY__:3306/app_x (crate: mysql_async)

use std::collections::BTreeMap;

use anyhow::{bail, Result};

use crate::ServicesConfig;

pub async fn provision(_project: &str, _cfg: &ServicesConfig) -> Result<BTreeMap<String, String>> {
    bail!("mysql provisioning is not implemented yet (crates/services/src/mysql.rs)")
}
