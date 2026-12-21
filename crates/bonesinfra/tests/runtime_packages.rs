use std::sync::Arc;

use anyhow::Result;
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::framework::{Installer, built_in};
use bonesinfra::frameworks::{self, RuntimePlan};
use bonesinfra::provisioning::prepare_runtime;
use bonesinfra::{ProvisioningContext, ProvisioningRuntime, TemplateResolver};
use rustinfra::connectors::Connector;
use rustinfra::operations::{DeployRuntime, NullReporter};

mod common;

use common::{RecordingConnector, run_plan};

// Verifies that Laravel provisioning installs PHP-FPM and framework-declared libraries while keeping Composer and
// PHP's generic metapackage off the server. The executed command log protects runtime hosts from missing dependencies,
// unnecessary build tooling, and package conflicts. Common PHP extensions must reach the actual
// provisioning commands so projects retain the runtime capabilities of earlier Laravel defaults.
#[tokio::test]
async fn laravel_provisioning_installs_php_without_server_composer() -> Result<()> {
    let project = tempfile::tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.host = "server.example.com".into();
    config.runtime.template = "laravel".into();
    config.framework = built_in::find("laravel")?;
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    if let Some(framework) = config.framework.as_mut() {
        framework.variants[0].install.push(Installer::Apt { packages: vec!["libpq5".into()] });
    }
    let context = ProvisioningContext::from_bones(&config)?;
    let provisioning = ProvisioningRuntime::new(&context.server)?;
    let plan = prepare_runtime(&context, &provisioning, &TemplateResolver::new(project.path()))?;
    let connector = Arc::new(RecordingConnector::default());
    let selected: Arc<dyn Connector> = connector.clone();
    let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect())
        .with_reporter(Arc::new(NullReporter));

    run_plan(&plan, &runtime, provisioning.inventory()).await?;

    let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    assert!(commands.iter().any(|command| command.contains("php8.5-fpm")), "PHP-FPM must still be installed");
    for extension in ["bcmath", "curl", "gd", "intl", "mbstring", "mysql", "sqlite3", "xml", "zip"] {
        let package = format!("php8.5-{extension}");
        assert!(commands.iter().any(|command| command.contains(&package)), "runtime missing {package}");
    }
    assert!(commands.iter().any(|command| command.contains("libpq5")), "declared PHP runtime library omitted");
    assert!(!commands.iter().any(|command| command.contains("composer")), "Composer belongs in the build container");
    assert!(
        !commands.iter().flat_map(|command| command.split_whitespace()).any(|word| word.trim_matches('\'') == "php8.5"),
        "PHP's generic metapackage must not be installed alongside CLI and FPM"
    );
    Ok(())
}

// Exercises SvelteKit, Django, and Rails provisioning to ensure shared runtime setup does not install unused
// database or compression libraries, while an explicitly declared PostgreSQL library is retained. The executed
// command log guards against missing application dependencies and reintroduction of a broad package bundle.
#[tokio::test]
async fn runtime_provisioning_installs_only_libraries_the_app_declares() -> Result<()> {
    for (framework, postgres, absent) in [
        ("sveltekit", false, vec!["libffi8", "libyaml-0-2", "libsqlite3-0", "libpq5", "libmariadb3"]),
        ("django", false, vec!["libffi8", "libyaml-0-2", "libsqlite3-0", "libpq5", "libmariadb3"]),
        ("django", true, vec!["libffi8", "libyaml-0-2", "libsqlite3-0", "libmariadb3"]),
        ("rails", false, vec!["libffi8", "libyaml-0-2", "libsqlite3-0", "libpq5", "libmariadb3"]),
    ] {
        let project = tempfile::tempdir()?;
        let mut config = Bones::for_site("atlas");
        config.host = "server.example.com".into();
        config.runtime.template = framework.into();
        config.framework = built_in::find(framework)?;
        bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
        if postgres {
            if let Some(framework) = config.framework.as_mut() {
                framework.variants[0].install.push(Installer::Apt { packages: vec!["libpq5".into()] });
            }
        }
        let context = ProvisioningContext::from_bones(&config)?;
        let provisioning = ProvisioningRuntime::new(&context.server)?;
        let plan = prepare_runtime(&context, &provisioning, &TemplateResolver::new(project.path()))?;
        let connector = Arc::new(RecordingConnector::default());
        let selected: Arc<dyn Connector> = connector.clone();
        let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect())
            .with_reporter(Arc::new(NullReporter));
        run_plan(&plan, &runtime, provisioning.inventory()).await?;
        let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
        if postgres {
            assert!(commands.iter().any(|command| command.contains("libpq5")), "declared library omitted");
        }
        for package in absent {
            assert!(!commands.iter().any(|command| command.contains(package)), "{framework} installed {package}");
        }
    }
    Ok(())
}

// Checks the generated Rails service command for `BUNDLE_WITHOUT='development:test'` so production Puma cannot load
// development or test bundle groups. The plan-level assertion protects runtime isolation and startup behavior if
// Bundler environment generation changes.
#[test]
fn rails_service_keeps_excluded_bundler_groups_out_of_runtime_resolution() -> Result<()> {
    let project = tempfile::tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.host = "server.example.com".into();
    config.runtime.template = "rails".into();
    config.framework = built_in::find("rails")?;
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let RuntimePlan::Server(plan) = frameworks::plan(&context)? else {
        return Err(anyhow::anyhow!("Rails must provision a service runtime"));
    };
    assert!(
        plan.command.contains("BUNDLE_WITHOUT='development:test'"),
        "Puma must exclude development and test bundles at runtime: {}",
        plan.command
    );
    Ok(())
}
