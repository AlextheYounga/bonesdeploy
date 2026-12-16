mod common;

use std::fs;
use std::process::Command;
use std::sync::Arc;

use anyhow::{Result, ensure};
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::names;
use bonesinfra::provisioning::{
    ProvisioningPlan, SslSelection, allocate_lineage_name, lineage_check_command, prepare_ssl,
};
use bonesinfra::{ProvisioningContext, ProvisioningRuntime, TemplateResolver};
use rustinfra::connectors::Connector;
use rustinfra::operations::{DeployRuntime, NullReporter};

use common::{RecordingConnector, run_plan};

fn prepare_project(domain: &str) -> Result<(tempfile::TempDir, Bones)> {
    let project = tempfile::tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.host = "server.example.com".to_owned();
    config.domain = domain.to_owned();
    config.email = "ops@example.com".to_owned();
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    fs::write(
        project.path().join("infra/templates").join(names::ROUTER_TEMPLATE),
        "{% if nginx_ssl_enabled %}tls{% else %}http{% endif %} {{ nginx_ssl_certificate_path }}\n",
    )?;
    Ok((project, config))
}

async fn run_ssl(
    project: &tempfile::TempDir,
    config: &Bones,
    connector: Arc<RecordingConnector>,
    selection: &SslSelection,
) -> Result<()> {
    let context = ProvisioningContext::from_bones(config)?;
    let provisioning = ProvisioningRuntime::new(&context.server)?;
    let deploy = prepare_ssl(&context, &provisioning, &TemplateResolver::new(project.path()), selection)?;
    let plan = ProvisioningPlan::single("ssl", deploy);
    let selected: Arc<dyn Connector> = connector;
    let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect())
        .with_reporter(Arc::new(NullReporter));
    run_plan(&plan, &runtime, provisioning.inventory()).await?;
    Ok(())
}

#[tokio::test]
async fn existing_suffixed_lineage_keeps_tls_and_is_not_reissued() -> Result<()> {
    let (project, config) = prepare_project("app.example.com")?;
    let connector = Arc::new(RecordingConnector::default());

    run_ssl(&project, &config, Arc::clone(&connector), &SslSelection::existing("app.example.com-0001")).await?;

    let commands = connector.commands.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        !commands.iter().any(|command| command.contains("certbot certonly")),
        "an existing usable lineage must not be rewritten for one site"
    );
    assert!(
        !commands.iter().any(|command| command.contains("certbot renew")),
        "an unrecognized renewal configuration is left to Certbot's automated renewal"
    );
    drop(commands);

    let uploads = connector.uploads.lock().unwrap_or_else(|e| e.into_inner());
    let routers = uploads
        .iter()
        .filter(|(path, _)| path.ends_with("atlas.conf"))
        .map(|(_, contents)| String::from_utf8_lossy(contents).trim().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(routers.len(), 1, "{routers:?}");
    assert!(
        routers.iter().all(|router| { router == "tls /etc/letsencrypt/live/app.example.com-0001/fullchain.pem" }),
        "{routers:?}"
    );
    Ok(())
}

#[tokio::test]
async fn managed_existing_lineage_uses_certbot_renew_without_replacing_sans() -> Result<()> {
    let (project, config) = prepare_project("app.example.com")?;
    let connector = Arc::new(RecordingConnector::default());
    connector.responses.lock().unwrap_or_else(|e| e.into_inner()).extend([
        ("authenticator[[:space:]]*=[[:space:]]*webroot".to_owned(), "authenticator = webroot".to_owned()),
        ("webroot_path[[:space:]]*=[[:space:]]*/var/www/atlas".to_owned(), "webroot_path = /var/www/atlas,".to_owned()),
        (
            r"app\.example\.com[[:space:]]*=[[:space:]]*/var/www/atlas".to_owned(),
            "app.example.com = /var/www/atlas".to_owned(),
        ),
    ]);

    run_ssl(&project, &config, Arc::clone(&connector), &SslSelection::existing("app.example.com-0001")).await?;

    let commands = connector.commands.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        commands.iter().any(|command| command == "certbot renew --non-interactive --cert-name 'app.example.com-0001'"),
        "{commands:?}"
    );
    assert!(
        !commands.iter().any(|command| command.contains("certbot certonly")),
        "renewal must not replace the existing SAN set with certonly"
    );
    Ok(())
}

#[tokio::test]
async fn missing_lineage_is_issued_with_an_explicit_name_then_enables_tls() -> Result<()> {
    let (project, config) = prepare_project("app.example.com")?;
    let connector = Arc::new(RecordingConnector::default());

    run_ssl(&project, &config, Arc::clone(&connector), &SslSelection::issue("app.example.com")).await?;

    let commands = connector.commands.lock().unwrap_or_else(|e| e.into_inner());
    let certbot = commands
        .iter()
        .find(|command| command.contains("certbot certonly"))
        .ok_or_else(|| anyhow::anyhow!("missing issuance command: {commands:?}"))?;
    assert!(certbot.contains("--cert-name 'app.example.com'"), "{certbot}");
    assert!(!certbot.contains("--force-renewal"), "{certbot}");
    drop(commands);

    let uploads = connector.uploads.lock().unwrap_or_else(|e| e.into_inner());
    let routers = uploads
        .iter()
        .filter(|(path, _)| path.ends_with("atlas.conf"))
        .map(|(_, contents)| String::from_utf8_lossy(contents).trim().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        routers,
        vec![
            "http /etc/letsencrypt/live/app.example.com/fullchain.pem".to_owned(),
            "tls /etc/letsencrypt/live/app.example.com/fullchain.pem".to_owned(),
        ]
    );
    Ok(())
}

#[tokio::test]
async fn failed_pair_verification_does_not_write_the_https_router() -> Result<()> {
    let (project, config) = prepare_project("app.example.com")?;
    let connector = Arc::new(RecordingConnector::default());
    connector.responses.lock().unwrap_or_else(|e| e.into_inner()).extend([
        ("authenticator[[:space:]]*=[[:space:]]*webroot".to_owned(), "authenticator = webroot".to_owned()),
        ("webroot_path[[:space:]]*=[[:space:]]*/var/www/atlas".to_owned(), "webroot_path = /var/www/atlas,".to_owned()),
        (
            r"app\.example\.com[[:space:]]*=[[:space:]]*/var/www/atlas".to_owned(),
            "app.example.com = /var/www/atlas".to_owned(),
        ),
    ]);
    connector.failures.lock().unwrap_or_else(|e| e.into_inner()).push("cert_pub=".to_owned());

    let result =
        run_ssl(&project, &config, Arc::clone(&connector), &SslSelection::existing("app.example.com-0001")).await;
    assert!(result.is_err(), "a certificate/key verification failure must stop the plan");

    let uploads = connector.uploads.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        !uploads.iter().any(|(path, _)| path.ends_with("atlas.conf")),
        "the live HTTPS router must not be overwritten after verification failure: {uploads:?}"
    );
    Ok(())
}

#[test]
fn lineage_allocation_avoids_every_occupied_certbot_name() {
    assert_eq!(allocate_lineage_name([], "app.example.com").as_deref(), Some("app.example.com"));
    assert_eq!(allocate_lineage_name(["app.example.com"], "app.example.com").as_deref(), Some("app.example.com-0001"));
    assert_eq!(
        allocate_lineage_name(["app.example.com", "app.example.com-0001"], "app.example.com").as_deref(),
        Some("app.example.com-0002")
    );
    assert_eq!(allocate_lineage_name(["app.example.com-0001"], "app.example.com").as_deref(), Some("app.example.com"));
}

#[test]
fn openssl_lineage_check_rejects_domain_mismatch_and_mismatched_key() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let certificate = directory.path().join("certificate.pem");
    let key = directory.path().join("key.pem");
    let other_key = directory.path().join("other-key.pem");

    let generated = Command::new("openssl")
        .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1", "-subj", "/CN=app.example.com"])
        .args(["-addext", "subjectAltName=DNS:app.example.com"])
        .arg("-keyout")
        .arg(&key)
        .arg("-out")
        .arg(&certificate)
        .output()?;
    ensure!(
        generated.status.success(),
        "openssl certificate generation failed: {}",
        String::from_utf8_lossy(&generated.stderr)
    );
    let other = Command::new("openssl")
        .args(["genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048", "-out"])
        .arg(&other_key)
        .output()?;
    ensure!(other.status.success(), "openssl key generation failed: {}", String::from_utf8_lossy(&other.stderr));

    let matching = lineage_check_command(
        certificate.to_str().ok_or_else(|| anyhow::anyhow!("certificate path is not UTF-8"))?,
        key.to_str().ok_or_else(|| anyhow::anyhow!("key path is not UTF-8"))?,
        "app.example.com",
    )
    .map_err(|error| anyhow::anyhow!("pair check command could not be built: {error}"))?;
    assert!(shell_succeeds(&matching)?, "matching certificate and key should pass: {matching}");

    let wrong_domain = lineage_check_command(
        certificate.to_str().ok_or_else(|| anyhow::anyhow!("certificate path is not UTF-8"))?,
        key.to_str().ok_or_else(|| anyhow::anyhow!("key path is not UTF-8"))?,
        "other.example.com",
    )
    .map_err(|error| anyhow::anyhow!("pair check command could not be built: {error}"))?;
    assert!(!shell_succeeds(&wrong_domain)?, "a certificate for another domain must fail: {wrong_domain}");

    let wrong_key = lineage_check_command(
        certificate.to_str().ok_or_else(|| anyhow::anyhow!("certificate path is not UTF-8"))?,
        other_key.to_str().ok_or_else(|| anyhow::anyhow!("key path is not UTF-8"))?,
        "app.example.com",
    )
    .map_err(|error| anyhow::anyhow!("pair check command could not be built: {error}"))?;
    assert!(!shell_succeeds(&wrong_key)?, "a mismatched private key must fail: {wrong_key}");
    Ok(())
}

fn shell_succeeds(command: &str) -> Result<bool> {
    Ok(Command::new("sh").arg("-c").arg(command).status()?.success())
}
