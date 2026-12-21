use std::path::Path;

use anyhow::Result;
use bonesdeploy_core::config::{Bones, RuntimeBackend};
use bonesdeploy_core::framework::built_in;
use bonesinfra::provisioning::{
    ProvisioningPlan, prepare_maintenance_disable, prepare_maintenance_enable, prepare_maintenance_ingress_upgrade,
};
use bonesinfra::{ProvisioningContext, ProvisioningRuntime, TemplateResolver};

fn config() -> Bones {
    let mut config = Bones::for_site("example");
    config.host = "server.example.com".to_owned();
    config.runtime.template = "angular".to_owned();
    config
}

fn config_for(framework: &str) -> Bones {
    let mut config = Bones::for_site("example");
    config.host = "server.example.com".to_owned();
    config.runtime.template = framework.to_owned();
    config.framework = built_in::find(framework).ok().flatten();
    config
}

fn project(config: &Bones) -> Result<tempfile::TempDir> {
    let project = tempfile::tempdir()?;
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    Ok(project)
}

fn enable_operation_names(project: &Path, config: &Bones) -> Result<Vec<String>> {
    let context = ProvisioningContext::from_bones(config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;
    let prepared = prepare_maintenance_enable(&context, &runtime, &TemplateResolver::new(project))?;
    Ok(ProvisioningPlan::single("maintenance", prepared).operation_names())
}

// Enabling maintenance must create and render the maintenance page before writing the site's maintenance marker. The first and last operation assertions protect visitors from seeing an enabled maintenance response before its page exists, while confirming the marker is the final activation step.
#[test]
fn enabling_maintenance_renders_the_page_before_marking_the_site() -> Result<()> {
    let config = config();
    let project = project(&config)?;

    let names = enable_operation_names(project.path(), &config)?;

    assert_eq!(names.first().map(String::as_str), Some("Ensure maintenance page directory exists"));
    assert!(names.iter().any(|name| name == "Render site maintenance page"));
    assert_eq!(names.last().map(String::as_str), Some("Enable site maintenance mode"));
    Ok(())
}

// Disabling maintenance must consist solely of removing the site's maintenance marker, without rerendering pages or changing ingress. The exact one-operation plan protects normal site restoration from unrelated destructive or disruptive changes.
#[test]
fn disabling_maintenance_only_removes_the_marker() -> Result<()> {
    let context = ProvisioningContext::from_bones(&config())?;
    let runtime = ProvisioningRuntime::new(&context.server)?;

    let prepared = prepare_maintenance_disable(&context, &runtime)?;

    assert_eq!(
        ProvisioningPlan::single("maintenance", prepared).operation_names(),
        vec!["Disable site maintenance mode".to_owned()]
    );
    Ok(())
}

// A Docker/Compose runtime without a managed compose port owns its ingress, so maintenance enablement must reject it instead of manipulating BonesDeploy's nginx. The returned managed-ingress error prevents the wrong proxy layer from being marked and keeps maintenance behavior aligned with the component that actually serves the site.
#[test]
fn enabling_maintenance_requires_bonesdeploy_managed_ingress() -> Result<()> {
    let mut config = config();
    config.runtime.backend = RuntimeBackend::Docker;
    config.runtime.compose_port = None;
    let project = project(&config)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;

    let Err(error) = prepare_maintenance_enable(&context, &runtime, &TemplateResolver::new(project.path())) else {
        return Err(anyhow::anyhow!("maintenance mode accepted a stack that owns its own ingress"));
    };

    assert!(error.to_string().contains("managed nginx ingress"), "{error}");
    Ok(())
}

// Upgrading a stale Laravel ingress must deploy the current AppArmor, per-site nginx service and configuration, restart nginx, render maintenance content, and enable the marker last, without PHP-FPM or worker operations. These operation assertions protect PHP sites from incomplete ingress migration and unrelated service restarts while ensuring visitors cannot hit maintenance mode before its page is ready.
#[test]
fn ingress_upgrade_brings_a_stale_php_ingress_current_and_arms_the_page_last() -> Result<()> {
    let config = config_for("laravel");
    let project = project(&config)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;

    let Some(plan) = prepare_maintenance_ingress_upgrade(&context, &runtime, &TemplateResolver::new(project.path()))?
    else {
        anyhow::bail!("a PHP runtime has a managed nginx ingress to upgrade");
    };
    let names = plan.operation_names();

    assert!(names.contains(&"Deploy per-project nginx AppArmor profile".to_owned()), "{names:?}");
    assert!(names.contains(&"Deploy per-site nginx systemd service".to_owned()), "{names:?}");
    assert!(names.contains(&"Deploy PHP framework per-site nginx config".to_owned()), "{names:?}");
    assert!(names.contains(&"Restart site nginx service".to_owned()), "{names:?}");
    assert!(names.contains(&"Render site maintenance page".to_owned()), "{names:?}");
    assert_eq!(names.last().map(String::as_str), Some("Enable site maintenance mode"), "{names:?}");
    assert!(!names.iter().any(|name| name.contains("PHP-FPM")), "{names:?}");
    assert!(!names.iter().any(|name| name.contains("worker")), "{names:?}");
    assert!(!names.iter().any(|name| name.contains("Enable and restart site systemd target")), "{names:?}");
    Ok(())
}

// For a stale static runtime, ingress upgrade must replace the site nginx configuration and arm maintenance only after that work. The required static-config operation and final marker assertion protect static sites from exposing an unprepared maintenance page and keep activation ordered after the configuration update.
#[test]
fn ingress_upgrade_handles_a_stale_static_ingress() -> Result<()> {
    let config = config();
    let project = project(&config)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;

    let Some(plan) = prepare_maintenance_ingress_upgrade(&context, &runtime, &TemplateResolver::new(project.path()))?
    else {
        anyhow::bail!("a static runtime has a managed nginx ingress to upgrade");
    };
    let names = plan.operation_names();

    assert!(names.contains(&"Deploy per-site static nginx config".to_owned()), "{names:?}");
    assert_eq!(names.last().map(String::as_str), Some("Enable site maintenance mode"), "{names:?}");
    Ok(())
}

// When Compose owns ingress, maintenance ingress upgrade must return no plan rather than generate nginx operations. The `None` result protects container-managed routing from being overwritten by an inapplicable host nginx upgrade.
#[test]
fn ingress_upgrade_is_unavailable_when_compose_owns_its_ingress() -> Result<()> {
    let mut config = config();
    config.runtime.backend = RuntimeBackend::Docker;
    config.runtime.compose_port = None;
    let project = project(&config)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;

    let upgraded = prepare_maintenance_ingress_upgrade(&context, &runtime, &TemplateResolver::new(project.path()))?;

    assert!(upgraded.is_none(), "expected no upgrade for a stack that owns its ingress");
    Ok(())
}
