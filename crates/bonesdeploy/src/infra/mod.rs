pub mod git;
pub mod progress;
pub mod ssh;

use anyhow::Result;
use bonesdeploy_core::config::{self, Bones};

/// Publishes the committed project configuration as the remote control-plane
/// snapshot. Only `config.ron` content is sent; machine-local `.env` values
/// never leave the workstation.
pub async fn sync_control_plane(transport: &ssh::SshTransport, config: &Bones) -> Result<()> {
    let body = config::to_ron(config)?;
    let command = sync_control_plane_command(&config.project_name);
    transport.stream_cmd_with_stdin(&command, body.as_bytes()).await
}

pub fn artifact_deploy_command(site: &str) -> String {
    format!("sudo -n bonesremote deploy --site {}", ssh::shell_quote(site))
}

pub fn sync_control_plane_command(site: &str) -> String {
    format!("sudo -n bonesremote config sync --site {}", ssh::shell_quote(site))
}

pub fn shared_import_command(site: &str) -> String {
    format!("sudo -n bonesremote shared import --site {}", ssh::shell_quote(site))
}

pub fn shared_install_environment_command(site: &str) -> String {
    format!("sudo -n bonesremote shared install-environment --site {}", ssh::shell_quote(site))
}

pub fn remove_site_command(site: &str) -> String {
    format!("sudo -n bonesremote remove-site --site {}", ssh::shell_quote(site))
}

/// Best-effort probe of the installed remote BonesRemote version.
///
/// Returns `None` when the host is unreachable, the project is not configured,
/// or BonesRemote does not report a version. Callers warn; they must not fail
/// a local command because the probe was unavailable.
pub async fn remote_version(config: &Bones) -> Option<String> {
    let transport = ssh::SshTransport::connect(config).await.ok()?;
    let output = transport.run_cmd("bonesremote version").await.ok();
    let _ = transport.close().await;
    output.as_deref().map(str::trim).and_then(|line| line.strip_prefix("bonesremote ")).map(str::to_owned)
}
