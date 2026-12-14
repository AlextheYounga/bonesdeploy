use bonesdeploy_core::names;

use std::fs;

use anyhow::Result;
use bonesdeploy_core::config::{Bones, RuntimeBackend};
use bonesdeploy_core::framework::{Framework, Installer, RuntimeCapability, built_in};
use bonesinfra::frameworks;
use bonesinfra::provisioning::{ProvisioningPlan, prepare_runtime, prepare_site_setup};
use bonesinfra::{ProvisioningContext, ProvisioningRuntime, TemplateResolver};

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
fn provisions_unknown_static_framework_from_config_definition() -> Result<()> {
    let project = tempfile::tempdir()?;
    let definition = project.path().join("infra/framework/framework.ron");
    fs::create_dir_all(definition.parent().ok_or_else(|| anyhow::anyhow!("missing framework parent"))?)?;
    fs::write(
        &definition,
        r#"Framework(
    schema: 1,
    id: "acme",
    name: "Acme",
    variants: [(web_root: "public", web: Static)],
)"#,
    )?;
    let mut config = config("acme");
    config.framework = Some(Framework::from_ron(&fs::read_to_string(&definition)?)?);
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;

    let operations = names(&prepare_runtime(&context, &runtime, &TemplateResolver::new(project.path()))?);

    assert!(operations.iter().any(|name| name == "Deploy per-site static nginx config"));
    assert!(!operations.iter().any(|name| name.contains("placeholder server")));
    Ok(())
}

// doc: docs/specs/feature/extensible-framework-packages.md#prepares-an-unknown-framework-from-its-installed-definition
#[test]
fn provisions_unknown_service_framework_from_config_definition() -> Result<()> {
    let project = tempfile::tempdir()?;
    let definition = project.path().join("infra/framework/framework.ron");
    fs::create_dir_all(definition.parent().ok_or_else(|| anyhow::anyhow!("missing framework parent"))?)?;
    fs::write(
        &definition,
        r#"Framework(
    schema: 1,
    id: "acme-server",
    name: "Acme Server",
    defaults: (values: {"runtime_node": String("22.1.0")}),
    variants: [(
        web_root: "public",
        install: [Node(version: "runtime_node")],
        web: Proxy(service: "app", template: None),
        services: [(
            name: "app",
            label: "Acme app",
            command: (executable: "{node}", arguments: ["server.js"]),
            listener: Unix(name: "app.sock"),
            executable_paths: ["{node}"],
        ), (
            name: "worker",
            label: "Acme background worker",
            command: (executable: "{node}", arguments: ["worker.js"]),
            listener: None,
            executable_paths: ["{node}"],
        )],
    )],
)"#,
    )?;
    let mut config = config("acme-server");
    config.framework = Some(Framework::from_ron(&fs::read_to_string(&definition)?)?);
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;

    let operations = names(&prepare_runtime(&context, &runtime, &TemplateResolver::new(project.path()))?);

    assert!(operations.iter().any(|name| name == "Install managed node 22.1.0"));
    assert!(operations.iter().any(|name| name == "Validate managed node as runtime user"));
    assert!(operations.iter().any(|name| name == "Deploy app systemd service"));
    assert!(operations.iter().any(|name| name == "Deploy worker systemd service"));
    Ok(())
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
fn provisions_django_snapshots_from_the_framework_default() -> Result<()> {
    let project = tempfile::tempdir()?;
    let definition = project.path().join("infra/framework/framework.ron");
    fs::create_dir_all(definition.parent().ok_or_else(|| anyhow::anyhow!("missing framework parent"))?)?;
    fs::write(
        &definition,
        r#"Framework(
    schema: 1,
    id: "django",
    name: "Django",
    variants: [(
        web_root: "public",
        install: [Python],
        web: Proxy(service: "app", template: None),
        services: [(
            name: "app",
            label: "Acme app",
            command: (executable: "{python}"),
            listener: Unix(name: "app.sock"),
            executable_paths: ["{python}"],
        )],
    )],
)"#,
    )?;
    let mut config = config("django");
    config.framework = Some(Framework::from_ron(&fs::read_to_string(&definition)?)?);
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;

    let operations = names(&prepare_runtime(&context, &runtime, &TemplateResolver::new(project.path()))?);

    assert!(operations.iter().any(|name| name == "Install managed python 3.14.0"));
    Ok(())
}

#[test]
fn rejects_unversioned_python_without_a_declared_default() -> Result<()> {
    let project = tempfile::tempdir()?;
    let definition = project.path().join("infra/framework/framework.ron");
    fs::create_dir_all(definition.parent().ok_or_else(|| anyhow::anyhow!("missing framework parent"))?)?;
    fs::write(
        &definition,
        r#"Framework(
    schema: 1,
    id: "acme-python",
    name: "Acme Python",
    variants: [(
        web_root: "public",
        install: [Python],
        web: Proxy(service: "app", template: None),
        services: [(
            name: "app",
            label: "Acme app",
            command: (executable: "{python}"),
            listener: Unix(name: "app.sock"),
            executable_paths: ["{python}"],
        )],
    )],
)"#,
    )?;
    let mut config = config("acme-python");
    config.framework = Some(Framework::from_ron(&fs::read_to_string(&definition)?)?);
    let context = ProvisioningContext::from_bones(&config)?;

    let Err(error) = frameworks::plan(&context, project.path()) else {
        return Err(anyhow::anyhow!("unversioned Python without a declared default was accepted"));
    };

    let message = format!("{error:#}");
    assert!(message.contains("framework.settings.python_version"), "{message}");
    assert!(!message.contains("runtime.python_version"), "{message}");
    Ok(())
}

#[test]
fn rejects_php_versions_that_could_escape_the_managed_runtime() -> Result<()> {
    let project = tempfile::tempdir()?;
    let definition = project.path().join("infra/framework/framework.ron");
    fs::create_dir_all(definition.parent().ok_or_else(|| anyhow::anyhow!("missing framework parent"))?)?;
    fs::write(
        &definition,
        r#"Framework(
    schema: 1,
    id: "acme-php",
    name: "Acme PHP",
    defaults: (values: {"php_version": String("8.5; touch /tmp/pwned")}),
    variants: [(
        web_root: "public",
        install: [Php(version: "php_version", extensions: ["curl"], composer: false)],
        web: FastCgi(version: "php_version", template: None),
    )],
)"#,
    )?;
    let mut config = config("acme-php");
    config.framework = Some(Framework::from_ron(&fs::read_to_string(&definition)?)?);
    let context = ProvisioningContext::from_bones(&config)?;

    let Err(error) = frameworks::plan(&context, project.path()) else {
        return Err(anyhow::anyhow!("unsafe PHP version was accepted"));
    };

    assert!(format!("{error:#}").contains("numeric major.minor"));
    assert!(!project.path().join("pwned").exists());
    Ok(())
}

#[test]
fn php_framework_can_declare_extra_runtime_packages() -> Result<()> {
    let project = tempfile::tempdir()?;
    let definition = project.path().join("infra/framework/framework.ron");
    fs::create_dir_all(definition.parent().ok_or_else(|| anyhow::anyhow!("missing framework parent"))?)?;
    fs::write(
        &definition,
        r#"Framework(
    schema: 1,
    id: "acme-php",
    name: "Acme PHP",
    defaults: (values: {"php_version": String("8.5")}),
    variants: [(
        web_root: "public",
        install: [Php(version: "php_version", extensions: ["curl"], composer: false),
                  Apt(packages: ["libpq5"])],
        web: FastCgi(version: "php_version", template: None),
    )],
)"#,
    )?;
    let mut config = config("acme-php");
    config.framework = Some(Framework::from_ron(&fs::read_to_string(&definition)?)?);
    let context = ProvisioningContext::from_bones(&config)?;
    let frameworks::RuntimePlan::PhpFpm(plan) = frameworks::plan(&context, project.path())? else {
        return Err(anyhow::anyhow!("expected PHP-FPM plan"));
    };
    assert_eq!(plan.packages, ["libpq5"]);
    Ok(())
}

#[test]
fn laravel_provisions_the_native_storage_tree_in_the_shared_directory() -> Result<()> {
    let project = tempfile::tempdir()?;
    let config = config("laravel");
    let context = ProvisioningContext::from_bones(&config)?;
    let frameworks::RuntimePlan::PhpFpm(plan) = frameworks::plan(&context, project.path())? else {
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
        let plan = frameworks::plan(&context, project.path())?;
        let frameworks::RuntimePlan::Server(server) = plan else {
            return Err(anyhow::anyhow!("{framework} did not produce a server plan"));
        };
        assert_eq!(server.capabilities, expected, "{framework} AppArmor capabilities changed");
    }
    Ok(())
}

#[test]
fn nuxt_server_declares_shared_content_and_native_addon_capability() -> Result<()> {
    let project = tempfile::tempdir()?;
    let mut config = config("nuxt");
    config.runtime.extra.insert(names::IS_STATIC.to_owned(), serde_json::json!(false));
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let plan = frameworks::plan(&context, project.path())?;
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
