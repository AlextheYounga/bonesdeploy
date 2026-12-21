mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use anyhow::{Result, ensure};
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::{names, paths};
use bonesinfra::provisioning::{ProvisioningPlan, SslSelection, prepare_ssl};
use bonesinfra::{ProvisioningContext, ProvisioningRuntime, TemplateResolver};
use rustinfra::api::{RsyncCommand, StringCommand};
use rustinfra::connectors::{
    Connector, ConnectorFuture, ConnectorTransferFuture, FileTransferOptions, LocalConnector, RunOptions,
};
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
    fs::write(
        project.path().join("infra/templates").join(names::ETCKEEPER_TEMPLATE),
        "#!/bin/sh\n# etckeeper-record {{ message }}\n",
    )?;
    Ok((project, config))
}

async fn run_ssl<C>(
    project: &tempfile::TempDir,
    config: &Bones,
    connector: Arc<C>,
    selection: &SslSelection,
) -> Result<()>
where
    C: Connector + 'static,
{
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

#[derive(Clone, Debug)]
enum HostEvent {
    Command(String),
    Upload { contents: Vec<u8> },
}

impl HostEvent {
    fn command(&self, needle: &str) -> bool {
        matches!(self, Self::Command(command) if command.contains(needle))
    }

    fn upload_containing(&self, text: &str) -> bool {
        matches!(self, Self::Upload { contents, .. } if String::from_utf8_lossy(contents).contains(text))
    }
}

/// Simulates the remote host boundary. Commands other than the certificate
/// check are scripted by `RecordingConnector`; certificate checks execute the
/// real production command against a staged remote `/etc` tree.
struct SslHostConnector {
    recording: RecordingConnector,
    remote_root: Option<PathBuf>,
    events: Mutex<Vec<HostEvent>>,
}

impl SslHostConnector {
    fn simulated() -> Self {
        Self { recording: RecordingConnector::default(), remote_root: None, events: Mutex::new(Vec::new()) }
    }

    fn with_remote_files(remote_root: PathBuf) -> Self {
        Self { remote_root: Some(remote_root), ..Self::simulated() }
    }

    fn recording(&self) -> &RecordingConnector {
        &self.recording
    }

    fn events(&self) -> Vec<HostEvent> {
        self.events.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn record(&self, event: HostEvent) {
        self.events.lock().unwrap_or_else(|e| e.into_inner()).push(event);
    }
}

impl Connector for SslHostConnector {
    fn connect(&self) -> ConnectorTransferFuture<'_> {
        self.recording.connect()
    }

    fn disconnect(&self) -> ConnectorTransferFuture<'_> {
        self.recording.disconnect()
    }

    fn run_shell_command<'a>(&'a self, command: StringCommand, options: &'a RunOptions) -> ConnectorFuture<'a> {
        let raw = command.raw_value();
        self.record(HostEvent::Command(raw.clone()));
        if raw.contains("cert_pub=")
            && let Some(root) = &self.remote_root
        {
            let translated = raw.replace("/etc/letsencrypt", &root.join("etc/letsencrypt").display().to_string());
            let options = options.clone();
            return Box::pin(async move {
                LocalConnector.run_shell_command(StringCommand::new([translated]), &options).await.map_err(Into::into)
            });
        }
        self.recording.run_shell_command(command, options)
    }

    fn put_file<'a>(
        &'a self,
        source: &'a Path,
        destination: &'a str,
        options: FileTransferOptions<'a>,
    ) -> ConnectorTransferFuture<'a> {
        let contents = fs::read(source).unwrap_or_default();
        self.record(HostEvent::Upload { contents });
        self.recording.put_file(source, destination, options)
    }

    fn get_file<'a>(
        &'a self,
        source: &'a str,
        destination: &'a Path,
        options: FileTransferOptions<'a>,
    ) -> ConnectorTransferFuture<'a> {
        self.recording.get_file(source, destination, options)
    }

    fn rsync<'a>(&'a self, command: &'a RsyncCommand, options: &'a RunOptions) -> ConnectorTransferFuture<'a> {
        self.recording.rsync(command, options)
    }
}

fn uploaded_routers(connector: &RecordingConnector) -> Vec<String> {
    connector
        .uploads
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|(path, _)| path.ends_with("atlas.conf"))
        .map(|(_, contents)| String::from_utf8_lossy(contents).trim().to_owned())
        .collect()
}

fn event_position(events: &[HostEvent], label: &str, predicate: impl Fn(&HostEvent) -> bool) -> Result<usize> {
    events
        .iter()
        .position(predicate)
        .ok_or_else(|| anyhow::anyhow!("missing {label} in provisioning events: {events:?}"))
}

fn last_upload_is_etckeeper(events: &[HostEvent]) -> bool {
    events
        .iter()
        .rev()
        .find(|event| matches!(event, HostEvent::Upload { .. }))
        .is_some_and(|event| event.upload_containing("etckeeper-record"))
}

struct CertificateFixtures {
    _directory: tempfile::TempDir,
    certificate: PathBuf,
    key: PathBuf,
    other_key: PathBuf,
}

fn generate_certificate(domain: &str) -> Result<CertificateFixtures> {
    let directory = tempfile::tempdir()?;
    let certificate = directory.path().join("certificate.pem");
    let key = directory.path().join("key.pem");
    let other_key = directory.path().join("other-key.pem");

    let generated = Command::new("openssl")
        .args(["req", "-x509", "-newkey", "rsa:2048", "-nodes", "-days", "1"])
        .arg("-subj")
        .arg(format!("/CN={domain}"))
        .arg("-addext")
        .arg(format!("subjectAltName=DNS:{domain}"))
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

    Ok(CertificateFixtures { _directory: directory, certificate, key, other_key })
}

fn install_lineage(remote_root: &Path, lineage: &str, certificate: &Path, key: &Path) -> Result<()> {
    let live = remote_root.join(paths::ETC_LETSENCRYPT_LIVE.trim_start_matches('/')).join(lineage);
    fs::create_dir_all(&live)?;
    fs::copy(certificate, live.join("fullchain.pem"))?;
    fs::copy(key, live.join("privkey.pem"))?;
    Ok(())
}

// Verifies that selecting an existing suffixed certificate lineage enables TLS at that exact path without running
// certonly issuance or an unmanaged renew command. The command and uploaded-router assertions protect shared or
// unrecognized Certbot lineages from being rewritten for one site.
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

    assert_eq!(
        uploaded_routers(&connector),
        vec!["tls /etc/letsencrypt/live/app.example.com-0001/fullchain.pem".to_owned()]
    );
    Ok(())
}

// Verifies that a lineage recognized as managed by this site's webroot is renewed with `certbot renew --cert-name`,
// not reissued with a replacement SAN set. Event ordering proves that renewal and certificate verification finish
// before the HTTPS router upload and that etckeeper records the final state.
#[tokio::test]
async fn managed_existing_lineage_uses_certbot_renew_without_replacing_sans() -> Result<()> {
    let (project, config) = prepare_project("app.example.com")?;
    let connector = Arc::new(SslHostConnector::simulated());
    connector.recording().responses.lock().unwrap_or_else(|e| e.into_inner()).extend([
        ("authenticator[[:space:]]*=[[:space:]]*webroot".to_owned(), "authenticator = webroot".to_owned()),
        ("webroot_path[[:space:]]*=[[:space:]]*/var/www/atlas".to_owned(), "webroot_path = /var/www/atlas,".to_owned()),
        (
            r"app\.example\.com[[:space:]]*=[[:space:]]*/var/www/atlas".to_owned(),
            "app.example.com = /var/www/atlas".to_owned(),
        ),
    ]);

    run_ssl(&project, &config, Arc::clone(&connector), &SslSelection::existing("app.example.com-0001")).await?;

    let commands = connector.recording().commands.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        commands.iter().any(|command| command == "certbot renew --non-interactive --cert-name 'app.example.com-0001'"),
        "{commands:?}"
    );
    assert!(
        !commands.iter().any(|command| command.contains("certbot certonly")),
        "renewal must not replace the existing SAN set with certonly"
    );
    drop(commands);

    let events = connector.events();
    let renewal = event_position(&events, "renewal", |event| event.command("certbot renew"))?;
    let verification = event_position(&events, "verification", |event| event.command("cert_pub="))?;
    let router = event_position(&events, "HTTPS router upload", |event| {
        event.upload_containing("tls /etc/letsencrypt/live/app.example.com-0001/fullchain.pem")
    })?;
    assert!(renewal < verification && verification < router, "{events:?}");
    assert!(last_upload_is_etckeeper(&events), "etckeeper must record the final state: {events:?}");
    Ok(())
}

// Verifies that issuing a missing lineage uses an explicit certificate name without force-renewal, then transitions
// from the HTTP challenge router to HTTPS only after issuance and certificate verification. The command, upload, and
// event-order assertions protect new-site TLS setup from premature or duplicate certificate operations, with etckeeper
// last.
#[tokio::test]
async fn missing_lineage_is_issued_with_an_explicit_name_then_enables_tls() -> Result<()> {
    let (project, config) = prepare_project("app.example.com")?;
    let connector = Arc::new(SslHostConnector::simulated());

    run_ssl(&project, &config, Arc::clone(&connector), &SslSelection::issue("app.example.com")).await?;

    let commands = connector.recording().commands.lock().unwrap_or_else(|e| e.into_inner());
    let certbot = commands
        .iter()
        .find(|command| command.contains("certbot certonly"))
        .ok_or_else(|| anyhow::anyhow!("missing issuance command: {commands:?}"))?;
    assert!(certbot.contains("--cert-name 'app.example.com'"), "{certbot}");
    assert!(!certbot.contains("--force-renewal"), "{certbot}");
    drop(commands);

    assert_eq!(
        uploaded_routers(connector.recording()),
        vec![
            "http /etc/letsencrypt/live/app.example.com/fullchain.pem".to_owned(),
            "tls /etc/letsencrypt/live/app.example.com/fullchain.pem".to_owned(),
        ]
    );

    let events = connector.events();
    let challenge = event_position(&events, "challenge router upload", |event| {
        event.upload_containing("http /etc/letsencrypt/live/app.example.com/fullchain.pem")
    })?;
    let issuance = event_position(&events, "certificate issuance", |event| event.command("certbot certonly"))?;
    let verification = event_position(&events, "verification", |event| event.command("cert_pub="))?;
    let router = event_position(&events, "HTTPS router upload", |event| {
        event.upload_containing("tls /etc/letsencrypt/live/app.example.com/fullchain.pem")
    })?;
    assert!(
        challenge < issuance && issuance < verification && verification < router,
        "challenge route, issuance, verification, and HTTPS router must execute in order: {events:?}"
    );
    assert!(last_upload_is_etckeeper(&events), "etckeeper must record the final state: {events:?}");
    Ok(())
}

// Exercises the real certificate-check command against staged certificates to prove a matching domain and key gates
// the HTTPS router. Wrong-domain and mismatched-key cases must fail before any router or etckeeper upload, protecting
// live nginx configuration from invalid TLS credentials.
#[tokio::test]
async fn real_certificate_verification_gates_the_https_router() -> Result<()> {
    let fixtures = generate_certificate("app.example.com")?;

    let (project, config) = prepare_project("app.example.com")?;
    let host = tempfile::tempdir()?;
    install_lineage(host.path(), "app.example.com-0001", &fixtures.certificate, &fixtures.key)?;
    let connector = Arc::new(SslHostConnector::with_remote_files(host.path().to_path_buf()));
    run_ssl(&project, &config, Arc::clone(&connector), &SslSelection::existing("app.example.com-0001")).await?;
    assert_eq!(
        uploaded_routers(connector.recording()),
        vec!["tls /etc/letsencrypt/live/app.example.com-0001/fullchain.pem".to_owned()]
    );
    let events = connector.events();
    let verification = event_position(&events, "verification", |event| event.command("cert_pub="))?;
    let router = event_position(&events, "HTTPS router upload", |event| {
        event.upload_containing("tls /etc/letsencrypt/live/app.example.com-0001/fullchain.pem")
    })?;
    assert!(verification < router, "matching certificate and key must verify before enabling TLS: {events:?}");
    drop(project);

    for (scenario, domain, lineage, key) in [
        ("wrong domain", "other.example.com", "other.example.com-0001", &fixtures.key),
        ("mismatched private key", "app.example.com", "app.example.com-0001", &fixtures.other_key),
    ] {
        let (project, config) = prepare_project(domain)?;
        let host = tempfile::tempdir()?;
        install_lineage(host.path(), lineage, &fixtures.certificate, key)?;
        let connector = Arc::new(SslHostConnector::with_remote_files(host.path().to_path_buf()));

        let result = run_ssl(&project, &config, Arc::clone(&connector), &SslSelection::existing(lineage)).await;

        assert!(result.is_err(), "{scenario}: failed certificate verification must stop the plan");
        assert!(
            !connector
                .recording()
                .uploads
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .any(|(path, _)| path.ends_with("atlas.conf")),
            "{scenario}: failed verification must not overwrite the live HTTPS router"
        );
        let events = connector.events();
        assert!(
            events.iter().any(|event| event.command("cert_pub=")),
            "{scenario}: certificate verification was not attempted: {events:?}"
        );
        assert!(
            !events.iter().any(|event| event.upload_containing("etckeeper-record")),
            "{scenario}: plan continued past failed verification: {events:?}"
        );
    }
    Ok(())
}
