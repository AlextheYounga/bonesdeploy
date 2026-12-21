use std::fs;

use anyhow::Result;
use bonesdeploy_core::config::{Runtime, RuntimeBackend};
use bonesdeploy_core::paths;

const FRAMEWORKS: &[&str] = &["angular", "django", "hono", "laravel", "next", "nuxt", "rails", "sveltekit", "vue"];

// Rematerializing a project over old managed AppArmor and systemd templates must refresh them with current network and native-addon policy placeholders, then reflect a subsequent Nuxt runtime without creating a framework definition snapshot. The rendered file assertions protect existing projects from stale security policy while keeping framework resolution out of artifact materialization.
#[test]
fn rematerialization_refreshes_managed_runtime_policy_templates() -> Result<()> {
    let project = tempfile::tempdir()?;
    let templates = project.path().join(paths::LOCAL_INFRA_TEMPLATES_DIR);
    for relative in [paths::TEMPLATE_APPARMOR_APP, paths::TEMPLATE_SYSTEMD_APP] {
        let template = templates.join(relative);
        fs::create_dir_all(template.parent().ok_or_else(|| anyhow::anyhow!("missing template parent"))?)?;
        fs::write(template, "old policy")?;
    }

    bonesinfra::materialize_project_artifacts(project.path(), &native_runtime("laravel"))?;
    bonesinfra::materialize_project_artifacts(project.path(), &native_runtime("nuxt"))?;

    let profile = fs::read_to_string(templates.join(paths::TEMPLATE_APPARMOR_APP))?;
    assert!(profile.contains("{{ apparmor_network }}"));
    assert!(profile.contains("apparmor_node_native_addons"));
    let service = fs::read_to_string(templates.join(paths::TEMPLATE_SYSTEMD_APP))?;
    assert!(service.contains("runtime_address_families"));
    assert!(service.contains("AF_UNIX AF_INET AF_INET6"));
    assert!(!project.path().join("infra/framework/framework.ron").exists());
    Ok(())
}

// Materialization must provide the managed nginx template directory for every built-in, custom, and unknown native framework without resolving framework definitions or leaving legacy framework snapshots. The per-framework path and file assertions protect project scaffolding from depending on framework lookup and from resurrecting obsolete template layouts.
#[test]
fn materialization_provides_managed_templates_without_resolving_framework_definitions() -> Result<()> {
    for framework in FRAMEWORKS.iter().copied().chain(["custom", "unknown"]) {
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

// Docker materialization must remove legacy `infra/templates/frameworks` content while still supplying the current managed nginx template path. The filesystem assertions protect Docker projects from stale framework snapshots being consumed after migration to the newer artifact layout.
#[test]
fn docker_materialization_removes_legacy_framework_template_paths() -> Result<()> {
    let project = tempfile::tempdir()?;
    let legacy_frameworks = project.path().join("infra/templates/frameworks/legacy");
    fs::create_dir_all(&legacy_frameworks)?;
    fs::write(legacy_frameworks.join("framework.ron"), "legacy framework snapshot")?;
    let runtime = Runtime { backend: RuntimeBackend::Docker, ..Runtime::default() };

    let templates = bonesinfra::materialize_project_artifacts(project.path(), &runtime)?;
    let infra = project.path().join("infra");

    assert_eq!(templates, infra.join("templates"));
    assert!(infra.join("templates/nginx/index.html.j2").is_file());
    assert!(!infra.join("templates/frameworks").exists());
    Ok(())
}

// If a project already has custom provisioning, materialization must fail before creating managed templates or altering the custom runtime. The error, unchanged file contents, and absent template directory protect project-owned provisioning from partial migration or silent overwrite.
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

fn native_runtime(framework: &str) -> Runtime {
    Runtime {
        template: if framework == "custom" { String::new() } else { framework.to_string() },
        ..Runtime::default()
    }
}
