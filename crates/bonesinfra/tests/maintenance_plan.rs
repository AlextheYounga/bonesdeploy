use std::path::Path;

use anyhow::Result;
use bonesdeploy_core::config::{Bones, RuntimeBackend};
use bonesinfra::provisioning::{ProvisioningPlan, prepare_maintenance_disable, prepare_maintenance_enable};
use bonesinfra::{ProvisioningContext, ProvisioningRuntime, TemplateResolver};

fn config() -> Bones {
    let mut config = Bones::for_site("example");
    config.host = "server.example.com".to_owned();
    config.runtime.template = "angular".to_owned();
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
