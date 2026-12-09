use std::cmp::Reverse;
use std::path::Path;

use anyhow::Result;
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::paths;
use rustinfra::operations::files::DirectoryInput;
use rustinfra::operations::systemd::{DaemonReload, DaemonReloadInput, ServiceInput};
use rustinfra::operations::{DeployError, DeployHost, PreparedDeploy};

use super::operations::{directory, escaped, named, service as register_service, shell};
use super::ssl_lineage::{DeleteLineages, DeleteLineagesInput};
use crate::manifest::{ArtifactKind, DeletionPlan, OBSOLETE_OWNER};
use crate::{ProvisioningContext, ProvisioningReport, ProvisioningRuntime, reject_custom_provisioning};

/// Prepares the validated site removal sequence without connecting.
///
/// # Errors
/// Returns an error when the operation graph cannot be constructed.
pub fn prepare_site_delete(
    runtime: &ProvisioningRuntime,
    context: &ProvisioningContext,
    plan: &DeletionPlan,
) -> Result<PreparedDeploy> {
    runtime.prepare(|host| {
        stop_services(host, plan)?;
        remove_artifacts(host, plan)?;
        if plan.artifacts.iter().any(|artifact| artifact.owner == "tunnel") {
            host.add_with_options(
                DaemonReload,
                DaemonReloadInput::default(),
                named("Reload systemd after Quick Tunnel removal"),
            )?;
            let mut nginx = ServiceInput::new("nginx");
            nginx.running = None;
            nginx.reloaded = true;
            register_service(host, "Reload nginx after Quick Tunnel removal", nginx)?;
        }
        if !context.domain.is_empty() {
            host.add_stateful(
                DeleteLineages,
                DeleteLineagesInput { domain: context.domain.clone(), webroot: context.paths.acme_webroot.clone() },
                named("Remove exclusively owned certificate lineage"),
            )?;
        }
        Ok(())
    })
}

/// Removes a site directly through RustInfra after revalidating its persisted
/// deletion plan against the current project configuration.
///
/// # Errors
/// Returns an error for custom provisioning, an unsafe or malformed plan, or a
/// failed RustInfra operation.
pub async fn apply_site_delete(
    config: &Bones,
    project_root: &Path,
    persisted_plan: &str,
) -> Result<ProvisioningReport> {
    reject_custom_provisioning(project_root)?;
    let context = ProvisioningContext::from_bones(config)?;
    let plan = DeletionPlan::parse(persisted_plan, &context)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;
    let deploy = prepare_site_delete(&runtime, &context, &plan)?;
    runtime.execute(&deploy).await
}

/// Removes obsolete site artifacts after revalidating the persisted plan
/// against the current project configuration.
///
/// The plan is re-parsed before execution so unsafe paths or units are
/// rejected even if the caller built them from a stale listing.
///
/// # Errors
/// Returns an error for custom provisioning, an unsafe or malformed plan, or a
/// failed RustInfra operation.
pub async fn apply_obsolete_cleanup(
    config: &Bones,
    project_root: &Path,
    persisted_plan: &str,
) -> Result<ProvisioningReport> {
    reject_custom_provisioning(project_root)?;
    let context = ProvisioningContext::from_bones(config)?;
    let plan = DeletionPlan::parse(persisted_plan, &context)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;
    let nginx_configuration = |path: &str| {
        let path = Path::new(path);
        let parent = path.parent();
        parent == Some(Path::new(paths::ETC_NGINX_SITES_AVAILABLE))
            || parent == Some(Path::new(paths::ETC_NGINX_SITES_ENABLED))
            || parent == Some(Path::new(&context.paths.conf_root))
    };
    let deploy = runtime.prepare(|host| {
        stop_services(host, &plan)?;
        remove_artifacts(host, &plan)?;
        if !plan.services.is_empty() {
            host.add_with_options(
                DaemonReload,
                DaemonReloadInput::default(),
                named("Reload systemd after obsolete unit removal"),
            )?;
        }
        if plan.artifacts.iter().any(|artifact| nginx_configuration(&artifact.path)) {
            let mut nginx = ServiceInput::new("nginx");
            nginx.running = None;
            nginx.reloaded = true;
            register_service(host, "Reload nginx after obsolete configuration removal", nginx)?;
        }
        Ok(())
    })?;
    runtime.execute(&deploy).await
}

fn stop_services(host: &mut DeployHost<'_>, plan: &DeletionPlan) -> Result<(), DeployError> {
    for service in &plan.services {
        if service.owner == "tunnel" || service.owner == OBSOLETE_OWNER {
            let unit = escaped(&service.unit)?;
            shell(
                host,
                &format!("Stop and disable {} when installed", service.name),
                &format!("if systemctl cat -- {unit} >/dev/null 2>&1; then systemctl disable --now -- {unit}; fi"),
            )?;
            continue;
        }
        let mut input = ServiceInput::new(&service.unit);
        input.running = Some(false);
        input.enabled = Some(false);
        register_service(host, &format!("Stop and disable {}", service.name), input)?;
    }
    Ok(())
}

fn remove_artifacts(host: &mut DeployHost<'_>, plan: &DeletionPlan) -> Result<(), DeployError> {
    let mut artifacts = plan.artifacts.iter().collect::<Vec<_>>();
    artifacts.sort_by_key(|artifact| Reverse(artifact.path.len()));
    for artifact in artifacts {
        let name = format!("Remove {}", artifact.name);
        if artifact.kind == ArtifactKind::Directory {
            let mut input = DirectoryInput::new(&artifact.path);
            input.present = false;
            input.recursive = true;
            directory(host, &name, input)?;
        } else {
            shell(host, &name, &format!("rm -f -- {}", escaped(&artifact.path)?))?;
        }
    }
    Ok(())
}
