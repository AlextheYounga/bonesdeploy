//! Runtime plans for frameworks driven by an installed or project-provided
//! definition, where the definition alone determines what is provisioned.

use std::fs;

use anyhow::Result;
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::framework::Framework;
use bonesinfra::frameworks;
use bonesinfra::provisioning::prepare_runtime;
use bonesinfra::{ProvisioningContext, ProvisioningRuntime, TemplateResolver};

use super::{config, names};

fn definition_for(project: &tempfile::TempDir, framework: &str, source: &str) -> Result<Bones> {
    let definition = project.path().join("infra/framework/framework.ron");
    fs::create_dir_all(definition.parent().ok_or_else(|| anyhow::anyhow!("missing framework parent"))?)?;
    fs::write(&definition, source)?;
    let mut config = config(framework);
    config.framework = Some(Framework::from_ron(&fs::read_to_string(&definition)?)?);
    Ok(config)
}

// Verifies that a project-supplied definition for an unknown static framework produces its per-site nginx configuration
// without a placeholder server. The prepared operation names establish that the declared static variant, rather than a
// built-in fallback, drives custom framework provisioning.
#[test]
fn provisions_unknown_static_framework_from_config_definition() -> Result<()> {
    let project = tempfile::tempdir()?;
    let config = definition_for(
        &project,
        "acme",
        r#"Framework(
    schema: 1,
    id: "acme",
    name: "Acme",
    variants: [(web_root: "public", web: Static)],
)"#,
    )?;
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;

    let operations = names(&prepare_runtime(&context, &runtime, &TemplateResolver::new(project.path()))?);

    assert!(operations.iter().any(|name| name == "Deploy per-site static nginx config"));
    assert!(!operations.iter().any(|name| name.contains("placeholder server")));
    Ok(())
}

// Verifies that an unknown service framework's installed definition provisions its managed Node version, validates
// it as the runtime user, and creates both app and worker systemd services. These operations protect custom
// multi-service deployments from falling back to incomplete or generic runtime setup.
// doc: docs/specs/feature/extensible-framework-packages.md#prepares-an-unknown-framework-from-its-installed-definition
#[test]
fn provisions_unknown_service_framework_from_config_definition() -> Result<()> {
    let project = tempfile::tempdir()?;
    let config = definition_for(
        &project,
        "acme-server",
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

// Checks that a framework definition using an unversioned Python installer inherits Django's declared snapshot default
// and therefore installs managed Python 3.14.0. The exact operation name protects reproducible framework provisioning
// when snapshot defaults evolve.
#[test]
fn provisions_django_snapshots_from_the_framework_default() -> Result<()> {
    let project = tempfile::tempdir()?;
    let config = definition_for(
        &project,
        "django",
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
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;

    let operations = names(&prepare_runtime(&context, &runtime, &TemplateResolver::new(project.path()))?);

    assert!(operations.iter().any(|name| name == "Install managed python 3.14.0"));
    Ok(())
}

// Ensures planning rejects an unversioned Python installer for a custom framework that declares no default, rather
// than silently choosing a runtime. The error assertions require guidance to `framework.settings.python_version` and
// reject the obsolete `runtime.python_version` setting, protecting deterministic provisioning and actionable errors.
#[test]
fn rejects_unversioned_python_without_a_declared_default() -> Result<()> {
    let project = tempfile::tempdir()?;
    let config = definition_for(
        &project,
        "acme-python",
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
    let context = ProvisioningContext::from_bones(&config)?;

    let Err(error) = frameworks::plan(&context) else {
        return Err(anyhow::anyhow!("unversioned Python without a declared default was accepted"));
    };

    let message = format!("{error:#}");
    assert!(message.contains("framework.settings.python_version"), "{message}");
    assert!(!message.contains("runtime.python_version"), "{message}");
    Ok(())
}

// Verifies that planning rejects a PHP version containing shell syntax instead of accepting it into managed runtime
// commands. The required numeric major.minor diagnostic shows the unsafe default is stopped during planning, protecting
// server command construction from shell injection.
#[test]
fn rejects_php_versions_that_could_escape_the_managed_runtime() -> Result<()> {
    let project = tempfile::tempdir()?;
    let config = definition_for(
        &project,
        "acme-php",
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
    let context = ProvisioningContext::from_bones(&config)?;

    let Err(error) = frameworks::plan(&context) else {
        return Err(anyhow::anyhow!("unsafe PHP version was accepted"));
    };

    assert!(format!("{error:#}").contains("numeric major.minor"));
    assert!(!project.path().join("pwned").exists());
    Ok(())
}

// Checks that a custom PHP framework's `Apt` installer declarations are carried into the PHP-FPM runtime plan alongside
// its managed PHP configuration. The exact package-list assertion protects application-required native libraries from
// being dropped when extensible framework definitions are planned.
#[test]
fn php_framework_can_declare_extra_runtime_packages() -> Result<()> {
    let project = tempfile::tempdir()?;
    let config = definition_for(
        &project,
        "acme-php",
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
    let context = ProvisioningContext::from_bones(&config)?;
    let frameworks::RuntimePlan::PhpFpm(plan) = frameworks::plan(&context)? else {
        return Err(anyhow::anyhow!("expected PHP-FPM plan"));
    };
    assert_eq!(plan.packages, ["libpq5"]);
    Ok(())
}
