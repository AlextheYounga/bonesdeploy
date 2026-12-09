use std::path::Path;

use anyhow::Result;
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::paths;

use crate::frameworks;
use crate::provisioning::{ProvisioningChain, ProvisioningPlan};
use crate::{
    ProvisioningContext, ProvisioningReport, ProvisioningRuntime, TemplateResolver, reject_custom_provisioning,
};

mod common;
mod compose;
mod native;

/// Prepares the selected native framework or Compose runtime without
/// connecting to the target host.
///
/// Slow package or runtime installs run as one chain while independent
/// filesystem, systemd, and nginx operations run as another; service
/// activation waits for both.
///
/// # Errors
/// Returns an error for invalid framework values, missing project templates,
/// or an invalid operation graph.
pub fn prepare_runtime(
    context: &ProvisioningContext,
    runtime: &ProvisioningRuntime,
    templates: &TemplateResolver,
) -> Result<ProvisioningPlan> {
    if context.backend.is_docker() {
        let assets = compose::Assets::resolve(templates)?;
        let template_data = context.template_data()?;
        let docker = runtime.prepare(|host| compose::add_install(host, &assets))?;
        let configuration =
            runtime.prepare(|host| compose::add_configuration(host, context, &template_data, &assets))?;
        let finish = runtime.prepare(|host| compose::finish(host, context, &assets))?;
        return Ok(ProvisioningPlan::new()
            .phase(vec![
                ProvisioningChain::new("docker", docker),
                ProvisioningChain::new("configuration", configuration),
            ])
            .phase(vec![ProvisioningChain::new("finish", finish)]));
    }

    let plan = frameworks::plan(context, templates.project_root())?;
    if plan == frameworks::RuntimePlan::Custom {
        return Ok(ProvisioningPlan::single("custom", runtime.prepare(|_| Ok(()))?));
    }
    let common_assets = common::Assets::resolve(templates)?;
    let native_assets = native::Assets::resolve(templates, &plan)?;
    let template_data = context.template_data()?;
    let uses_tcp = matches!(&plan, frameworks::RuntimePlan::Server(server) if server.tcp_port.is_some());

    if matches!(&plan, frameworks::RuntimePlan::Server(_)) {
        let runtimes = runtime.prepare(|host| native::add_runtimes(host, context, &plan, &native_assets))?;
        let configuration = runtime.prepare(|host| {
            common::setup(host, context, &template_data, &common_assets, uses_tcp)?;
            native::add(host, context, &template_data, &plan, &native_assets)?;
            Ok(())
        })?;
        let finish = runtime.prepare(|host| common::finish(host, context, &common_assets))?;
        return Ok(ProvisioningPlan::new()
            .phase(vec![
                ProvisioningChain::new("runtimes", runtimes),
                ProvisioningChain::new("configuration", configuration),
            ])
            .phase(vec![ProvisioningChain::new("finish", finish)]));
    }

    let deploy = runtime.prepare(|host| {
        common::setup(host, context, &template_data, &common_assets, uses_tcp)?;
        native::add(host, context, &template_data, &plan, &native_assets)?;
        common::finish(host, context, &common_assets)?;
        Ok(())
    })?;
    Ok(ProvisioningPlan::single("runtime", deploy))
}

/// Applies the selected runtime directly through RustInfra.
///
/// # Errors
/// Returns an error for existing custom provisioning, invalid configuration,
/// missing templates, or failed RustInfra operations.
pub async fn apply_runtime(config: &Bones, project_root: &Path) -> Result<ProvisioningReport> {
    reject_custom_provisioning(project_root)?;
    let context = ProvisioningContext::from_bones(config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;
    let plan = prepare_runtime(&context, &runtime, &TemplateResolver::new(project_root))?;
    runtime.execute_plan(plan).await
}

/// Prepares the ingress upgrade that brings a site provisioned before
/// maintenance mode up to the current maintenance contract and arms the page.
///
/// The upgrade deploys the nginx AppArmor profile, the per-site nginx service,
/// and the per-site nginx configuration with the maintenance block, restarts
/// the per-site nginx so the configuration takes effect, then renders the
/// maintenance page and creates the marker last, so the page serves from the
/// first request the upgraded ingress handles. Backend services are untouched:
/// the rebuild switch that follows applies them behind the armed page.
///
/// Returns `None` for runtimes without a BonesDeploy-managed per-site nginx.
///
/// # Errors
/// Returns an error for missing templates or an invalid operation graph.
pub fn prepare_maintenance_ingress_upgrade(
    context: &ProvisioningContext,
    runtime: &ProvisioningRuntime,
    templates: &TemplateResolver,
) -> Result<Option<ProvisioningPlan>> {
    let page = templates.resolve(paths::TEMPLATE_NGINX_MAINTENANCE)?;
    let template_data = context.template_data()?;

    if context.backend.is_docker() {
        if context.compose_port.is_none() {
            return Ok(None);
        }
        let assets = compose::Assets::resolve(templates)?;
        let deploy = runtime.prepare(|host| {
            common::prepare_nginx_profile(host, context, &template_data, &assets.common, true)?;
            compose::add_ingress_config(host, context, &template_data, &assets.nginx)?;
            common::restart_site_nginx(host, context)?;
            super::maintenance::add_page_and_marker(host, context, &page, &template_data)?;
            Ok(())
        })?;
        return Ok(Some(ProvisioningPlan::single("maintenance-ingress", deploy)));
    }

    let plan = frameworks::plan(context, templates.project_root())?;
    if plan == frameworks::RuntimePlan::Custom {
        return Ok(None);
    }
    let common_assets = common::Assets::resolve(templates)?;
    let native_assets = native::Assets::resolve(templates, &plan)?;
    let uses_tcp = matches!(&plan, frameworks::RuntimePlan::Server(server) if server.tcp_port.is_some());
    let deploy = runtime.prepare(|host| {
        common::prepare_nginx_profile(host, context, &template_data, &common_assets, uses_tcp)?;
        common::prepare_nginx_service(host, context, &template_data, &common_assets, uses_tcp)?;
        native::add_ingress_config(host, context, &template_data, &plan, &native_assets)?;
        common::restart_site_nginx(host, context)?;
        super::maintenance::add_page_and_marker(host, context, &page, &template_data)?;
        Ok(())
    })?;
    Ok(Some(ProvisioningPlan::single("maintenance-ingress", deploy)))
}
