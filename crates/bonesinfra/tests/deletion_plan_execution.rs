mod common;

use std::sync::Arc;

use anyhow::Result;
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::paths;
use bonesinfra::manifest::DeletionPlan;
use bonesinfra::provisioning::{ProvisioningPlan, prepare_site_delete};
use bonesinfra::{ProvisioningContext, ProvisioningRuntime};
use rustinfra::api::Inventory;
use rustinfra::connectors::Connector;
use rustinfra::operations::{DeployRuntime, NullReporter, PreparedDeploy};

use common::{RecordingConnector, run_plan};

fn names(deploy: &PreparedDeploy) -> Vec<String> {
    deploy
        .plan()
        .operations
        .iter()
        .filter_map(|operation| deploy.operation(&operation.id))
        .map(|operation| operation.display_name().to_owned())
        .collect()
}

fn config(domain: &str) -> Bones {
    let mut config = Bones::for_site("atlas");
    config.host = "server.example.com".to_owned();
    config.domain = domain.to_owned();
    config.runtime.template = "laravel".to_owned();
    config
}

#[test]
fn deletion_stops_services_before_removing_deepest_artifacts() -> Result<()> {
    let config = config("");
    let context = ProvisioningContext::from_bones(&config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;
    let project = tempfile::tempdir()?;
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let plan = DeletionPlan::resolve(&context, project.path())?;
    let deploy = prepare_site_delete(&runtime, &context, &plan)?;
    let names = names(&deploy);

    let first_remove = names
        .iter()
        .position(|name| name.starts_with("Remove "))
        .ok_or_else(|| anyhow::anyhow!("deletion plan did not contain removal operations"))?;
    assert!(names[..first_remove].iter().all(|name| name.starts_with("Stop and disable ")));
    assert!(names.iter().any(|name| name == "Reload systemd after Quick Tunnel removal"));
    assert_eq!(names.last().map(String::as_str), Some("Reload nginx after Quick Tunnel removal"));
    assert!(!names.iter().any(|name| name.contains("certificate lineage")));
    Ok(())
}

#[test]
fn deletion_does_not_declare_individual_certbot_files_and_runs_lineage_cleanup_last() -> Result<()> {
    let config = config("app.example.com");
    let context = ProvisioningContext::from_bones(&config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;
    let project = tempfile::tempdir()?;
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let plan = DeletionPlan::resolve(&context, project.path())?;
    assert!(
        !plan.artifacts.iter().any(|artifact| artifact.path.starts_with(paths::ETC_LETSENCRYPT_LIVE)),
        "{:?}",
        plan.artifacts
    );

    let deploy = prepare_site_delete(&runtime, &context, &plan)?;
    let names = names(&deploy);
    let ingress = names.iter().position(|name| name == "Reload nginx after Quick Tunnel removal");
    let lineage = names.iter().position(|name| name == "Remove exclusively owned certificate lineage");
    assert!(matches!((ingress, lineage), (Some(ingress), Some(lineage)) if ingress < lineage));
    assert_eq!(names.last().map(String::as_str), Some("Remove exclusively owned certificate lineage"));
    Ok(())
}

async fn run_deletion(sans: &str, nginx_reference: &str) -> Result<Vec<String>> {
    let config = config("app.example.com");
    let context = ProvisioningContext::from_bones(&config)?;
    let runtime = ProvisioningRuntime::new(&context.server)?;
    let project = tempfile::tempdir()?;
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let plan = DeletionPlan::resolve(&context, project.path())?;
    let deploy = prepare_site_delete(&runtime, &context, &plan)?;

    let connector = Arc::new(RecordingConnector::default());
    {
        let mut responses = connector.responses.lock().unwrap_or_else(|e| e.into_inner());
        responses.extend([
            ("-maxdepth 1".to_owned(), "app.example.com".to_owned()),
            ("cert_pub=".to_owned(), "yes".to_owned()),
            ("subjectAltName".to_owned(), format!("X509v3 Subject Alternative Name:\n    {sans}")),
            ("authenticator[[:space:]]*=[[:space:]]*webroot".to_owned(), "authenticator = webroot".to_owned()),
            (
                "webroot_path[[:space:]]*=[[:space:]]*/var/www/atlas".to_owned(),
                "webroot_path = /var/www/atlas,".to_owned(),
            ),
            (
                r"app\.example\.com[[:space:]]*=[[:space:]]*/var/www/atlas".to_owned(),
                "app.example.com = /var/www/atlas".to_owned(),
            ),
            ("grep -R -q -F".to_owned(), nginx_reference.to_owned()),
            ("grep -R -l -F".to_owned(), "clear".to_owned()),
            ("readlink -f".to_owned(), "safe".to_owned()),
            ("command -v certbot".to_owned(), "/usr/bin/certbot".to_owned()),
        ]);
    }
    let selected: Arc<dyn Connector> = connector.clone();
    let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect())
        .with_reporter(Arc::new(NullReporter));
    let plan = ProvisioningPlan::single("delete", deploy);
    run_plan(&plan, &runtime, &runtime_inventory(&context)?).await?;

    let commands = connector.commands.lock().unwrap_or_else(|e| e.into_inner()).clone();
    Ok(commands)
}

#[tokio::test]
async fn deletion_uses_certbot_to_remove_only_an_exclusive_site_owned_lineage() -> Result<()> {
    let commands = run_deletion("DNS:app.example.com", "clear").await?;
    assert!(
        commands.iter().any(|command| command == "certbot delete --non-interactive --cert-name app.example.com"),
        "{commands:?}"
    );
    assert!(!commands.iter().any(|command| command.starts_with("rm -f -- '/etc/letsencrypt/live/")), "{commands:?}");
    Ok(())
}

#[tokio::test]
async fn deletion_preserves_a_shared_multi_domain_lineage() -> Result<()> {
    let commands = run_deletion("DNS:app.example.com, DNS:www.example.com", "clear").await?;
    assert!(
        !commands.iter().any(|command| command.contains("certbot delete")),
        "a shared certificate must not be removed for one site: {commands:?}"
    );
    Ok(())
}

#[tokio::test]
async fn deletion_preserves_a_lineage_still_referenced_by_nginx() -> Result<()> {
    let commands = run_deletion("DNS:app.example.com", "referenced").await?;
    assert!(
        !commands.iter().any(|command| command.contains("certbot delete")),
        "a certificate still referenced by Nginx must be preserved: {commands:?}"
    );
    Ok(())
}

fn runtime_inventory(context: &ProvisioningContext) -> Result<Inventory> {
    Ok(ProvisioningRuntime::new(&context.server)?.inventory().clone())
}
