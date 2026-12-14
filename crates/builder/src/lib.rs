//! Turns "a directory of code" into "an ext4 rootfs that boots and runs it".
//!
//! Today: copy the base rootfs (your `ubuntu-24.04.ext4`), loop-mount it, copy the app to `/app`,
//! write its env file and systemd units, unmount. This replaces the scp/ssh deploy steps in
//! `Notes/Scripts/fircracker internal app run test.txt`. Requires root (mount).
//!
//! Next steps:
//! - install dependencies (npm ci / pip install) inside a throwaway build VM, not on the host
//! - build OCI images with Railpack/Nixpacks and convert them to ext4
//! - shared read-only base image + small per-VM overlay, instead of a full copy per VM
//! - resize the rootfs (`truncate` + `resize2fs`) when apps need more space

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use tokio::process::Command;

pub struct BakeSpec<'a> {
    pub base_rootfs: &'a Path,
    pub out_rootfs: &'a Path,
    pub app_dir: Option<&'a Path>,
    pub start_command: Option<&'a str>,
    pub env: &'a BTreeMap<String, String>,
    /// The VM's default gateway (the host side of its tap device).
    pub gateway: Ipv4Addr,
    pub nameserver: &'a str,
    /// Optional `ca-guest` binary to install and start inside the VM.
    pub guest_agent_bin: Option<&'a Path>,
}

pub async fn bake(spec: &BakeSpec<'_>) -> Result<()> {
    if spec.app_dir.is_some() && spec.start_command.is_none() {
        bail!("an app directory was given without a start command");
    }

    let out = path_str(spec.out_rootfs);
    run("cp", &["--sparse=always", &path_str(spec.base_rootfs), &out]).await?;

    let mnt = PathBuf::from(format!("{out}.mnt"));
    tokio::fs::create_dir_all(&mnt).await?;
    let mnt_s = path_str(&mnt);
    run("mount", &["-o", "loop", &out, &mnt_s]).await?;

    let result = write_contents(spec, &mnt).await;

    let umount = run("umount", &[&mnt_s]).await;
    let _ = tokio::fs::remove_dir(&mnt).await;
    result?;
    umount?;
    tracing::info!(rootfs = %out, "rootfs baked");
    Ok(())
}

async fn write_contents(spec: &BakeSpec<'_>, mnt: &Path) -> Result<()> {
    let units = mnt.join("etc/systemd/system");
    let wants = units.join("multi-user.target.wants");
    tokio::fs::create_dir_all(&wants).await?;

    // Networking: fcnet-setup.sh assigns the IP from the MAC; we add the route and DNS that
    // your boot script used to set over SSH.
    write_unit(
        &units,
        &wants,
        "ca-net.service",
        &format!(
            "[Unit]\n\
             Description=cloud-agent guest networking\n\
             After=network.target\n\n\
             [Service]\n\
             Type=oneshot\n\
             RemainAfterExit=yes\n\
             ExecStart=/bin/sh -c 'ip route replace default via {gw}; rm -f /etc/resolv.conf; echo \"nameserver {ns}\" > /etc/resolv.conf'\n\n\
             [Install]\n\
             WantedBy=multi-user.target\n",
            gw = spec.gateway,
            ns = spec.nameserver,
        ),
    )
    .await?;

    if let (Some(app_dir), Some(cmd)) = (spec.app_dir, spec.start_command) {
        let app = mnt.join("app");
        let _ = tokio::fs::remove_dir_all(&app).await;
        tokio::fs::create_dir_all(&app).await?;
        let src = format!("{}/.", path_str(app_dir));
        run("cp", &["-a", &src, &path_str(&app)]).await?;

        tokio::fs::write(app.join(".cloud-agent.env"), env_file(spec.env)).await?;
        tokio::fs::write(
            app.join(".cloud-agent-start.sh"),
            format!("#!/bin/sh\nset -e\ncd /app\nexec {cmd}\n"),
        )
        .await?;

        write_unit(
            &units,
            &wants,
            "ca-app.service",
            "[Unit]\n\
             Description=cloud-agent user app\n\
             After=ca-net.service\n\
             Wants=ca-net.service\n\n\
             [Service]\n\
             WorkingDirectory=/app\n\
             EnvironmentFile=/app/.cloud-agent.env\n\
             ExecStart=/bin/sh /app/.cloud-agent-start.sh\n\
             Restart=always\n\
             RestartSec=2\n\
             StandardOutput=journal+console\n\
             StandardError=journal+console\n\n\
             [Install]\n\
             WantedBy=multi-user.target\n",
        )
        .await?;
    }

    if let Some(bin) = spec.guest_agent_bin {
        let dest = mnt.join("usr/local/bin/ca-guest");
        tokio::fs::create_dir_all(dest.parent().unwrap()).await?;
        tokio::fs::copy(bin, &dest)
            .await
            .with_context(|| format!("copying guest agent {}", bin.display()))?;
        run("chmod", &["755", &path_str(&dest)]).await?;
        write_unit(
            &units,
            &wants,
            "ca-guest.service",
            "[Unit]\n\
             Description=cloud-agent guest agent\n\
             After=ca-net.service\n\n\
             [Service]\n\
             ExecStart=/usr/local/bin/ca-guest\n\
             Restart=always\n\n\
             [Install]\n\
             WantedBy=multi-user.target\n",
        )
        .await?;
    }
    Ok(())
}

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
}
