use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::Result;
use bonesdeploy_core::{
    artifact::COMPOSE_BASE_FILES,
    config::{Bones, RuntimeBackend},
    names, paths,
};
use bonesinfra::provisioning::{prepare_runtime, prepare_server_setup, prepare_site_setup, prepare_tunnel_start};
use bonesinfra::{ProvisioningContext, ProvisioningRuntime, ServerContext, TemplateResolver};
use rustinfra::api::{Config, RsyncCommand, State, StringCommand};
use rustinfra::connectors::{
    CommandOutput, CommandResult, Connector, ConnectorError, ConnectorFuture, ConnectorTransferFuture,
    FileTransferOptions, LocalConnector, RunOptions,
};
use rustinfra::operations::{DeployRuntime, ExecutionStrategy, NullReporter};
use sha2::{Digest, Sha256};

#[derive(Default)]
struct RecordingConnector {
    commands: Mutex<Vec<String>>,
    uploads: Mutex<Vec<(String, Vec<u8>)>>,
    links: Vec<String>,
    existing_secret: Option<(String, String)>,
}

impl Connector for RecordingConnector {
    fn connect(&self) -> ConnectorTransferFuture<'_> {
        Box::pin(async { Ok(()) })
    }
    fn disconnect(&self) -> ConnectorTransferFuture<'_> {
        Box::pin(async { Ok(()) })
    }
    fn run_shell_command<'a>(&'a self, command: StringCommand, _options: &'a RunOptions) -> ConnectorFuture<'a> {
        let raw = command.raw_value();
        self.commands.lock().unwrap_or_else(|e| e.into_inner()).push(raw.clone());
        let is_link = raw.starts_with("! (test -e ") && self.links.iter().any(|path| raw.contains(path));
        let response = match raw.as_str() {
            "uname -m" => Some("x86_64".to_owned()),
            command if command.starts_with("cd /etc/ && for file in") => {
                Some("/etc/os-release\nID=debian\nVERSION_ID=12\nVERSION_CODENAME=bookworm\n---".to_owned())
            }
            _ => self.existing_secret.as_ref().and_then(|(path, hash)| {
                if !raw.contains(path) {
                    return None;
                }
                if raw.contains("sha256sum < ") {
                    Some(hash.clone())
                } else if raw.starts_with("! (test -e ") {
                    Some("user=root group=root mode=-rw------- atime=0 mtime=0 ctime=0 size=6 secret".to_owned())
                } else {
                    None
                }
            }),
        };
        Box::pin(async move {
            if is_link || response.is_some() {
                let line = response.unwrap_or_else(|| {
                    "user=root group=root mode=lrwxrwxrwx atime=0 mtime=0 ctime=0 size=1 link -> target".to_owned()
                });
                let result = LocalConnector
                    .run_shell_command(StringCommand::new([format!("printf '%s\\n' '{line}'")]), &RunOptions::default())
                    .await?;
                return Ok(result);
            }
            Ok(CommandResult { success: true, exit_code: Some(0), output: CommandOutput::default() })
        })
    }
    fn put_file<'a>(
        &'a self,
        source: &'a Path,
        destination: &'a str,
        _options: FileTransferOptions<'a>,
    ) -> ConnectorTransferFuture<'a> {
        Box::pin(async move {
            let content =
                fs::read(source).map_err(|error| ConnectorError::Connection { message: error.to_string() })?;
            self.uploads.lock().unwrap_or_else(|e| e.into_inner()).push((destination.to_owned(), content));
            Ok(())
        })
    }
    fn get_file<'a>(
        &'a self,
        _source: &'a str,
        _destination: &'a Path,
        _options: FileTransferOptions<'a>,
    ) -> ConnectorTransferFuture<'a> {
        Box::pin(async { Ok(()) })
    }
    fn rsync<'a>(&'a self, _command: &'a RsyncCommand, _options: &'a RunOptions) -> ConnectorTransferFuture<'a> {
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test]
async fn server_setup_file_modes_render_as_chmod_permission_digits() -> Result<()> {
    let project = tempfile::tempdir()?;
    for path in [
        "shared/modprobe/disable-algif.conf.j2",
        "shared/fail2ban/jail.local.j2",
        "shared/unattended-upgrades/20auto-upgrades.j2",
        "shared/unattended-upgrades/50unattended-upgrades.j2",
        "shared/scripts/copy-ssh-authorized-keys.sh.j2",
        "shared/scripts/install-bonesremote.sh.j2",
        "shared/sshd/99-bonesdeploy-root-login.conf.j2",
        "shared/sudoers/bonesdeploy.j2",
        names::ETCKEEPER_TEMPLATE,
    ] {
        let target = project.path().join("infra/templates").join(path);
        fs::create_dir_all(target.parent().ok_or_else(|| anyhow::anyhow!("template has no parent"))?)?;
        fs::write(target, "template")?;
    }
    let mut config = Bones::for_site("example");
    config.host = "server.example.com".into();
    let server = ServerContext::from_bones(&config)?;
    let provisioning = ProvisioningRuntime::new(&server)?;
    let deploy = prepare_server_setup(&server, &provisioning, &TemplateResolver::new(project.path()), "1.2.3")?;
    let connector = Arc::new(RecordingConnector::default());
    let selected: Arc<dyn Connector> = connector.clone();
    let runtime = DeployRuntime::new([(server.host.clone(), selected)].into_iter().collect())
        .with_reporter(Arc::new(NullReporter));
    let mut state = State::new(provisioning.inventory().clone(), Config::default());

    runtime.execute(&mut state, &deploy, ExecutionStrategy::Lockstep).await?;

    let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    for mode in [440, 700] {
        assert!(
            commands.iter().any(|command| command.starts_with(&format!("chmod {mode} "))),
            "server setup did not apply chmod mode {mode}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn runtime_router_enables_tls_only_with_both_certificate_links() -> Result<()> {
    for (certificate_present, key_present) in [(false, false), (true, false), (false, true), (true, true)] {
        let project = tempfile::tempdir()?;
        let mut config = Bones::for_site("atlas");
        config.host = "server.example.com".into();
        config.domain = "app.example.com".into();
        config.runtime.template = "vue".into();
        bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
        fs::write(
            project.path().join("infra/templates").join(names::ROUTER_TEMPLATE),
            "{% if nginx_ssl_enabled %}tls{% else %}http{% endif %}\n",
        )?;
        let context = ProvisioningContext::from_bones(&config)?;
        let provisioning = ProvisioningRuntime::new(&context.server)?;
        let deploy = prepare_runtime(&context, &provisioning, &TemplateResolver::new(project.path()))?;
        let mut connector = RecordingConnector::default();
        if certificate_present {
            connector.links.push(paths::ssl_certificate_path(&context.domain));
        }
        if key_present {
            connector.links.push(paths::ssl_certificate_key_path(&context.domain));
        }
        let connector = Arc::new(connector);
        let selected: Arc<dyn Connector> = connector.clone();
        let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect());
        let mut state = State::new(provisioning.inventory().clone(), Config::default());
        runtime.execute(&mut state, &deploy, ExecutionStrategy::Lockstep).await?;
        let uploads = connector.uploads.lock().unwrap_or_else(|e| e.into_inner());
        let (_, contents) = uploads
            .iter()
            .find(|(path, _)| path == &context.paths.nginx_site_available)
            .ok_or_else(|| anyhow::anyhow!("router was not uploaded"))?;
        assert_eq!(contents.as_slice(), if certificate_present && key_present { b"tls".as_slice() } else { b"http" });
    }
    Ok(())
}

#[tokio::test]
async fn compose_units_enable_boot_with_or_without_managed_ingress() -> Result<()> {
    for port in [None, Some(8080)] {
        let project = tempfile::tempdir()?;
        let mut config = Bones::for_site("atlas");
        config.host = "server.example.com".into();
        config.domain = "app.example.com".into();
        config.runtime.backend = RuntimeBackend::Docker;
        config.runtime.compose_port = port;
        bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
        let context = ProvisioningContext::from_bones(&config)?;
        let provisioning = ProvisioningRuntime::new(&context.server)?;
        let templates = TemplateResolver::new(project.path());
        let mut connector = RecordingConnector::default();
        connector.links.push(paths::ssl_certificate_path(&context.domain));
        connector.links.push(paths::ssl_certificate_key_path(&context.domain));
        let connector = Arc::new(connector);
        let selected: Arc<dyn Connector> = connector.clone();
        let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect())
            .with_reporter(Arc::new(NullReporter));
        let mut state = State::new(provisioning.inventory().clone(), Config::default());
        let deploy = prepare_runtime(&context, &provisioning, &templates)?;
        runtime.execute(&mut state, &deploy, ExecutionStrategy::Lockstep).await?;
        if port.is_some() {
            let tunnel = prepare_tunnel_start(&context, &provisioning, &templates)?;
            let mut state = State::new(provisioning.inventory().clone(), Config::default());
            runtime.execute(&mut state, &tunnel, ExecutionStrategy::Lockstep).await?;
        }

        let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
        assert!(commands.iter().any(|command| command.contains("enable") && command.contains("atlas.target")));
        let uploads = connector.uploads.lock().unwrap_or_else(|error| error.into_inner());
        let uploaded = |path: &str| {
            uploads.iter().find(|(name, _)| name == path).map(|(_, content)| String::from_utf8_lossy(content))
        };
        let unit =
            uploaded(&context.paths.systemd_service("compose")).ok_or_else(|| anyhow::anyhow!("no Compose unit"))?;
        let guards: Vec<_> = unit.lines().filter(|line| line.starts_with("ConditionPathExists")).collect();
        assert_eq!(
            guards,
            COMPOSE_BASE_FILES.map(|file| format!("ConditionPathExists=|{}/{file}", context.paths.current))
        );
        if port.is_none() {
            assert!(uploaded(&context.paths.site_nginx_config).is_none());
            continue;
        }
        let inner =
            uploaded(&context.paths.site_nginx_config).ok_or_else(|| anyhow::anyhow!("no Compose nginx config"))?;
        assert!(inner.contains("map $http_x_forwarded_proto $bonesdeploy_ingress_scheme"));
        assert!(inner.contains("X-Forwarded-Proto $bonesdeploy_ingress_scheme"));
        assert!(inner.contains("proxy_set_header Upgrade $http_upgrade"));
        let worker =
            uploaded(&context.paths.systemd_site_nginx_service).ok_or_else(|| anyhow::anyhow!("no nginx unit"))?;
        assert!(worker.contains("RuntimeDirectoryMode=0710"));
        assert!(worker.contains("chgrp --no-dereference www-data"));
        let router =
            uploaded(&context.paths.nginx_site_available).ok_or_else(|| anyhow::anyhow!("no public router"))?;
        assert_eq!(router.matches("proxy_set_header Upgrade $http_upgrade").count(), 2);
        assert!(router.contains("X-Forwarded-Proto $scheme"));
        let tunnel = uploaded(&context.paths.nginx_cloudflared_site_available)
            .ok_or_else(|| anyhow::anyhow!("no tunnel route"))?;
        assert!(tunnel.contains("X-Forwarded-Proto https"));
        assert!(tunnel.contains("proxy_set_header Upgrade $http_upgrade"));
    }
    Ok(())
}

#[tokio::test]
async fn runtime_user_validation_includes_system_administration_binaries_in_path() -> Result<()> {
    let project = tempfile::tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.host = "server.example.com".into();
    config.runtime.template = "vue".into();
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let provisioning = ProvisioningRuntime::new(&context.server)?;
    let deploy = prepare_runtime(&context, &provisioning, &TemplateResolver::new(project.path()))?;
    let connector = Arc::new(RecordingConnector::default());
    let selected: Arc<dyn Connector> = connector.clone();
    let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect());
    let mut state = State::new(provisioning.inventory().clone(), Config::default());

    runtime.execute(&mut state, &deploy, ExecutionStrategy::Lockstep).await?;

    let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    let validation = commands
        .iter()
        .find(|command| command.contains("nginx -t -c"))
        .ok_or_else(|| anyhow::anyhow!("nginx validation command was not executed"))?;
    assert!(
        validation.contains("PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin"),
        "runtime-user validation omitted the system administration PATH: {validation}"
    );
    Ok(())
}

#[tokio::test]
async fn site_setup_uploads_the_backup_passphrase_without_putting_it_in_shell_commands() -> Result<()> {
    let project = tempfile::tempdir()?;
    for (path, content) in [
        (names::INDEX_TEMPLATE, "{{ project_name }}"),
        ("shared/cron/backup.cron.j2", "{{ backup_schedule }} root {{ bonesremote_path }}"),
        (names::ETCKEEPER_TEMPLATE, "#!/bin/sh\n"),
    ] {
        let path = project.path().join("infra/templates").join(path);
        fs::create_dir_all(path.parent().ok_or_else(|| anyhow::anyhow!("missing template parent"))?)?;
        fs::write(path, content)?;
    }
    let mut config = Bones::for_site("example");
    config.host = "server.example.com".into();
    config.ssh_user = "deploy".into();
    config.runtime.template = "laravel".into();
    config.backup.passphrase = "a secret that must not be shell text".into();
    let context = ProvisioningContext::from_bones(&config)?;
    let provisioning = ProvisioningRuntime::new(&context.server)?;
    let deploy = prepare_site_setup(&context, &provisioning, &TemplateResolver::new(project.path()))?;
    let connector = Arc::new(RecordingConnector::default());
    let selected: Arc<dyn Connector> = connector.clone();
    let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect());
    let mut state = State::new(provisioning.inventory().clone(), Config::default());
    runtime.execute(&mut state, &deploy, ExecutionStrategy::Lockstep).await?;
    {
        let uploads = connector.uploads.lock().unwrap_or_else(|e| e.into_inner());
        assert!(uploads.iter().any(|(path, content)| path == &context.paths.backup_passphrase_file
            && content == config.backup.passphrase.as_bytes()));
        let commands = connector.commands.lock().unwrap_or_else(|e| e.into_inner());
        assert!(commands.iter().all(|command| !command.contains(&config.backup.passphrase)));
        for mode in [600, 640, 644, 700, 711, 750, 751, 2750] {
            assert!(
                commands.iter().any(|command| command.starts_with(&format!("chmod {mode} "))),
                "site provisioning did not apply chmod mode {mode}"
            );
        }
    }

    let connector = Arc::new(RecordingConnector {
        existing_secret: Some((
            context.paths.backup_passphrase_file.clone(),
            format!("{:x}", Sha256::digest(config.backup.passphrase.as_bytes())),
        )),
        ..RecordingConnector::default()
    });
    let selected: Arc<dyn Connector> = connector.clone();
    let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect());
    let mut state = State::new(provisioning.inventory().clone(), Config::default());
    runtime.execute(&mut state, &deploy, ExecutionStrategy::Lockstep).await?;
    let uploads = connector.uploads.lock().unwrap_or_else(|e| e.into_inner());
    assert!(
        !uploads.iter().any(|(path, _)| path == &context.paths.backup_passphrase_file),
        "{:?}",
        connector
            .commands
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|cmd| cmd.contains(&context.paths.backup_passphrase_file))
            .collect::<Vec<_>>()
    );
    let commands = connector.commands.lock().unwrap_or_else(|e| e.into_inner());
    assert!(!commands.iter().any(|command| (command.starts_with("chown ") || command.starts_with("chmod "))
        && command.contains(&context.paths.backup_passphrase_file)));
    Ok(())
}
