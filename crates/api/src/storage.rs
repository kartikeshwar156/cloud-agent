//! Object storage (Phase 2, round 3): a private bucket per project, for the files its users
//! upload. All buckets of a host are in one shared storage VM (see [`services::storage`]).
//!
//! - The VM is started for the first bucket and removed after the last one ([`retire_if_unused`]).
//!   Its volume stays as long as a bucket is kept on it.
//! - A project's bucket is its service row of kind `object_storage`, mode `bucket`. Its key is
//!   in [`crate::secrets`]; Garage itself is the record of the buckets and their size limits.
//! - Files outlive the app and (unless asked) the project: [`remove`] deletes them only with
//!   `delete_data`.
//!
//! `AppState::storage_lock` is held while the VM is created, repaired or removed, so that
//! reconcile never starts a VM again that is being removed.

use anyhow::{Context, Result};
use proto::{
    error_code, CreateVmRequest, ServiceKind, ServiceStatus, StorageInfo, VmInfo, VmLink, VolumeMount, VolumeRequest,
    WorkloadKind,
};
use scheduler::Host;
use services::random_hex;
use services::storage::{self as spec, GARAGE, VM_ID};
use services::vm::DATA_MOUNT;
use tokio::sync::MutexGuard;

use crate::db::{self, ServiceRow};
use crate::dbvm::{secret_scope, Provisioned};
use crate::error::Coded;
use crate::garage::{self, Garage, Key};
use crate::{dbvm, deploy, hostagent, secrets, AppState};

/// `service_instances.mode` of a bucket.
pub const MODE: &str = "bucket";
const KIND: ServiceKind = ServiceKind::ObjectStorage;
const MIB: u64 = 1024 * 1024;

fn scope(project: &str) -> String {
    secret_scope(project, KIND)
}

/// The admin token of a host's storage VM.
fn node_scope(host: &str) -> String {
    format!("storage:{host}")
}

/// Creates the project's bucket and key, or finds them again, and returns what its app gets.
/// `limit_mib` changes the size limit; None keeps it.
pub async fn provision(
    st: &AppState,
    project: &str,
    host: &Host,
    limit_mib: Option<u32>,
    deployment: Option<&str>,
) -> Result<Provisioned> {
    let row = db::get_service(&st.db, project, KIND).await?;
    let known_limit = row.as_ref().and_then(|r| r.size_mib).map(|s| s as u32);
    let vm = {
        let lock = st.storage_lock.lock().await;
        let vm = ensure_node(st, host, &lock).await?;
        // Recorded before the lock is released: from now on the VM is in use.
        let detail = format!("creating the bucket in storage VM {VM_ID}");
        record(st, project, host, &vm, limit_mib.or(known_limit), &[], false, &detail).await?;
        vm
    };
    if let Some(d) = deployment {
        db::event(&st.db, d, format!("storage: waiting for storage VM {VM_ID} at {}", vm.guest_ip)).await;
    }
    let made = async {
        let garage = open(st, host, &vm).await?;
        make_bucket(st, &garage, project, limit_mib).await
    };
    let (key, limit) = match made.await {
        Ok(made) => made,
        Err(e) => {
            let _ = db::set_service_status(&st.db, project, KIND, false, &format!("{e:#}")).await;
            return Err(match Coded::find(&e) {
                Some(_) => e,
                None => Coded::err(error_code::SERVICE_FAILED, format!("object storage of {project}: {e:#}")),
            });
        }
    };

    let endpoint = endpoint(st, &vm.guest_ip);
    let env = spec::app_env(project, &endpoint, &public_endpoint(st, &vm.guest_ip), &key.id, &key.secret);
    let names: Vec<String> = env.keys().cloned().collect();
    let bucket = spec::bucket_name(project);
    let detail = format!("bucket {bucket} at {endpoint} (at most {limit} MB); injected {}", names.join(", "));
    record(st, project, host, &vm, Some(limit), &names, true, &detail).await?;
    if let Some(d) = deployment {
        db::event(&st.db, d, format!("storage: bucket {bucket} is ready")).await;
    }
    Ok(Provisioned {
        status: ServiceStatus { kind: KIND, ready: true, detail },
        env,
        link: Some(VmLink { vm: vm.id, port: st.cfg.storage.s3_port }),
    })
}

/// The bucket, its limit and the project's key, whatever of it exists already. Returns the key
/// and the limit in MiB.
async fn make_bucket(st: &AppState, garage: &Garage, project: &str, limit_mib: Option<u32>) -> Result<(Key, u32)> {
    let name = spec::bucket_name(project);
    let mut key = project_key(st, project).await?;
    if let Err(e) = garage.ensure_key(&key, &name).await {
        if !garage::is(&e, "KeyAlreadyExists") {
            return Err(e);
        }
        // A removal that was cut off deleted the key; it can't come back under the same id.
        secrets::delete_scope(&st.db, &scope(project)).await?;
        key = project_key(st, project).await?;
        garage.ensure_key(&key, &name).await?;
    }
    let bucket = match garage.bucket(&name).await? {
        Some(b) => b,
        None => garage.create_bucket(&name).await?,
    };
    let limit = match (limit_mib, bucket.limit_bytes) {
        (Some(mib), _) => mib,
        (None, Some(bytes)) => (bytes / MIB) as u32,
        (None, None) => st.cfg.storage.limit_mib,
    };
    garage.configure_bucket(&bucket.id, u64::from(limit) * MIB).await?;
    garage.set_access(&bucket.id, &key.id, true).await?;
    // Only this project's current key may open it.
    for other in bucket.keys.iter().filter(|k| **k != key.id) {
        garage.delete_key(other).await?;
    }
    Ok((key, limit))
}

/// The project's key: made once, then always the same.
async fn project_key(st: &AppState, project: &str) -> Result<Key> {
    let new = Key::generate()?;
    let (db, sk, scope) = (&st.db, &st.cfg.secret_key, scope(project));
    Ok(Key {
        id: secrets::get_or_create(db, sk, &scope, "access_key_id", || Ok(new.id)).await?,
        secret: secrets::get_or_create(db, sk, &scope, "secret_access_key", || Ok(new.secret)).await?,
    })
}

fn endpoint(st: &AppState, ip: &str) -> String {
    format!("http://{ip}:{}", st.cfg.storage.s3_port)
}

/// Where browsers reach the storage. Without an edge proxy (Phase 3) that is the VM itself,
/// which works from this machine only.
fn public_endpoint(st: &AppState, ip: &str) -> String {
    st.cfg.storage.public_url.clone().unwrap_or_else(|| endpoint(st, ip))
}

async fn client(st: &AppState, host: &str, ip: &str) -> Result<Garage> {
    Ok(Garage {
        http: st.http.clone(),
        admin_url: format!("http://{ip}:{}", st.cfg.storage.admin_port),
        s3_url: endpoint(st, ip),
        token: admin_token(st, host).await?,
    })
}

async fn admin_token(st: &AppState, host: &str) -> Result<String> {
    secrets::get_or_create(&st.db, &st.cfg.secret_key, &node_scope(host), "admin_token", || random_hex(32)).await
}

/// A client for the storage VM once it is ready.
async fn open(st: &AppState, host: &Host, vm: &VmInfo) -> Result<Garage> {
    dbvm::wait_vm_ready(st, host, vm, "storage VM", GARAGE.image, "its console")
        .await
        .map_err(|msg| Coded::err(error_code::SERVICE_FAILED, msg))?;
    client(st, &host.name, &vm.guest_ip).await
}

/// The storage VM of `host`, created if needed on its volume and its old IP, and its volume grown
/// if the configured size is larger now. Does not wait for it to be ready.
async fn ensure_node(st: &AppState, host: &Host, _lock: &MutexGuard<'_, ()>) -> Result<VmInfo> {
    let agent = host.agent_url.as_str();
    let want = st.cfg.storage.volume_mib;
    let failed = |what: &str, e: anyhow::Error| Coded::err(error_code::SERVICE_FAILED, format!("{what} {VM_ID}: {e:#}"));

    let volume = VolumeRequest { id: VM_ID.into(), size_mib: want };
    let mut size_mib =
        hostagent::create_volume(&st.http, agent, &volume).await.map_err(|e| failed("creating volume", e))?.size_mib;
    if size_mib < want {
        size_mib = hostagent::resize_volume(&st.http, agent, VM_ID, want)
            .await
            .map_err(|e| failed("growing volume", e))?
            .size_mib;
        tracing::info!(host = %host.name, size_mib, "storage volume grown");
    }
    let vm = match hostagent::get_vm(&st.http, agent, VM_ID).await? {
        Some(vm) => vm,
        None => {
            let old = db::get_storage_node(&st.db, &host.name).await?;
            let req = CreateVmRequest {
                id: VM_ID.into(),
                kind: WorkloadKind::Service,
                vcpus: GARAGE.vcpus,
                mem_mib: GARAGE.mem_mib,
                image: Some(GARAGE.image.into()),
                artifact: None,
                app_dir: None,
                start_command: Some(GARAGE.start_command.into()),
                port: Some(GARAGE.port),
                env: spec::vm_env(&admin_token(st, &host.name).await?),
                durable: true,
                volumes: vec![VolumeMount { volume: VM_ID.into(), mount: DATA_MOUNT.into() }],
                links: vec![],
                index: old.and_then(|n| u8::try_from(n.net_index).ok()),
            };
            let vm = hostagent::create_vm(&st.http, agent, &req).await.map_err(|e| match Coded::find(&e) {
                Some(_) => e, // image_missing: says which image to build
                None => failed("starting storage VM", e),
            })?;
            tracing::info!(host = %host.name, ip = %vm.guest_ip, "storage VM created");
            vm
        }
    };
    db::record_storage_node(&st.db, &host.name, &vm, size_mib).await?;
    Ok(vm)
}

/// Reconcile: a storage VM the host agent no longer has is created again, unless the kill switch
/// stopped it; one that no project uses any more (a removal was cut off) is removed. Returns
/// whether it created one.
pub async fn repair(st: &AppState, host: &Host) -> Result<bool> {
    let lock = st.storage_lock.lock().await;
    let Some(node) = db::get_storage_node(&st.db, &host.name).await? else {
        return Ok(false); // removed since the caller looked
    };
    if db::bucket_count(&st.db, &host.name).await? == 0 {
        retire_if_unused(st, host, &lock).await?;
        return Ok(false);
    }
    if node.stopped || hostagent::get_vm(&st.http, &host.agent_url, VM_ID).await?.is_some() {
        return Ok(false);
    }
    ensure_node(st, host, &lock).await?;
    tracing::warn!(host = %host.name, "storage VM was missing; created it again on its volume");
    Ok(true)
}

/// Removes the storage VM if no project has a bucket in use on `host`, to free its memory. The
/// volume stays while it holds a bucket that was kept.
async fn retire_if_unused(st: &AppState, host: &Host, _lock: &MutexGuard<'_, ()>) -> Result<()> {
    if db::bucket_count(&st.db, &host.name).await? > 0 {
        return Ok(());
    }
    let agent = host.agent_url.as_str();
    let empty = match hostagent::get_vm(&st.http, agent, VM_ID).await? {
        Some(vm) => match client(st, &host.name, &vm.guest_ip).await?.is_empty().await {
            Ok(empty) => empty,
            Err(e) => {
                tracing::warn!(error = %format!("{e:#}"), "could not ask the storage VM for its buckets; keeping its volume");
                false
            }
        },
        None => false,
    };
    hostagent::delete_vm(&st.http, agent, VM_ID).await?;
    if empty {
        hostagent::delete_volume(&st.http, agent, VM_ID).await?;
        secrets::delete_scope(&st.db, &node_scope(&host.name)).await?;
    }
    db::delete_storage_node(&st.db, &host.name).await?;
    tracing::info!(host = %host.name, volume_deleted = empty, "storage VM removed; no project uses it");
    Ok(())
}

/// The storage VM as the API shows it.
pub async fn vm_state(st: &AppState, host: Option<&str>) -> String {
    let agent = deploy::agent_url_for(st, host).await;
    match hostagent::get_vm(&st.http, &agent, VM_ID).await {
        Ok(Some(vm)) => vm.state,
        Ok(None) if stopped(st, host.unwrap_or_default()).await.unwrap_or(false) => "stopped".into(),
        Ok(None) => "missing".into(),
        Err(_) => "unknown (host agent unreachable)".into(),
    }
}

/// Did the kill switch stop the storage VM of `host`?
async fn stopped(st: &AppState, host: &str) -> Result<bool> {
    Ok(db::get_storage_node(&st.db, host).await?.is_some_and(|n| n.stopped))
}

/// The storage VM was started only to delete files: stops it again if the kill switch had
/// stopped it and no deployed app needs it. The other projects' files stay on its volume.
async fn stop_again(st: &AppState, host: &Host, _lock: &MutexGuard<'_, ()>) -> Result<()> {
    if db::get_storage_node(&st.db, &host.name).await?.is_none() || db::bucket_in_use(&st.db, &host.name).await? {
        return Ok(());
    }
    db::set_storage_stopped(&st.db, &host.name).await?;
    hostagent::delete_vm(&st.http, &host.agent_url, VM_ID).await
}

async fn host_named(st: &AppState, name: Option<&str>) -> Result<Host> {
    let scheduler = st.scheduler.lock().await;
    name.and_then(|n| scheduler.get(n)).cloned().with_context(|| format!("host {name:?} of the bucket is not known"))
}

/// Takes the bucket away from the project. The app loses access at once. With `delete_data` its
/// files and key are deleted; else a later [`provision`] finds them again.
pub async fn remove(st: &AppState, row: &ServiceRow, delete_data: bool) -> Result<()> {
    db::mark_service_removing(&st.db, &row.project, &row.kind).await?;
    let host = host_named(st, row.host.as_deref()).await?;
    let was_stopped = stopped(st, &host.name).await?;
    let vm = hostagent::get_vm(&st.http, &host.agent_url, VM_ID).await?;
    if delete_data {
        let vm = match vm {
            Some(vm) => vm,
            None => ensure_node(st, &host, &st.storage_lock.lock().await).await?,
        };
        delete_files(st, &open(st, &host, &vm).await?, &row.project).await?;
    } else if let Some(vm) = vm {
        // If the storage VM is down, the app has no access now either.
        if let Err(e) = lock_out(st, &host, &vm, &row.project).await {
            tracing::warn!(project = %row.project, error = %format!("{e:#}"), "could not take the app's access to its bucket away");
        }
    }
    db::delete_service(&st.db, &row.project, KIND).await?;
    tracing::info!(project = %row.project, delete_data, "bucket removed");
    let lock = st.storage_lock.lock().await;
    if let Err(e) = retire_if_unused(st, &host, &lock).await {
        // The bucket is gone, which is what was asked for; reconcile tries again.
        tracing::warn!(error = %format!("{e:#}"), "could not remove the unused storage VM");
    }
    if was_stopped {
        stop_again(st, &host, &lock).await?;
    }
    Ok(())
}

async fn lock_out(st: &AppState, host: &Host, vm: &VmInfo, project: &str) -> Result<()> {
    let garage = client(st, &host.name, &vm.guest_ip).await?;
    if let Some(bucket) = garage.bucket(&spec::bucket_name(project)).await? {
        for key in &bucket.keys {
            garage.set_access(&bucket.id, key, false).await?;
        }
    }
    Ok(())
}

/// Deletes the bucket, every file in it and the project's key. False: there was no bucket.
async fn delete_files(st: &AppState, garage: &Garage, project: &str) -> Result<bool> {
    let found = garage.delete_bucket(&spec::bucket_name(project)).await.context("deleting the project's files")?;
    if let Some(id) = secrets::get(&st.db, &st.cfg.secret_key, &scope(project), "access_key_id").await? {
        garage.delete_key(&id).await?;
    }
    secrets::delete_scope(&st.db, &scope(project)).await?;
    Ok(found)
}

/// Deletes the files a project left behind when its storage was removed with the files kept.
/// Starts the storage VM for it if needed. False: there was nothing to delete.
pub async fn delete_kept_data(st: &AppState, project: &str) -> Result<bool> {
    // The key is kept exactly as long as the files are.
    if secrets::get(&st.db, &st.cfg.secret_key, &scope(project), "access_key_id").await?.is_none() {
        return Ok(false);
    }
    let lock = st.storage_lock.lock().await;
    let hosts = st.scheduler.lock().await.hosts().to_vec();
    let mut found = false;
    for host in hosts {
        if hostagent::get_volume(&st.http, &host.agent_url, VM_ID).await?.is_none() {
            continue;
        }
        let was_stopped = stopped(st, &host.name).await?;
        let vm = ensure_node(st, &host, &lock).await?;
        found |= delete_files(st, &open(st, &host, &vm).await?, project).await?;
        retire_if_unused(st, &host, &lock).await?;
        if was_stopped {
            stop_again(st, &host, &lock).await?;
        }
    }
    secrets::delete_scope(&st.db, &scope(project)).await?;
    Ok(found)
}

/// The project's bucket as the API shows it. Never the secret key.
pub async fn info(st: &AppState, row: &ServiceRow) -> Result<StorageInfo> {
    let ip = row.ip.clone().unwrap_or_default();
    let host = row.host.clone().unwrap_or_default();
    let name = spec::bucket_name(&row.project);
    let usage = match client(st, &host, &ip).await?.bucket(&name).await {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(project = %row.project, error = %format!("{e:#}"), "could not read the bucket's size");
            None
        }
    };
    let state = vm_state(st, row.host.as_deref()).await;
    Ok(StorageInfo {
        bucket: name,
        ready: row.status == "ready" && state != "stopped",
        detail: row.detail.clone(),
        requested: row.requested,
        endpoint: endpoint(st, &ip),
        public_endpoint: public_endpoint(st, &ip),
        region: spec::REGION.into(),
        limit_mib: row.size_mib.map_or(st.cfg.storage.limit_mib, |s| s as u32),
        used_bytes: usage.as_ref().map(|b| b.bytes),
        files: usage.as_ref().map(|b| b.objects),
        env: row.env_names.0.clone(),
        vm: VM_ID.into(),
        state,
        host,
    })
}

#[allow(clippy::too_many_arguments)]
async fn record(
    st: &AppState,
    project: &str,
    host: &Host,
    vm: &VmInfo,
    limit_mib: Option<u32>,
    env_names: &[String],
    ready: bool,
    detail: &str,
) -> Result<()> {
    let bucket = db::BucketService {
        host: &host.name,
        ip: &vm.guest_ip,
        port: st.cfg.storage.s3_port,
        limit_mib,
        image: GARAGE.image,
        env_names,
        secret_ref: &scope(project),
        ready,
        detail,
    };
    db::record_bucket_service(&st.db, project, &bucket).await
}
