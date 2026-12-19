//! Turns "a directory of code" into "an ext4 rootfs that boots and runs it". Requires root
//! (loop mounts).
//!
//! Two steps, both on a loop-mounted copy of an image:
//!
//! - [`prepare_build`] / [`finish_build`]: the build. The app is copied to `/app` of a copy of a
//!   runtime image (e.g. `python312.ext4`) together with a one-shot `ca-build.service`. The host
//!   agent boots it; the service runs the build command (e.g. `pip install -r requirements.txt`),
//!   writes the exit code and the output into the image, and reboots, which ends the VM.
//!   `finish_build` reads the result and removes the build-only files. The disk is then the
//!   build artifact: a runtime image with the app and its dependencies installed.
//! - [`bake`]: per VM. Writes networking, the app's env file, start script and systemd units
//!   (and copies the app, when there was no build), and mounts the VM's volumes.
//!
//! Next steps:
//! - build OCI images with Railpack/Nixpacks and convert them to ext4
//! - shared read-only base image + small per-VM overlay, instead of a full copy per VM

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::Stdio;

use anyhow::{bail, Context, Result};
use tokio::process::Command;

/// Not copied into the VM: rebuilt there (dependencies, build output) or useless (VCS, caches).
/// Matched at the top level of the project only.
pub const COPY_EXCLUDES: &[&str] = &[".git", "node_modules", ".venv", "venv", "__pycache__", ".next"];

/// Where the build records its result inside the image.
const BUILD_STATE_DIR: &str = "var/lib/ca-build";
const BUILD_SCRIPT: &str = "app/.cloud-agent-build.sh";
const BUILD_COMMAND_FILE: &str = "app/.cloud-agent-build-cmd.sh";
const BUILD_UNIT: &str = "ca-build.service";

pub struct BakeSpec<'a> {
    /// Copied to `out_rootfs` first. None: `out_rootfs` already exists (a build artifact moved
    /// there) and is changed in place.
    pub base_rootfs: Option<&'a Path>,
    pub out_rootfs: &'a Path,
    /// Copied to `/app`, replacing what is there. None: `/app` is kept (a build artifact has it).
    pub app_dir: Option<&'a Path>,
    /// Writes the env file, start script and `ca-app.service`.
    pub start_command: Option<&'a str>,
    pub env: &'a BTreeMap<String, String>,
    /// The VM's default gateway (the host side of its tap device).
    pub gateway: Ipv4Addr,
    pub nameserver: &'a str,
    /// Optional `ca-guest` binary to install and start inside the VM.
    pub guest_agent_bin: Option<&'a Path>,
    /// Volumes to mount at boot. `ca-app` starts only once they are mounted.
    pub mounts: &'a [Mount<'a>],
}

/// A volume mounted inside the VM, found by its filesystem UUID.
#[derive(Debug, Clone, Copy)]
pub struct Mount<'a> {
    pub uuid: &'a str,
    /// Absolute path inside the VM, e.g. `/var/lib/ca-data`.
    pub path: &'a str,
}

/// Marks the `/etc/fstab` lines this crate writes, so they are replaced on the next bake.
const FSTAB_MARK: &str = "# cloud-agent volume";

pub async fn bake(spec: &BakeSpec<'_>) -> Result<()> {
    if spec.app_dir.is_some() && spec.start_command.is_none() {
        bail!("an app directory was given without a start command");
    }
    if let Some(base) = spec.base_rootfs {
        copy_image(base, spec.out_rootfs).await?;
    }
    let m = Mounted::mount(spec.out_rootfs).await?;
    let result = write_contents(spec, &m.dir).await;
    m.unmount(result).await?;
    tracing::info!(rootfs = %spec.out_rootfs.display(), "rootfs baked");
    Ok(())
}

async fn write_contents(spec: &BakeSpec<'_>, mnt: &Path) -> Result<()> {
    let units = mnt.join("etc/systemd/system");
    let wants = units.join("multi-user.target.wants");
    tokio::fs::create_dir_all(&wants).await?;

    write_unit(&units, &wants, "ca-net.service", &net_unit(spec.gateway, spec.nameserver)).await?;

    let app = mnt.join("app");
    if let Some(app_dir) = spec.app_dir {
        let _ = tokio::fs::remove_dir_all(&app).await;
        tokio::fs::create_dir_all(&app).await?;
        copy_app(app_dir, &app).await?;
    }

    if let Some(cmd) = spec.start_command {
        tokio::fs::create_dir_all(&app).await?;
        tokio::fs::write(app.join(".cloud-agent.env"), env_file(spec.env)).await?;
        tokio::fs::write(
            app.join(".cloud-agent-start.sh"),
            format!("#!/bin/sh\nset -e\ncd /app\nexec {cmd}\n"),
        )
        .await?;
        write_unit(&units, &wants, "ca-app.service", APP_UNIT).await?;
    }

    write_mounts(mnt, spec.mounts).await?;

    if let Some(bin) = spec.guest_agent_bin {
        let dest = mnt.join("usr/local/bin/ca-guest");
        tokio::fs::create_dir_all(dest.parent().unwrap()).await?;
        tokio::fs::copy(bin, &dest)
            .await
            .with_context(|| format!("copying guest agent {}", bin.display()))?;
        run("chmod", &["755", &path_str(&dest)]).await?;
        write_unit(&units, &wants, "ca-guest.service", GUEST_UNIT).await?;
    }
    Ok(())
}

/// `/etc/fstab` lines for the volumes (without `nofail`: a database must not start on an
/// empty directory of the root disk if its volume is missing), the mount points, and a drop-in
/// that makes `ca-app` wait for them.
async fn write_mounts(mnt: &Path, mounts: &[Mount<'_>]) -> Result<()> {
    for m in mounts {
        let valid_path = m.path.starts_with('/') && m.path.len() > 1 && !m.path.contains(char::is_whitespace);
        let valid_uuid = !m.uuid.is_empty() && m.uuid.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
        if !valid_path || !valid_uuid {
            bail!("invalid volume mount {:?} at {:?}", m.uuid, m.path);
        }
    }
    let fstab_path = mnt.join("etc/fstab");
    let old = tokio::fs::read_to_string(&fstab_path).await.unwrap_or_default();
    tokio::fs::write(&fstab_path, fstab(&old, mounts)).await?;

    let dropin_dir = mnt.join("etc/systemd/system/ca-app.service.d");
    let dropin = dropin_dir.join("ca-volumes.conf");
    if mounts.is_empty() {
        let _ = tokio::fs::remove_file(&dropin).await;
        return Ok(());
    }
    for m in mounts {
        tokio::fs::create_dir_all(mnt.join(m.path.trim_start_matches('/'))).await?;
    }
    tokio::fs::create_dir_all(&dropin_dir).await?;
    tokio::fs::write(&dropin, app_mounts_dropin(mounts)).await?;
    Ok(())
}

/// `old` without lines from an earlier bake, plus one line per volume.
fn fstab(old: &str, mounts: &[Mount<'_>]) -> String {
    let mut out: String = old
        .lines()
        .filter(|l| !l.ends_with(FSTAB_MARK))
        .map(|l| format!("{l}\n"))
        .collect();
    for m in mounts {
        out.push_str(&format!(
            "UUID={} {} ext4 defaults,x-systemd.device-timeout=30s 0 2 {FSTAB_MARK}\n",
            m.uuid, m.path
        ));
    }
    out
}

fn app_mounts_dropin(mounts: &[Mount<'_>]) -> String {
    let paths: Vec<&str> = mounts.iter().map(|m| m.path).collect();
    format!("[Unit]\nRequiresMountsFor={}\n", paths.join(" "))
}

// ---------------------------------------------------------------- builds

pub struct BuildSpec<'a> {
    /// The runtime image (or the base rootfs) to build on. Copied, never changed.
    pub base_rootfs: &'a Path,
    /// The build disk; becomes the artifact.
    pub out_rootfs: &'a Path,
    pub app_dir: &'a Path,
    /// Run with bash in `/app`.
    pub command: &'a str,
    pub gateway: Ipv4Addr,
    pub nameserver: &'a str,
}

/// Copies the image and the app, and installs the one-shot build service.
pub async fn prepare_build(spec: &BuildSpec<'_>) -> Result<()> {
    copy_image(spec.base_rootfs, spec.out_rootfs).await?;
    let m = Mounted::mount(spec.out_rootfs).await?;
    let result = async {
        let mnt = &m.dir;
        let units = mnt.join("etc/systemd/system");
        let wants = units.join("multi-user.target.wants");
        tokio::fs::create_dir_all(&wants).await?;
        write_unit(&units, &wants, "ca-net.service", &net_unit(spec.gateway, spec.nameserver)).await?;

        let app = mnt.join("app");
        let _ = tokio::fs::remove_dir_all(&app).await;
        tokio::fs::create_dir_all(&app).await?;
        copy_app(spec.app_dir, &app).await?;

        let _ = tokio::fs::remove_dir_all(mnt.join(BUILD_STATE_DIR)).await;
        tokio::fs::write(mnt.join(BUILD_COMMAND_FILE), build_command_file(spec.command)).await?;
        tokio::fs::write(mnt.join(BUILD_SCRIPT), BUILD_SCRIPT_CONTENT).await?;
        write_unit(&units, &wants, BUILD_UNIT, BUILD_UNIT_CONTENT).await?;
        anyhow::Ok(())
    }
    .await;
    m.unmount(result).await
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildOutput {
    /// None: the build never recorded a result (it did not run, or the VM died).
    pub exit_code: Option<i32>,
    pub log: String,
}

/// Reads the build's result from the disk and removes the build-only files, so that booting
/// the artifact runs the app and not the build.
pub async fn finish_build(rootfs: &Path) -> Result<BuildOutput> {
    let m = Mounted::mount(rootfs).await?;
    let result = async {
        let mnt = &m.dir;
        let state = mnt.join(BUILD_STATE_DIR);
        let exit_code = tokio::fs::read_to_string(state.join("exit-code"))
            .await
            .ok()
            .and_then(|s| parse_exit_code(&s));
        let log = tokio::fs::read(state.join("build.log"))
            .await
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();

        let units = mnt.join("etc/systemd/system");
        let _ = tokio::fs::remove_file(units.join("multi-user.target.wants").join(BUILD_UNIT)).await;
        let _ = tokio::fs::remove_file(units.join(BUILD_UNIT)).await;
        let _ = tokio::fs::remove_file(mnt.join(BUILD_SCRIPT)).await;
        let _ = tokio::fs::remove_file(mnt.join(BUILD_COMMAND_FILE)).await;
        let _ = tokio::fs::remove_dir_all(&state).await;
        anyhow::Ok(BuildOutput { exit_code, log })
    }
    .await;
    m.unmount(result).await
}

fn parse_exit_code(s: &str) -> Option<i32> {
    s.trim().parse().ok()
}

/// `set -ex` echoes every command (`+ pip install ...`) and stops at the first failure.
fn build_command_file(command: &str) -> String {
    format!("set -ex\ncd /app\n{command}\n")
}

/// Runs the build once, records its output and exit code in the image, then reboots: with
/// `reboot=k`, a guest reboot makes Firecracker exit, which tells the host agent it is done.
const BUILD_SCRIPT_CONTENT: &str = "#!/bin/bash
# Written by cloud-agent. Runs the build command once, then reboots, which ends the build VM.
mkdir -p /var/lib/ca-build
cd /app
set -o pipefail
bash /app/.cloud-agent-build-cmd.sh 2>&1 | tee /var/lib/ca-build/build.log
echo $? > /var/lib/ca-build/exit-code
sync
systemctl --no-block reboot
";

const BUILD_UNIT_CONTENT: &str = "[Unit]
Description=cloud-agent build (runs once, then reboots)
After=ca-net.service network-online.target
Wants=ca-net.service

[Service]
Type=oneshot
WorkingDirectory=/app
Environment=PATH=/app/.venv/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
Environment=HOME=/root CI=1 PIP_BREAK_SYSTEM_PACKAGES=1 PIP_ROOT_USER_ACTION=ignore PIP_DISABLE_PIP_VERSION_CHECK=1 PIP_NO_CACHE_DIR=1
Environment=npm_config_update_notifier=false npm_config_fund=false npm_config_audit=false
ExecStart=/bin/bash /app/.cloud-agent-build.sh
TimeoutStartSec=infinity
StandardOutput=journal+console
StandardError=journal+console

[Install]
WantedBy=multi-user.target
";

// ---------------------------------------------------------------- units

/// fcnet-setup.sh (the base image's fcnet.service) assigns the IP from the MAC; this adds the
/// default route and DNS. The route can only be added once eth0 has its address ("Nexthop has
/// invalid gateway" before that), so the unit runs after fcnet.service and also retries for up
/// to 10 s. If the route never appears the unit fails, instead of leaving a VM with no way out.
fn net_unit(gateway: Ipv4Addr, nameserver: &str) -> String {
    format!(
        "[Unit]\n\
         Description=cloud-agent guest networking\n\
         Wants=fcnet.service\n\
         After=fcnet.service network.target\n\n\
         [Service]\n\
         Type=oneshot\n\
         RemainAfterExit=yes\n\
         ExecStart=/bin/sh -c 'for i in $(seq 100); do ip route replace default via {gateway} 2>/dev/null && break; sleep 0.1; done; ip route replace default via {gateway}'\n\
         ExecStart=/bin/sh -c 'rm -f /etc/resolv.conf; echo \"nameserver {nameserver}\" > /etc/resolv.conf'\n\n\
         [Install]\n\
         WantedBy=multi-user.target\n"
    )
}

const APP_UNIT: &str = "[Unit]
Description=cloud-agent user app
After=ca-net.service
Wants=ca-net.service

[Service]
WorkingDirectory=/app
# A Python app's virtualenv (created by the build) comes first; harmless when absent.
Environment=PATH=/app/.venv/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin
EnvironmentFile=/app/.cloud-agent.env
ExecStart=/bin/sh /app/.cloud-agent-start.sh
Restart=always
RestartSec=2
StandardOutput=journal+console
StandardError=journal+console

[Install]
WantedBy=multi-user.target
";

const GUEST_UNIT: &str = "[Unit]
Description=cloud-agent guest agent
After=ca-net.service

[Service]
ExecStart=/usr/local/bin/ca-guest
Restart=always

[Install]
WantedBy=multi-user.target
";

async fn write_unit(units: &Path, wants: &Path, name: &str, content: &str) -> Result<()> {
    tokio::fs::write(units.join(name), content).await?;
    let link = wants.join(name);
    let _ = tokio::fs::remove_file(&link).await;
    // Relative to the guest's root, so the link resolves inside the VM.
    tokio::fs::symlink(format!("/etc/systemd/system/{name}"), &link).await?;
    Ok(())
}

/// systemd `EnvironmentFile` format: `KEY="value"` with `\` and `"` escaped.
fn env_file(env: &BTreeMap<String, String>) -> String {
    env.iter()
        .filter(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .map(|(k, v)| {
            let v = v.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
            format!("{k}=\"{v}\"\n")
        })
        .collect()
}

// ---------------------------------------------------------------- files

async fn copy_image(base: &Path, out: &Path) -> Result<()> {
    if !base.exists() {
        bail!("image {} does not exist", base.display());
    }
    run("cp", &["--sparse=always", &path_str(base), &path_str(out)]).await
}

/// `tar -c | tar -x`, so excluded directories are never read.
async fn copy_app(src: &Path, dst: &Path) -> Result<()> {
    let mut args = vec!["-C".to_string(), path_str(src)];
    args.extend(tar_excludes());
    args.extend(["-cf".to_string(), "-".to_string(), ".".to_string()]);

    let mut producer = Command::new("tar")
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("running `tar`")?;
    let stdout: Stdio = producer
        .stdout
        .take()
        .context("tar stdout")?
        .try_into()
        .context("piping tar")?;
    let consumer = Command::new("tar")
        .args(["-C", &path_str(dst), "-xf", "-"])
        .stdin(stdout)
        .output()
        .await
        .context("running `tar`")?;
    let produced = producer.wait_with_output().await?;
    if !produced.status.success() || !consumer.status.success() {
        bail!(
            "copying {} into the image failed: {}{}",
            src.display(),
            String::from_utf8_lossy(&produced.stderr).trim(),
            String::from_utf8_lossy(&consumer.stderr).trim()
        );
    }
    Ok(())
}

fn tar_excludes() -> impl Iterator<Item = String> {
    COPY_EXCLUDES.iter().map(|e| format!("--exclude=./{e}"))
}

/// A loop-mounted image. Call [`Mounted::unmount`] on every path.
struct Mounted {
    dir: PathBuf,
}

impl Mounted {
    async fn mount(image: &Path) -> Result<Self> {
        let dir = PathBuf::from(format!("{}.mnt", image.display()));
        tokio::fs::create_dir_all(&dir).await?;
        if let Err(e) = run("mount", &["-o", "loop", &path_str(image), &path_str(&dir)]).await {
            let _ = tokio::fs::remove_dir(&dir).await;
            return Err(e);
        }
        Ok(Self { dir })
    }

    /// Unmounts, then returns `result` (or the unmount error if `result` was fine).
    async fn unmount<T>(self, result: Result<T>) -> Result<T> {
        let umount = run("umount", &[&path_str(&self.dir)]).await;
        let _ = tokio::fs::remove_dir(&self.dir).await;
        let value = result?;
        umount?;
        Ok(value)
    }
}

async fn run(cmd: &str, args: &[&str]) -> Result<()> {
    let out = Command::new(cmd)
        .args(args)
        .output()
        .await
        .with_context(|| format!("running `{cmd}`"))?;
    if !out.status.success() {
        bail!(
            "`{cmd} {}` failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(())
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_file_escapes_values_and_drops_bad_keys() {
        let mut env = BTreeMap::new();
        env.insert("DATABASE_URL".to_string(), "postgres://u:p\"w@h/db".to_string());
        env.insert("BAD KEY".to_string(), "x".to_string());
        assert_eq!(env_file(&env), "DATABASE_URL=\"postgres://u:p\\\"w@h/db\"\n");
    }

    #[test]
    fn build_files_record_the_result_and_reboot() {
        let cmd = build_command_file("npm ci && npm run build");
        assert_eq!(cmd, "set -ex\ncd /app\nnpm ci && npm run build\n");
        // The exit code is taken from the build, not from `tee`.
        assert!(BUILD_SCRIPT_CONTENT.contains("set -o pipefail"));
        let tee = BUILD_SCRIPT_CONTENT.find("| tee /var/lib/ca-build/build.log").unwrap();
        let code = BUILD_SCRIPT_CONTENT.find("echo $? > /var/lib/ca-build/exit-code").unwrap();
        let reboot = BUILD_SCRIPT_CONTENT.find("systemctl --no-block reboot").unwrap();
        assert!(tee < code && code < reboot, "record, then reboot");
        assert!(BUILD_UNIT_CONTENT.contains("ExecStart=/bin/bash /app/.cloud-agent-build.sh"));
        assert!(BUILD_UNIT_CONTENT.contains("PIP_BREAK_SYSTEM_PACKAGES=1"));
        // Python apps install into /app/.venv; the build and the app both run with it on PATH.
        assert!(BUILD_UNIT_CONTENT.contains("Environment=PATH=/app/.venv/bin:"));
        assert!(APP_UNIT.contains("Environment=PATH=/app/.venv/bin:"));
        assert_eq!(format!("{BUILD_STATE_DIR}/x"), "var/lib/ca-build/x", "paths are relative to the mount");
    }

    #[test]
    fn net_unit_waits_for_the_ip_before_adding_the_route() {
        let unit = net_unit(Ipv4Addr::new(172, 16, 1, 1), "1.1.1.1");
        // fcnet.service assigns eth0's address; a default route added before that is rejected.
        assert!(unit.contains("After=fcnet.service"));
        assert!(unit.contains("Wants=fcnet.service"));
        // Retries, then a last attempt whose failure fails the unit (no `;` swallowing it).
        assert!(unit.contains("ip route replace default via 172.16.1.1 2>/dev/null && break"));
        assert!(unit.contains("done; ip route replace default via 172.16.1.1'\n"));
        assert!(unit.contains("echo \"nameserver 1.1.1.1\" > /etc/resolv.conf"));
    }

    #[test]
    fn volumes_are_mounted_by_uuid_and_the_app_waits_for_them() {
        let mounts = [Mount { uuid: "0b5e6a2c-1111-4222-8333-444455556666", path: "/var/lib/ca-data" }];
        let old = format!("LABEL=root / ext4 defaults 0 1\nUUID=old /x ext4 defaults 0 2 {FSTAB_MARK}\n");
        let new = fstab(&old, &mounts);
        assert_eq!(
            new,
            format!(
                "LABEL=root / ext4 defaults 0 1\n\
                 UUID=0b5e6a2c-1111-4222-8333-444455556666 /var/lib/ca-data ext4 defaults,x-systemd.device-timeout=30s 0 2 {FSTAB_MARK}\n"
            ),
            "the old volume line is replaced, the rest kept"
        );
        assert!(!new.contains("nofail"), "a missing volume must stop the boot, not start on an empty dir");
        assert_eq!(fstab(&new, &[]), "LABEL=root / ext4 defaults 0 1\n");
        assert_eq!(app_mounts_dropin(&mounts), "[Unit]\nRequiresMountsFor=/var/lib/ca-data\n");
    }

    #[test]
    fn exit_codes_are_parsed_leniently() {
        assert_eq!(parse_exit_code("0\n"), Some(0));
        assert_eq!(parse_exit_code(" 127 "), Some(127));
        assert_eq!(parse_exit_code(""), None);
        assert_eq!(parse_exit_code("garbage"), None);
    }

    /// Runs without root: only the copy step, which is plain tar.
    #[tokio::test]
    async fn copy_app_skips_dependencies_and_vcs_but_keeps_dotfiles() {
        let base = std::env::temp_dir().join(format!("ca-builder-copy-{}", std::process::id()));
        let (src, dst) = (base.join("src"), base.join("dst"));
        let _ = std::fs::remove_dir_all(&base);
        for dir in ["node_modules/pkg", ".git", "src/node_modules", "venv"] {
            std::fs::create_dir_all(src.join(dir)).unwrap();
        }
        std::fs::write(src.join("package.json"), "{}").unwrap();
        std::fs::write(src.join(".env.example"), "A=1").unwrap();
        std::fs::write(src.join("node_modules/pkg/index.js"), "").unwrap();
        std::fs::write(src.join("src/node_modules/kept.js"), "").unwrap();
        std::fs::create_dir_all(&dst).unwrap();

        copy_app(&src, &dst).await.unwrap();
        assert!(dst.join("package.json").exists());
        assert!(dst.join(".env.example").exists(), "dotfiles are app files");
        assert!(!dst.join("node_modules").exists());
        assert!(!dst.join(".git").exists());
        assert!(!dst.join("venv").exists());
        assert!(dst.join("src/node_modules/kept.js").exists(), "only top-level matches are excluded");
        let _ = std::fs::remove_dir_all(&base);
    }
}
