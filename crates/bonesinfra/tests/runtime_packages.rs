use std::fs;
use std::sync::Arc;

use anyhow::Result;
use bonesdeploy_core::config::Bones;
use bonesinfra::frameworks::{self, RuntimePlan};
use bonesinfra::provisioning::prepare_runtime;
use bonesinfra::{ProvisioningContext, ProvisioningRuntime, TemplateResolver};
use rustinfra::api::{Config, State};
use rustinfra::connectors::Connector;
use rustinfra::operations::{DeployRuntime, ExecutionStrategy, NullReporter};

mod common;

use common::RecordingConnector;

#[tokio::test]
async fn laravel_provisioning_installs_php_without_server_composer() -> Result<()> {
    let project = tempfile::tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.host = "server.example.com".into();
    config.runtime.template = "laravel".into();
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let definition = project.path().join("infra/framework/framework.ron");
    let source = fs::read_to_string(&definition)?;
    fs::write(&definition, source.replacen("        )],", "        ), Apt(packages: [\"libpq5\"])],", 1))?;
    let context = ProvisioningContext::from_bones(&config)?;
    let provisioning = ProvisioningRuntime::new(&context.server)?;
    let deploy = prepare_runtime(&context, &provisioning, &TemplateResolver::new(project.path()))?;
    let connector = Arc::new(RecordingConnector::default());
    let selected: Arc<dyn Connector> = connector.clone();
    let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect())
        .with_reporter(Arc::new(NullReporter));
    let mut state = State::new(provisioning.inventory().clone(), Config::default());

    runtime.execute(&mut state, &deploy, ExecutionStrategy::Lockstep).await?;

    let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    assert!(commands.iter().any(|command| command.contains("php8.5-fpm")), "PHP-FPM must still be installed");
    assert!(commands.iter().any(|command| command.contains("libpq5")), "declared PHP runtime library omitted");
    assert!(!commands.iter().any(|command| command.contains("composer")), "Composer belongs in the build container");
    assert!(
        !commands.iter().flat_map(|command| command.split_whitespace()).any(|word| word.trim_matches('\'') == "php8.5"),
        "PHP's generic metapackage must not be installed alongside CLI and FPM"
    );
    Ok(())
}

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
        bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
        let definition = project.path().join("infra/framework/framework.ron");
        if postgres {
            let source = fs::read_to_string(&definition)?;
            fs::write(
                &definition,
                source.replace(
                    "PythonVersion(version: \"python_version\")",
                    "PythonVersion(version: \"python_version\"), Apt(packages: [\"libpq5\"])",
                ),
            )?;
        }
        let context = ProvisioningContext::from_bones(&config)?;
        let provisioning = ProvisioningRuntime::new(&context.server)?;
        let deploy = prepare_runtime(&context, &provisioning, &TemplateResolver::new(project.path()))?;
        let connector = Arc::new(RecordingConnector::default());
        let selected: Arc<dyn Connector> = connector.clone();
        let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect())
            .with_reporter(Arc::new(NullReporter));
        let mut state = State::new(provisioning.inventory().clone(), Config::default());
        runtime.execute(&mut state, &deploy, ExecutionStrategy::Lockstep).await?;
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

#[test]
fn rails_service_keeps_excluded_bundler_groups_out_of_runtime_resolution() -> Result<()> {
    let project = tempfile::tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.host = "server.example.com".into();
    config.runtime.template = "rails".into();
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let RuntimePlan::Server(plan) = frameworks::plan(&context, project.path())? else {
        return Err(anyhow::anyhow!("Rails must provision a service runtime"));
    };
    assert!(
        plan.command.contains("BUNDLE_WITHOUT=development:test"),
        "Puma must exclude development and test bundles at runtime: {}",
        plan.command
    );
    Ok(())
}
