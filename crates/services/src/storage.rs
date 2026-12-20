//! S3-compatible object storage (blob storage) for files the app's users upload.
//!
//! ```text
//!  app VM "shop" ──3900 (S3)──► ca-storage VM (one per host, Garage 2, one volume)
//!  app VM "blog" ──3900 (S3)──►   bucket app-shop-files, bucket app-blog-files, ...
//!  control plane ──3903 (admin)─►   makes the buckets and keys; app VMs can't reach this port
//! ```
//!
//! Unlike a database, the VM is shared: an empty bucket costs nothing, a VM costs memory. Each
//! project gets its own bucket and a key that opens only that bucket.
//!
//! Garage's licence (AGPL) allows offering it as a service. We run the official binary
//! unmodified; changes to it would have to be published.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use proto::ServiceKind;

use crate::vm::Engine;
use crate::ServicesConfig;

/// The storage VM of a host. Not in [`crate::vm::ENGINES`]: those are one per project.
pub const GARAGE: Engine = Engine {
    kind: ServiceKind::ObjectStorage,
    name: "storage",
    image: "garage2",
    port: 3900,
    start_command: "/usr/local/bin/ca-garage",
    vcpus: 1,
    mem_mib: 512,
    volume_mib: 20 * 1024, // sparse: it only uses the space that is filled
};

/// Port of Garage's admin API, for the control plane only.
pub const ADMIN_PORT: u16 = 3903;

/// Id of the storage VM and its volume, the same on every host.
pub const VM_ID: &str = "ca-storage";

/// S3 wants some region in every signature. This one is the default of most S3 libraries.
pub const REGION: &str = "us-east-1";

/// `shop` -> `app-shop-files`. The affixes keep it a valid bucket name for every project name
/// (no leading or trailing `-`, at least 3 characters).
pub fn bucket_name(project: &str) -> String {
    format!("app-{project}-files")
}

/// Env of the storage VM: what its start script needs.
pub fn vm_env(admin_token: &str) -> BTreeMap<String, String> {
    [("CA_STORAGE_ADMIN_TOKEN", admin_token), ("CA_S3_REGION", REGION)]
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .into()
}

/// Env of the project's app VMs. `endpoint` is what the app connects to; `public_endpoint` is
/// the same storage as browsers reach it: upload and download links must be made with that one,
/// because the address is part of their signature.
pub fn app_env(
    project: &str,
    endpoint: &str,
    public_endpoint: &str,
    key_id: &str,
    secret: &str,
) -> BTreeMap<String, String> {
    let bucket = bucket_name(project);
    [
        ("S3_ENDPOINT", endpoint),
        ("S3_PUBLIC_ENDPOINT", public_endpoint),
        ("S3_REGION", REGION),
        ("S3_BUCKET", &bucket),
        ("S3_ACCESS_KEY_ID", key_id),
        ("S3_SECRET_ACCESS_KEY", secret),
        // The AWS SDKs read these by themselves. The endpoint one is only for S3, so an app
        // that also uses another AWS service still finds that at AWS.
        ("AWS_ENDPOINT_URL_S3", endpoint),
        ("AWS_REGION", REGION),
        ("AWS_DEFAULT_REGION", REGION),
        ("AWS_ACCESS_KEY_ID", key_id),
        ("AWS_SECRET_ACCESS_KEY", secret),
    ]
    .map(|(k, v)| (k.to_string(), v.to_string()))
    .into()
}

/// Shared mode (`CA_SERVICES_MODE=shared`) has no VMs of its own, so no storage either.
pub async fn provision(_project: &str, _cfg: &ServicesConfig) -> Result<BTreeMap<String, String>> {
    bail!("object storage needs CA_SERVICES_MODE=vm (the default)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_project_name_gives_a_valid_bucket_name() {
        for project in ["a", "-", "-a-", "xn--a", "a-project-name-of-32-characters-"] {
            let b = bucket_name(project);
            assert!((3..=63).contains(&b.len()) && b.starts_with('a') && b.ends_with('s'), "{b}");
        }
    }

    #[test]
    fn apps_get_the_names_s3_libraries_read() {
        let env = app_env("shop", "http://172.16.3.2:3900", "https://files.example.com", "GK1", "s3cret");
        assert_eq!(env["S3_BUCKET"], "app-shop-files");
        assert_eq!(env["AWS_ENDPOINT_URL_S3"], env["S3_ENDPOINT"]);
        assert_eq!(env["S3_PUBLIC_ENDPOINT"], "https://files.example.com");
        assert_eq!(env["AWS_SECRET_ACCESS_KEY"], "s3cret");
        assert_eq!(GARAGE.vm_id("ca"), VM_ID);
    }
}
