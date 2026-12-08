pub mod git;
pub mod progress;
pub mod ssh;

use anyhow::Result;
use bonesdeploy_core::config::{self, Bones, RuntimeBackend};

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

/// Observed maintenance state of one site.
pub struct MaintenanceProbe {
    /// The maintenance marker exists, so the site serves its maintenance page.
    pub enabled: bool,
    /// The installed nginx configuration checks the maintenance marker. A site
    /// provisioned before maintenance mode existed does not.
    pub supported: bool,
    /// BonesDeploy serves this site's ingress. A Compose stack without
    /// `runtime.compose_port` owns its ingress and cannot show a page.
    pub managed_ingress: bool,
}

/// Reads the maintenance marker and the per-site nginx configuration.
///
/// # Errors
/// Returns an error when the host is unreachable or either check cannot run.
pub async fn maintenance_probe(config: &Bones) -> Result<MaintenanceProbe> {
    let context = bonesinfra::ProvisioningContext::from_bones(config)?;
    let managed_ingress = !(context.backend == RuntimeBackend::Docker && context.compose_port.is_none());
    let transport = ssh::SshTransport::connect(config).await?;
    let enabled =
        probe_command(&transport, &format!("test -e {}", ssh::shell_quote(&context.paths.maintenance_flag))).await?;
    let supported = probe_command(
        &transport,
        &format!("grep -q -- __bonesdeploy_maintenance {}", ssh::shell_quote(&context.paths.site_nginx_config)),
    )
    .await?;
    transport.close().await?;
    Ok(MaintenanceProbe { enabled, supported, managed_ingress })
}

async fn probe_command(transport: &ssh::SshTransport, command: &str) -> Result<bool> {
    transport.run_cmd(&format!("{command} && printf yes || printf no")).await.map(|output| output.trim() == "yes")
}
