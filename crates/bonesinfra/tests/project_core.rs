use std::fs;

use anyhow::Result;
use bonesdeploy_core::config::{Runtime, RuntimeBackend};

const FRAMEWORKS: &[&str] = &["angular", "django", "laravel", "next", "nuxt", "rails", "sveltekit", "vue"];

#[test]
fn native_materialization_does_not_install_a_framework_definition() -> Result<()> {
    for framework in FRAMEWORKS {
        let project = tempfile::tempdir()?;
        let templates = bonesinfra::materialize_project_artifacts(project.path(), &native_runtime(framework))?;
        let infra = project.path().join("infra");

        assert_eq!(templates, infra.join("templates"));
        assert!(!infra.join("bonesinfra.whl").exists());
        assert!(infra.join("templates/shared/nginx/index.html.j2").is_file());
        assert!(!infra.join("framework/framework.ron").exists());
        assert!(!infra.join("templates/frameworks").exists());
    }
    Ok(())
}

#[test]
fn docker_materialization_removes_every_framework_path() -> Result<()> {
    let project = tempfile::tempdir()?;
    let runtime = Runtime { backend: RuntimeBackend::Docker, ..Runtime::default() };
    let templates = bonesinfra::materialize_project_artifacts(project.path(), &runtime)?;
    let infra = project.path().join("infra");

    assert_eq!(templates, infra.join("templates"));
    assert!(infra.join("templates/shared/nginx/index.html.j2").is_file());
    assert!(!infra.join("templates/frameworks").exists());
    Ok(())
}

#[test]
fn materialization_rejects_existing_custom_provisioning_without_changing_it() -> Result<()> {
    let project = tempfile::tempdir()?;
    let custom = project.path().join("infra/custom/runtime.py");
    fs::create_dir_all(custom.parent().ok_or_else(|| anyhow::anyhow!("custom runtime path has no parent"))?)?;
    fs::write(&custom, "project owned")?;

    let Err(error) = bonesinfra::materialize_project_artifacts(project.path(), &native_runtime("laravel")) else {
        return Err(anyhow::anyhow!("existing custom provisioning did not stop migration"));
    };

    assert!(error.to_string().contains("temporarily unsupported"));
    assert_eq!(fs::read_to_string(custom)?, "project owned");
    assert!(!project.path().join("infra/templates").exists());
    Ok(())
}

#[test]
fn rematerialization_does_not_create_framework_definition_files() -> Result<()> {
    let project = tempfile::tempdir()?;

    bonesinfra::materialize_project_artifacts(project.path(), &native_runtime("laravel"))?;
    let definition = project.path().join("infra/framework/framework.ron");
    assert!(!definition.exists());

    bonesinfra::materialize_project_artifacts(project.path(), &native_runtime("django"))?;
    assert!(!definition.exists());
    Ok(())
}

#[test]
fn template_materialization_does_not_resolve_framework_definitions() -> Result<()> {
    let project = tempfile::tempdir()?;
    bonesinfra::materialize_project_artifacts(project.path(), &native_runtime("unknown"))?;
    assert!(project.path().join("infra/templates/shared/nginx/index.html.j2").is_file());
    Ok(())
}

#[test]
fn materialization_removes_the_obsolete_framework_directory() -> Result<()> {
    let project = tempfile::tempdir()?;
    let obsolete = project.path().join("infra/.framework");
    fs::create_dir_all(&obsolete)?;
    fs::write(obsolete.join("stale.py"), "stale")?;

    bonesinfra::materialize_project_artifacts(project.path(), &native_runtime("custom"))?;

    assert!(!obsolete.exists());
    Ok(())
}

#[test]
fn materialization_removes_existing_project_wheels() -> Result<()> {
    let project = tempfile::tempdir()?;
    let wheel = project.path().join("infra/bonesinfra-0.5.0-py3-none-any.whl");
    fs::create_dir_all(wheel.parent().ok_or_else(|| anyhow::anyhow!("wheel has no parent"))?)?;
    fs::write(&wheel, "existing")?;

    bonesinfra::materialize_project_artifacts(project.path(), &native_runtime("custom"))?;

    assert!(!wheel.exists());
    Ok(())
}

fn native_runtime(framework: &str) -> Runtime {
    Runtime {
        template: if framework == "custom" { String::new() } else { framework.to_string() },
        ..Runtime::default()
    }
}
