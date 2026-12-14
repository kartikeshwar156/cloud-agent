//! MongoDB-compatible database. MongoDB is SSPL, so you can't sell it as a service; use FerretDB.
//!
//! Plan:
//! - run FerretDB on top of the shared Postgres (FerretDB speaks the MongoDB wire protocol)
//! - create a Postgres role + database per project, then a FerretDB user for it
//! - inject MONGODB_URI=mongodb://user:pass@__HOST_GATEWAY__:27017/app_x

use std::collections::BTreeMap;

use anyhow::{bail, Result};

use crate::ServicesConfig;

pub async fn provision(_project: &str, _cfg: &ServicesConfig) -> Result<BTreeMap<String, String>> {
    bail!("mongo provisioning is not implemented yet (crates/services/src/mongo.rs)")
}
