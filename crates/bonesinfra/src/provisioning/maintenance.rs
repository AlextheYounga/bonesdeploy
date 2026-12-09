use std::path::Path;

use anyhow::Result;
use bonesdeploy_core::config::Bones;
use rustinfra::api::FileMode;
use rustinfra::operations::files::{DirectoryInput, File, FileInput, TemplateInput};
use rustinfra::operations::{DeployError, DeployHost, PreparedDeploy};

use bonesdeploy_core::paths;

use super::operations::{directory, escaped, named, shell, template as register_template};
use super::require_managed_ingress;
use crate::{
    ProvisioningContext, ProvisioningReport, ProvisioningRuntime, TemplateResolver, reject_custom_provisioning,
};

/// Prepares the maintenance page and its enabled marker without connecting.
///
/// Enabling is a file-only change: the rendered nginx configuration checks the
/// marker on every request, so maintenance mode starts and stops without a
/// service reload or restart. The marker survives runtime reapplication, so a
/// site already in maintenance stays there across a rebuild switch.
///
/// # Errors
/// Returns an error when BonesDeploy does not manage the runtime's ingress, the
/// maintenance page template is missing, or the operation graph is invalid.
pub fn prepare_maintenance_enable(
    context: &ProvisioningContext,
    runtime: &ProvisioningRuntime,
    templates: &TemplateResolver,
) -> Result<PreparedDeploy> {
    require_managed_ingress(context, "Site maintenance mode")?;
    let page = templates.resolve(paths::TEMPLATE_NGINX_MAINTENANCE)?;
    let data = context.template_data()?;
    runtime.prepare(|host| {
        add_page(host, context, &page, &data)?;
        add_marker(host, context)?;
        Ok(())
    })
}

/// Prepares removal of the maintenance marker without connecting.
///
/// The rendered page is kept so a later enable only has to recreate the marker.
///
/// # Errors
/// Returns an error when the operation graph is invalid.
pub fn prepare_maintenance_disable(
    context: &ProvisioningContext,
    runtime: &ProvisioningRuntime,
) -> Result<PreparedDeploy> {
    runtime.prepare(|host| {
        shell(
            host,
            "Disable site maintenance mode",
            &format!("rm -f -- {}", escaped(&context.paths.maintenance_flag)?),
        )?;
        Ok(())
    })
}

/// Enables maintenance mode directly through RustInfra.
///
/// # Errors
/// Returns an error for unsupported custom provisioning, invalid configuration,
/// a missing template, or failed operations.
pub async fn apply_maintenance_enable(config: &Bones, project_root: &Path) -> Result<ProvisioningReport> {
    reject_custom_provisioning(project_root)?;
    let context = ProvisioningContext::from_bones(config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;
    let templates = TemplateResolver::new(project_root);
    let deploy = prepare_maintenance_enable(&context, &runtime, &templates)?;
    runtime.execute(&deploy).await
}

/// Disables maintenance mode directly through RustInfra.
///
/// # Errors
/// Returns an error for unsupported custom provisioning, invalid configuration,
/// or failed operations.
pub async fn apply_maintenance_disable(config: &Bones, project_root: &Path) -> Result<ProvisioningReport> {
    reject_custom_provisioning(project_root)?;
    let context = ProvisioningContext::from_bones(config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;
    let deploy = prepare_maintenance_disable(&context, &runtime)?;
    runtime.execute(&deploy).await
}

/// Upgrades a site's ingress to the current maintenance contract and enables
/// maintenance mode in one provisioning pass.
///
/// For a site whose installed nginx configuration predates maintenance mode,
/// this deploys the current ingress files, restarts the per-site nginx, and
/// arms the maintenance page, without touching backend services, so the
/// rebuild switch that follows runs behind the page. Returns `None` when the
/// runtime has no BonesDeploy-managed per-site nginx to upgrade.
///
/// # Errors
/// Returns an error for unsupported custom provisioning, invalid
/// configuration, a missing template, or failed operations.
pub async fn apply_maintenance_ingress_upgrade(
    config: &Bones,
    project_root: &Path,
) -> Result<Option<ProvisioningReport>> {
    reject_custom_provisioning(project_root)?;
    let context = ProvisioningContext::from_bones(config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;
    let templates = TemplateResolver::new(project_root);
    let Some(plan) = super::prepare_maintenance_ingress_upgrade(&context, &runtime, &templates)? else {
        return Ok(None);
    };
    Ok(Some(runtime.execute_plan(plan).await?))
}

/// Registers the maintenance page and its enabled marker, in that order, so
/// the marker is the operation that arms the page.
pub(super) fn add_page_and_marker(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    page: &Path,
    data: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), DeployError> {
    add_page(host, context, page, data)?;
    add_marker(host, context)
}

fn add_page(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    page: &Path,
    data: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), DeployError> {
    let mut input = DirectoryInput::new(&context.paths.maintenance_dir);
    input.user = Some(context.runtime_user.clone());
    input.group = Some(context.runtime_group.clone());
    input.mode = FileMode::from_bits(0o750);
    directory(host, "Ensure maintenance page directory exists", input)?;

    let mut index = TemplateInput::new(page, &context.paths.maintenance_index);
    index.data = data.clone();
    index.user = Some(context.runtime_user.clone());
    index.group = Some(context.runtime_group.clone());
    index.mode = FileMode::from_bits(0o644);
    register_template(host, "Render site maintenance page", index)
}

fn add_marker(host: &mut DeployHost<'_>, context: &ProvisioningContext) -> Result<(), DeployError> {
    let mut marker = FileInput::new(&context.paths.maintenance_flag);
    marker.user = Some(context.runtime_user.clone());
    marker.group = Some(context.runtime_group.clone());
    marker.mode = FileMode::from_bits(0o644);
    host.add_stateful(File, marker, named("Enable site maintenance mode"))?;
    Ok(())
}
