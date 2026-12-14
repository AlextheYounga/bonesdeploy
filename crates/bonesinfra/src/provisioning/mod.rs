mod backup;
mod deletion;
mod helpers;
mod identities;
mod maintenance;
mod operations;
mod plan;
mod runtime;
mod server;
mod site;
mod ssl;
pub(crate) mod ssl_lineage;
mod tunnel;

pub use deletion::{apply_obsolete_cleanup, apply_site_delete, prepare_site_delete};
pub use helpers::{apply_helpers, prepare_helpers};
pub use maintenance::{
    apply_maintenance_disable, apply_maintenance_enable, apply_maintenance_ingress_upgrade,
    prepare_maintenance_disable, prepare_maintenance_enable,
};
pub use plan::{ProvisioningChain, ProvisioningPlan};
pub use runtime::{apply_runtime, prepare_maintenance_ingress_upgrade, prepare_runtime};
pub use server::{apply_server_setup, prepare_server_setup};
pub use site::{apply_site_setup, prepare_site_setup};
pub use ssl::{apply_ssl, prepare_ssl};
pub use ssl_lineage::{SslSelection, allocate_lineage_name, lineage_check_command, usable_lineage_command};
pub use tunnel::{apply_tunnel_start, apply_tunnel_stop, prepare_tunnel_start, prepare_tunnel_stop};

use anyhow::{Result, bail};

use crate::ProvisioningContext;

/// Rejects runtimes whose ingress BonesDeploy does not manage.
///
/// Without the per-site nginx layer there is no place to serve a maintenance
/// page or a Quick Tunnel route from.
///
/// # Errors
/// Returns an error for Docker runtimes without managed Compose ingress.
pub(super) fn require_managed_ingress(context: &ProvisioningContext, feature: &str) -> Result<()> {
    if context.compose_owns_ingress() {
        bail!("{feature} requires Docker Compose managed nginx ingress (compose_port)");
    }
    Ok(())
}
