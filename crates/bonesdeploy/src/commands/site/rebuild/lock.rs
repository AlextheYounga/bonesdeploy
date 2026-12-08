use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::paths;
use tokio::io::{DuplexStream, duplex};
use tokio::task::JoinHandle;
use tokio::time::{Instant, sleep};

use crate::infra::ssh;

/// How long the CLI waits for the remote guard to prove it holds the lock.
const READY_TIMEOUT: Duration = Duration::from_secs(10);
const READY_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// The site's release deployment lock, held across the runtime switch.
///
/// BonesRemote owns this lock through `DeploymentLock::acquire`. No BonesRemote
/// command holds it for an external CLI phase, so the CLI acquires the same
/// lock file with `flock` through a dedicated SSH channel and keeps that
/// channel open for the duration of the switch. The channel closing is what
/// releases the lock, so a crashed or killed CLI cannot strand it.
pub(super) struct SiteDeploymentLock {
    writer: Option<DuplexStream>,
    hold: Option<JoinHandle<Result<()>>>,
}

impl SiteDeploymentLock {
    /// Acquires the site deployment lock, failing when a release is running.
    ///
    /// # Errors
    /// Returns an error when the privileged SSH connection fails, another
    /// deployment already holds the lock, or the guard cannot confirm holding
    /// it before [`READY_TIMEOUT`].
    pub(super) async fn acquire(config: &Bones) -> Result<Self> {
        let site = config.project_name.clone();
        let lock = deployment_lock_path(&site);
        let marker = marker_path(&site);
        let command = hold_command(&site, &lock, &marker);
        let session = ssh::SshTransport::connect_privileged(config)
            .await
            .context("Failed to connect as the privileged remote user to acquire the site deployment lock")?;
        let (reader, writer) = duplex(64);
        let hold = tokio::spawn(async move { session.stream_cmd_with_reader(&command, &[], reader).await });

        let probe = ssh::SshTransport::connect_privileged(config)
            .await
            .context("Failed to connect as the privileged remote user to confirm the site deployment lock")?;
        let ready = wait_until_locked(&probe, &marker, &hold).await;
        let _ = probe.close().await;

        if let Err(error) = ready {
            hold.abort();
            let _ = hold.await;
            return Err(error);
        }
        Ok(Self { writer: Some(writer), hold: Some(hold) })
    }

    /// Closes the guard channel and waits for the remote process to release the
    /// lock.
    ///
    /// # Errors
    /// Returns an error when the guard process failed while holding the lock.
    pub(super) async fn release(mut self) -> Result<()> {
        drop(self.writer.take());
        let Some(hold) = self.hold.take() else {
            return Ok(());
        };
        hold.await.map_err(|error| anyhow!("Site deployment lock guard failed: {error}"))??;
        Ok(())
    }
}

fn deployment_lock_path(site: &str) -> String {
    paths::bonesremote_sites_root().join(format!(".{site}.{}", paths::DEPLOYMENT_LOCK_FILE)).display().to_string()
}

fn marker_path(site: &str) -> String {
    static ATTEMPT: AtomicU64 = AtomicU64::new(0);
    let attempt = ATTEMPT.fetch_add(1, Ordering::Relaxed);
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |duration| duration.as_nanos());
    format!(
        "{}/bonesdeploy-{site}-rebuild-{}-{stamp}-{attempt}.lock-ready",
        paths::RUNTIME_SOCKET_PARENT,
        process::id()
    )
}

fn hold_command(site: &str, lock: &str, marker: &str) -> String {
    let lock = ssh::shell_quote(lock);
    let marker = ssh::shell_quote(marker);
    let busy = ssh::shell_quote(&format!("Another deployment is running for {site}."));
    format!(
        "set -eu; mkdir -p \"$(dirname {lock})\"; rm -f {marker}; exec 9>>{lock}; \
         if ! flock -n 9; then printf '%s\\n' {busy} >&2; exit 1; fi; \
         : > {marker}; cat >/dev/null; rm -f {marker}"
    )
}

async fn wait_until_locked(probe: &ssh::SshTransport, marker: &str, hold: &JoinHandle<Result<()>>) -> Result<()> {
    let command = format!("test -e {}", ssh::shell_quote(marker));
    let deadline = Instant::now() + READY_TIMEOUT;
    loop {
        if probe.run_cmd(&command).await.is_ok() {
            return Ok(());
        }
        if hold.is_finished() {
            bail!("Could not acquire the site deployment lock; another deployment may be running");
        }
        if Instant::now() >= deadline {
            bail!("Timed out waiting for the site deployment lock");
        }
        sleep(READY_POLL_INTERVAL).await;
    }
}

#[cfg(test)]
mod tests {
    use super::{deployment_lock_path, hold_command, marker_path};

    #[test]
    fn deployment_lock_path_matches_the_bonesremote_site_lock() {
        assert_eq!(deployment_lock_path("atlas"), "/root/.config/bonesremote/sites/.atlas.deployment.lock");
    }

    #[test]
    fn hold_command_uses_a_non_blocking_flock_on_the_site_lock_and_closes_on_stdin_eof() {
        let command = hold_command("atlas", "/root/.config/bonesremote/sites/.atlas.deployment.lock", "/run/marker");
        assert!(command.contains("flock -n 9"));
        assert!(command.contains("cat >/dev/null"));
        assert!(command.contains("Another deployment is running for atlas."));
    }

    #[test]
    fn marker_path_is_unique_per_attempt_inside_the_runtime_directory() {
        let first = marker_path("atlas");
        let second = marker_path("atlas");
        assert!(first.starts_with("/run/bonesdeploy-atlas-rebuild-"));
        assert!(first.ends_with(".lock-ready"));
        assert_ne!(first, second);
    }
}
