use std::fs;

use anyhow::Result;
use bonesdeploy_core::config::{Runtime, RuntimeBackend};
use bonesdeploy_core::paths;

const FRAMEWORKS: &[&str] = &["angular", "django", "laravel", "next", "nuxt", "rails", "sveltekit", "vue"];

#[test]
fn rematerialization_refreshes_managed_runtime_policy_templates() -> Result<()> {
    let project = tempfile::tempdir()?;
    let templates = project.path().join(paths::LOCAL_INFRA_TEMPLATES_DIR);
    for relative in [paths::TEMPLATE_APPARMOR_APP, paths::TEMPLATE_SYSTEMD_APP] {
        let template = templates.join(relative);
        fs::create_dir_all(template.parent().ok_or_else(|| anyhow::anyhow!("missing template parent"))?)?;
        fs::write(template, "old policy")?;
    }

    bonesinfra::materialize_project_artifacts(project.path(), &native_runtime("nuxt"))?;

    let profile = fs::read_to_string(templates.join(paths::TEMPLATE_APPARMOR_APP))?;
    assert!(profile.contains("{{ apparmor_network }}"));
    assert!(profile.contains("apparmor_node_native_addons"));
    let service = fs::read_to_string(templates.join(paths::TEMPLATE_SYSTEMD_APP))?;
    assert!(service.contains("runtime_address_families"));
    assert!(service.contains("AF_UNIX AF_INET AF_INET6"));
    Ok(())
}

#[test]
fn native_materialization_does_not_install_a_framework_definition() -> Result<()> {
    for framework in FRAMEWORKS {
        let project = tempfile::tempdir()?;
        let templates = bonesinfra::materialize_project_artifacts(project.path(), &native_runtime(framework))?;
        let infra = project.path().join("infra");

        assert_eq!(templates, infra.join("templates"));
        assert!(infra.join("templates/nginx/index.html.j2").is_file());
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
    assert!(infra.join("templates/nginx/index.html.j2").is_file());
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
    assert!(!project.path().join(paths::LOCAL_INFRA_TEMPLATES_DIR).exists());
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
    assert!(project.path().join("infra/templates/nginx/index.html.j2").is_file());
    Ok(())
}

fn native_runtime(framework: &str) -> Runtime {
    Runtime {
        template: if framework == "custom" { String::new() } else { framework.to_string() },
        ..Runtime::default()
    }
}
