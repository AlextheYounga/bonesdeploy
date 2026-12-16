//! Built-in framework runtime plans: install ordering, representative
//! behavior, and the plan details products rely on.

use bonesdeploy_core::names;

use anyhow::Result;
use bonesdeploy_core::config::{Bones, RuntimeBackend};
use bonesdeploy_core::framework::{Installer, RuntimeCapability, built_in};
use bonesinfra::frameworks;
use bonesinfra::provisioning::{ProvisioningPlan, prepare_runtime, prepare_site_setup};
use bonesinfra::{ProvisioningContext, ProvisioningRuntime, TemplateResolver};

#[path = "runtime_plan/definition.rs"]
mod definition;

fn names(plan: &ProvisioningPlan) -> Vec<String> {
    plan.operation_names()
}

fn config(framework: &str) -> Bones {
    let mut config = Bones::for_site("atlas");
    config.host = "server.example.com".to_owned();
    config.runtime.template = framework.to_owned();
    config.framework = built_in::find(framework).ok().flatten();
    config
}

#[test]
fn framework_libraries_are_installed_before_the_managed_runtime_is_validated() -> Result<()> {
    let project = tempfile::tempdir()?;
    let mut config = config("rails");
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    if let Some(framework) = config.framework.as_mut() {
        framework.variants[0].install.push(Installer::Apt { packages: vec!["libpq5".into()] });
    }
    let context = ProvisioningContext::from_bones(&config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;
    let operations = names(&prepare_runtime(&context, &runtime, &TemplateResolver::new(project.path()))?);
    let libraries = operations.iter().position(|name| name == "Install framework apt packages");
    let ruby = operations.iter().position(|name| name.starts_with("Install managed ruby "));
    assert!(matches!((libraries, ruby), (Some(libraries), Some(ruby)) if libraries < ruby));
    Ok(())
}

#[test]
fn node_25_runtime_provisions_libatomic_before_installing_node() -> Result<()> {
    for (version, needs_atomic) in [("24.19.0", false), ("25.9.0", true), ("26.1.0-rc.1", true)] {
        let project = tempfile::tempdir()?;
        let mut config = config("sveltekit");
        config.runtime.node_version = version.into();
        bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
        let context = ProvisioningContext::from_bones(&config)?;
        let runtime = ProvisioningRuntime::new(&context.server)?;
        let operations = names(&prepare_runtime(&context, &runtime, &TemplateResolver::new(project.path()))?);
        let atomic = operations.iter().position(|name| name == "Install Node runtime library");
        let node = operations.iter().position(|name| name == &format!("Install managed node {version}"));
        assert_eq!(atomic.is_some(), needs_atomic);
        assert!(node.is_some(), "Node runtime installation missing");
        if let (Some(atomic), Some(node)) = (atomic, node) {
            assert!(atomic < node, "Node library must be installed first");
        }
    }
    Ok(())
}

#[test]
fn laravel_provisions_the_native_storage_tree_in_the_shared_directory() -> Result<()> {
    let config = config("laravel");
    let context = ProvisioningContext::from_bones(&config)?;
    let frameworks::RuntimePlan::PhpFpm(plan) = frameworks::plan(&context)? else {
        return Err(anyhow::anyhow!("expected Laravel PHP-FPM plan"));
    };

    for expected in [
        "storage",
        "storage/app/private",
        "storage/app/public",
        "storage/framework/cache/data",
        "storage/framework/sessions",
        "storage/framework/views",
        "storage/logs",
        "cache",
        "uploads",
    ] {
        assert!(plan.shared_directories.iter().any(|path| path == expected), "missing shared {expected}");
    }
    Ok(())
}

// doc: docs/specs/feature/extensible-framework-packages.md#preserves-representative-built-in-behavior
#[test]
fn preserves_representative_built_in_runtime_behavior() -> Result<()> {
    let mut missing_operations = Vec::new();
    let mut incomplete_plans = Vec::new();
    for (framework, expected) in [
        ("angular", "Deploy per-site static nginx config"),
        ("vue", "Deploy per-site static nginx config"),
        ("django", "Deploy gunicorn systemd service"),
        ("hono", "Deploy hono systemd service"),
        ("laravel", "Deploy worker systemd service"),
        ("rails", "Deploy puma systemd service"),
        ("sveltekit", "Deploy sveltekit systemd service"),
    ] {
        let project = tempfile::tempdir()?;
        let config = config(framework);
        bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
        let context = ProvisioningContext::from_bones(&config)?;
        let runtime = ProvisioningRuntime::new(&context.server)?;
        let operations = names(&prepare_runtime(&context, &runtime, &TemplateResolver::new(project.path()))?);
        if !operations.iter().any(|name| name == expected) {
            missing_operations.push(format!("{framework}: {expected}"));
        }
        if operations.last().map(String::as_str) != Some(names::ETCKEEPER_RECORD_OPERATION) {
            incomplete_plans.push(framework);
        }
    }
    assert!(missing_operations.is_empty(), "missing operations: {missing_operations:?}");
    assert!(incomplete_plans.is_empty(), "plans did not record etckeeper last: {incomplete_plans:?}");
    Ok(())
}

#[test]
fn declares_only_the_app_armor_access_required_by_django_and_sveltekit() -> Result<()> {
    for (framework, expected) in [
        ("django", vec![RuntimeCapability::Python, RuntimeCapability::SharedLibraries]),
        ("sveltekit", vec![RuntimeCapability::SharedEnvironment]),
    ] {
        let project = tempfile::tempdir()?;
        let config = config(framework);
        bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
        let context = ProvisioningContext::from_bones(&config)?;
        let plan = frameworks::plan(&context)?;
        let frameworks::RuntimePlan::Server(server) = plan else {
            return Err(anyhow::anyhow!("{framework} did not produce a server plan"));
        };
        assert_eq!(server.capabilities, expected, "{framework} AppArmor capabilities changed");
    }
    Ok(())
}

#[test]
fn nuxt_server_declares_shared_content_and_native_addon_capability() -> Result<()> {
    let mut config = config("nuxt");
    config.runtime.extra.insert(names::IS_STATIC.to_owned(), serde_json::json!(false));
    let context = ProvisioningContext::from_bones(&config)?;
    let plan = frameworks::plan(&context)?;
    let frameworks::RuntimePlan::Server(server) = plan else {
        return Err(anyhow::anyhow!("Nuxt server mode did not produce a server plan"));
    };
    assert_eq!(server.shared_directories, ["content"]);
    assert_eq!(server.writable_paths, ["/srv/sites/atlas/shared/content"]);
    assert_eq!(server.capabilities, [RuntimeCapability::NodeNativeAddons]);
    Ok(())
}

// doc: docs/specs/feature/extensible-framework-packages.md#preserves-representative-built-in-behavior
#[test]
fn selects_next_and_nuxt_static_or_server_plans_from_typed_config() -> Result<()> {
    let mut wrong_modes = Vec::new();
    for framework in ["next", "nuxt"] {
        for is_static in [true, false] {
            let project = tempfile::tempdir()?;
            let mut config = config(framework);
            config.runtime.extra.insert(names::IS_STATIC.to_owned(), serde_json::json!(is_static));
            bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
            let context = ProvisioningContext::from_bones(&config)?;
            let runtime = ProvisioningRuntime::new(&context.server)?;
            let operations = names(&prepare_runtime(&context, &runtime, &TemplateResolver::new(project.path()))?);
            if operations.iter().any(|name| name == "Deploy per-site static nginx config") != is_static {
                wrong_modes.push(format!("{framework} static={is_static}"));
            }
        }
    }
    assert!(wrong_modes.is_empty(), "wrong runtime modes: {wrong_modes:?}");
    Ok(())
}

// doc: docs/specs/feature/extensible-framework-packages.md#uses-one-generic-placeholder-for-dynamic-frameworks
#[test]
fn uses_generic_placeholder_without_framework_placeholder_processes() -> Result<()> {
    let mut missing_markers = Vec::new();
    let mut framework_placeholders = Vec::new();
    for framework in ["django", "next", "nuxt", "rails", "sveltekit", "laravel"] {
        let project = tempfile::tempdir()?;
        let mut config = config(framework);
        if matches!(framework, "next" | "nuxt") {
            config.runtime.extra.insert(names::IS_STATIC.to_owned(), serde_json::json!(false));
        }
        bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
        let context = ProvisioningContext::from_bones(&config)?;
        let runtime = ProvisioningRuntime::new(&context.server)?;
        let templates = TemplateResolver::new(project.path());
        let site = names(&prepare_site_setup(&context, &runtime, &templates)?);
        let native = names(&prepare_runtime(&context, &runtime, &templates)?);

        if !site.iter().any(|name| name == "Mark generic placeholder release") {
            missing_markers.push(framework);
        }
        if native.iter().any(|name| name.to_ascii_lowercase().contains("placeholder")) {
            framework_placeholders.push(framework);
        }
    }
    assert!(missing_markers.is_empty(), "missing generic marker: {missing_markers:?}");
    assert!(framework_placeholders.is_empty(), "framework placeholders remain: {framework_placeholders:?}");
    Ok(())
}

#[test]
fn compose_runtime_installs_docker_and_managed_ingress() -> Result<()> {
    let project = tempfile::tempdir()?;
    let mut config = config("");
    config.runtime.backend = RuntimeBackend::Docker;
    config.runtime.compose_port = Some(8080);
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;
    let operations = names(&prepare_runtime(&context, &runtime, &TemplateResolver::new(project.path()))?);

    assert!(operations.iter().any(|name| name == "Install Docker Engine and Compose plugin"));
    assert!(operations.iter().any(|name| name == "Deploy Compose runtime service"));
    assert!(operations.iter().any(|name| name == "Deploy per-site app nginx config"));
    Ok(())
}

#[test]
fn a_static_framework_plan_has_no_application_to_hide_during_a_switch() -> Result<()> {
    let context = ProvisioningContext::from_bones(&config("angular"))?;

    assert!(!frameworks::serves_application(&context)?);
    Ok(())
}

#[test]
fn an_application_framework_plan_is_hidden_behind_the_maintenance_page() -> Result<()> {
    let context = ProvisioningContext::from_bones(&config("laravel"))?;

    assert!(frameworks::serves_application(&context)?);
    Ok(())
}

#[test]
fn a_compose_backend_serves_an_application_even_when_its_framework_is_static() -> Result<()> {
    let mut config = config("angular");
    config.runtime.backend = RuntimeBackend::Docker;
    let context = ProvisioningContext::from_bones(&config)?;

    assert!(frameworks::serves_application(&context)?);
    Ok(())
}
