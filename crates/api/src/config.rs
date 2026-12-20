use std::time::Duration;

use anyhow::{bail, Context, Result};
use services::{ServicesConfig, ServicesMode};

use crate::secrets::SecretKey;

#[derive(Clone)]
pub struct Config {
    pub listen: String,
    pub hostagent_url: String,
    /// Control-plane state (projects, deployments, jobs). Env `CA_DATABASE_URL`.
    pub database_url: String,
    /// e.g. `apps.example.com` -> apps get `https://<name>.apps.example.com` (edge proxy TODO).
    pub apps_domain: Option<String>,
    /// Shared secret for the CLI / MCP server until real OAuth exists (see auth.rs).
    pub api_token: Option<String>,
    pub services: ServicesConfig,
    /// Background deploy workers. 0 disables them (tests drive jobs by hand).
    pub deploy_workers: usize,
    /// How often to compare the database with what the host agents really run.
    pub reconcile_interval: Duration,
    /// How long a new VM has to pass its health check. Env `CA_HEALTH_TIMEOUT_SECS` (90).
    pub health_timeout: Duration,
    /// A worker is healthy once `ca-app` has stayed up this long without a restart.
    /// Env `CA_WORKER_STABLE_SECS` (10).
    pub worker_stable: Duration,
    /// Longest a build may run. Env `CA_BUILD_TIMEOUT_SECS` (900).
    pub build_timeout: Duration,
    /// How long a database VM has to become ready (its first boot creates the database).
    /// Env `CA_SERVICE_TIMEOUT_SECS` (120).
    pub service_timeout: Duration,
    /// Back up every volume this often. Zero: only by hand. Env `CA_BACKUP_INTERVAL_SECS` (0).
    pub backup_interval: Duration,
    /// Backups older than this are deleted, but never a volume's newest one. 0: keep them all.
    /// Env `CA_BACKUP_KEEP_DAYS` (7).
    pub backup_keep_days: u64,
    pub storage: StorageConfig,
    /// The largest app VM a user may ask for. Env `CA_MAX_APP_MEM_MIB` (4096), `CA_MAX_APP_VCPUS` (4).
    pub max_app_mem_mib: u32,
    pub max_app_vcpus: u8,
    /// Encrypts stored secrets (database passwords). Env `CA_SECRET_KEY` (64 hex chars), else
    /// the file `CA_SECRET_KEY_FILE` (default `~/.config/cloud-agent/secret.key`, created once).
    pub secret_key: SecretKey,
}

/// The shared storage VM and the projects' buckets in it.
#[derive(Debug, Clone)]
pub struct StorageConfig {
    /// Size limit of a new bucket. Env `CA_STORAGE_LIMIT_MIB` (1024).
    pub limit_mib: u32,
    /// Size of the storage VM's volume, also the largest limit a bucket can get. Raising it
    /// grows the volume at the next deploy that uses it. Env `CA_STORAGE_VOLUME_MIB` (20480).
    pub volume_mib: u32,
    /// Where browsers reach the storage, e.g. `https://files.example.com`. Unset: the storage
    /// VM's own address, which works on this machine only. Env `CA_STORAGE_PUBLIC_URL`.
    pub public_url: Option<String>,
    /// Ports of the storage VM; only tests change them.
    pub s3_port: u16,
    pub admin_port: u16,
}

impl Default for StorageConfig {
    fn default() -> Self {
        use services::storage::{ADMIN_PORT, GARAGE};
        Self { limit_mib: 1024, volume_mib: GARAGE.volume_mib, public_url: None, s3_port: GARAGE.port, admin_port: ADMIN_PORT }
    }
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let num = |k: &str, default: u64| -> Result<u64> {
            var(k).map_or(Ok(default), |v| v.parse().with_context(|| format!("{k} must be a number")))
        };
        Ok(Self {
            listen: var("CA_API_LISTEN").unwrap_or_else(|| "127.0.0.1:8080".into()),
            hostagent_url: var("CA_HOSTAGENT_URL").unwrap_or_else(|| "http://127.0.0.1:7070".into()),
            database_url: var("CA_DATABASE_URL").context(
                "CA_DATABASE_URL is not set. The control plane keeps its state in Postgres, e.g. \
                 CA_DATABASE_URL=postgres://cloud_agent:PASSWORD@127.0.0.1:5432/cloud_agent",
            )?,
            apps_domain: var("CA_APPS_DOMAIN"),
            api_token: var("CA_API_TOKEN"),
            services: ServicesConfig {
                mode: match var("CA_SERVICES_MODE") {
                    None => ServicesMode::Vm,
                    Some(m) => match ServicesMode::parse(&m) {
                        Some(mode) => mode,
                        None => bail!("CA_SERVICES_MODE must be vm or shared, not {m:?}"),
                    },
                },
                postgres_admin_url: var("CA_POSTGRES_ADMIN_URL"),
                postgres_port: var("CA_POSTGRES_PORT")
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(5432),
            },
            deploy_workers: num("CA_DEPLOY_WORKERS", 4)? as usize,
            reconcile_interval: Duration::from_secs(num("CA_RECONCILE_SECS", 30)?.max(1)),
            health_timeout: Duration::from_secs(num("CA_HEALTH_TIMEOUT_SECS", 90)?.max(1)),
            worker_stable: Duration::from_secs(num("CA_WORKER_STABLE_SECS", 10)?),
            build_timeout: Duration::from_secs(num("CA_BUILD_TIMEOUT_SECS", 900)?.max(1)),
            service_timeout: Duration::from_secs(num("CA_SERVICE_TIMEOUT_SECS", 120)?.max(1)),
            backup_interval: Duration::from_secs(num("CA_BACKUP_INTERVAL_SECS", 0)?),
            backup_keep_days: num("CA_BACKUP_KEEP_DAYS", 7)?,
            storage: {
                let d = StorageConfig::default();
                let volume_mib = num("CA_STORAGE_VOLUME_MIB", d.volume_mib.into())?.clamp(1024, 1024 * 1024) as u32;
                StorageConfig {
                    limit_mib: num("CA_STORAGE_LIMIT_MIB", d.limit_mib.into())?.clamp(1, volume_mib.into()) as u32,
                    volume_mib,
                    public_url: var("CA_STORAGE_PUBLIC_URL").map(|u| u.trim_end_matches('/').to_string()),
                    ..d
                }
            },
            max_app_mem_mib: num("CA_MAX_APP_MEM_MIB", 4096)?.clamp(128, 1024 * 1024) as u32,
            // Firecracker allows at most 32.
            max_app_vcpus: num("CA_MAX_APP_VCPUS", 4)?.clamp(1, 32) as u8,
            secret_key: match var("CA_SECRET_KEY") {
                Some(hex) => SecretKey::from_hex(&hex).context("CA_SECRET_KEY")?,
                None => SecretKey::load_or_create(
                    &var("CA_SECRET_KEY_FILE").map(Into::into).unwrap_or_else(SecretKey::default_path),
                )?,
            },
        })
    }
}
