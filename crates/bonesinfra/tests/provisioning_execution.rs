use std::fs;
use std::sync::Arc;

use anyhow::Result;
use bonesdeploy_core::{
    artifact::COMPOSE_BASE_FILES,
    config::{Bones, RuntimeBackend},
    names, paths,
};
use bonesinfra::provisioning::{prepare_runtime, prepare_server_setup, prepare_site_setup, prepare_tunnel_start};
use bonesinfra::{ProvisioningContext, ProvisioningRuntime, ServerContext, TemplateResolver};
use rustinfra::api::{Config, State};
use rustinfra::connectors::Connector;
use rustinfra::operations::{DeployRuntime, ExecutionStrategy, NullReporter};
use sha2::{Digest, Sha256};

mod common;

use common::{RecordingConnector, run_plan};

// Server setup must apply rendered file permissions as numeric `chmod` modes, including 0440 and 0700, and must not install the application build toolchain into the baseline host. The executed commands protect sensitive configuration and executable permissions from invalid symbolic-mode rendering and keep server provisioning minimal.
#[tokio::test]
async fn server_setup_file_modes_render_as_chmod_permission_digits() -> Result<()> {
    let project = tempfile::tempdir()?;
    for path in [
        "modprobe/disable-algif.conf.j2",
        "fail2ban/jail.local.j2",
        "unattended-upgrades/20auto-upgrades.j2",
        "unattended-upgrades/50unattended-upgrades.j2",
        "scripts/copy-ssh-authorized-keys.sh.j2",
        "scripts/install-bonesremote.sh.j2",
        "sshd/99-bonesdeploy-root-login.conf.j2",
        "sudoers/bonesdeploy.j2",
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
    let plan = prepare_server_setup(&server, &provisioning, &TemplateResolver::new(project.path()), "1.2.3")?;
    let connector = Arc::new(RecordingConnector::default());
    let selected: Arc<dyn Connector> = connector.clone();
    let runtime = DeployRuntime::new([(server.host.clone(), selected)].into_iter().collect())
        .with_reporter(Arc::new(NullReporter));

    run_plan(&plan, &runtime, provisioning.inventory()).await?;

    let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    assert!(
        !commands.iter().any(|command| command.contains("build-essential")),
        "server baseline must not install the application build toolchain"
    );
    for mode in [440, 700] {
        assert!(
            commands.iter().any(|command| command.starts_with(&format!("chmod {mode} "))),
            "server setup did not apply chmod mode {mode}"
        );
    }
    Ok(())
}

// Runtime router rendering must probe the host and select the actual usable certificate lineage: no certificate disables SSL, while canonical and suffixed Certbot paths enable SSL with the matching fullchain path. The uploaded router contents across all three probe outcomes protect nginx from pointing at a nonexistent or wrong certificate after renewal creates a suffixed lineage.
#[tokio::test]
async fn runtime_router_uses_the_actual_usable_certificate_lineage() -> Result<()> {
    let canonical = "/etc/letsencrypt/live/app.example.com";
    let suffixed = "/etc/letsencrypt/live/app.example.com-0001";
    for (probe, expected) in [
        (None, "false /etc/letsencrypt/live/app.example.com/fullchain.pem"),
        (Some(canonical), "true /etc/letsencrypt/live/app.example.com/fullchain.pem"),
        (Some(suffixed), "true /etc/letsencrypt/live/app.example.com-0001/fullchain.pem"),
    ] {
        let project = tempfile::tempdir()?;
        let mut config = Bones::for_site("atlas");
        config.host = "server.example.com".into();
        config.domain = "app.example.com".into();
        config.runtime.template = "vue".into();
        bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
        fs::write(
            project.path().join("infra/templates").join(names::ROUTER_TEMPLATE),
            "{% if nginx_ssl_enabled %}true{% else %}false{% endif %} {{ nginx_ssl_certificate_path }}\n",
        )?;
        let context = ProvisioningContext::from_bones(&config)?;
        let provisioning = ProvisioningRuntime::new(&context.server)?;
        let plan = prepare_runtime(&context, &provisioning, &TemplateResolver::new(project.path()))?;
        let connector = RecordingConnector::default();
        if let Some(probe) = probe {
            connector
                .responses
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(("checkhost".to_owned(), probe.to_owned()));
        }
        let connector = Arc::new(connector);
        let selected: Arc<dyn Connector> = connector.clone();
        let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect());
        run_plan(&plan, &runtime, provisioning.inventory()).await?;
        let uploads = connector.uploads.lock().unwrap_or_else(|e| e.into_inner());
        let (_, contents) = uploads
            .iter()
            .find(|(path, _)| path == &context.paths.nginx_site_available)
            .ok_or_else(|| anyhow::anyhow!("router was not uploaded"))?;
        assert_eq!(String::from_utf8_lossy(contents), expected);
    }
    Ok(())
}

// Compose runtime execution must remove the real versioned PHP-FPM socket rather than the unused model path, enable the site target at boot, and enforce root/site-group 0750 control-plane permissions both with and without managed ingress. With a compose port, the uploaded inner, public, and tunnel nginx configuration and systemd unit must preserve forwarded scheme and WebSocket handling and nginx runtime-directory permissions; without one, no site nginx config may be emitted. These command and upload assertions protect Compose transitions and both ingress modes from stale socket cleanup, insecure configuration ownership, and broken proxy behavior.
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
        let connector = RecordingConnector::default();
        connector
            .responses
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .push(("checkhost".to_owned(), format!("{}/{}", paths::ETC_LETSENCRYPT_LIVE, context.domain)));
        let connector = Arc::new(connector);
        let selected: Arc<dyn Connector> = connector.clone();
        let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect())
            .with_reporter(Arc::new(NullReporter));
        let plan = prepare_runtime(&context, &provisioning, &templates)?;
        run_plan(&plan, &runtime, provisioning.inventory()).await?;
        if port.is_some() {
            let tunnel = prepare_tunnel_start(&context, &provisioning, &templates)?;
            let mut state = State::new(provisioning.inventory().clone(), Config::default());
            runtime.execute(&mut state, &tunnel, ExecutionStrategy::Lockstep).await?;
        }

        let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
        assert!(
            commands.iter().any(|command| command.contains("/run/php/php*-fpm-atlas.sock")),
            "Compose transition must remove the real versioned PHP-FPM socket"
        );
        assert!(
            !commands.iter().any(|command| command.contains("/run/atlas/php-fpm.sock")),
            "Compose transition must not target the unused path model socket"
        );
        assert!(commands.iter().any(|command| command.contains("enable") && command.contains("atlas.target")));
        assert!(
            commands.iter().any(|command| command == &format!("chown root:atlas {}", context.paths.conf_root)),
            "control-plane directory must be root-owned by the site group: {commands:?}"
        );
        assert!(
            commands.iter().any(|command| command == &format!("chmod 750 {}", context.paths.conf_root)),
            "control-plane directory must be 0750: {commands:?}"
        );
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

// Nginx validation during runtime provisioning must run as the site runtime user with a PATH containing all standard system administration and user binary directories. The executed `runuser` command assertions protect validation from false failures caused by missing `sbin` tools or accidentally running with the deploying user's identity.
#[tokio::test]
async fn runtime_user_validation_includes_system_administration_binaries_in_path() -> Result<()> {
    let project = tempfile::tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.host = "server.example.com".into();
    config.runtime.template = "vue".into();
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let provisioning = ProvisioningRuntime::new(&context.server)?;
    let plan = prepare_runtime(&context, &provisioning, &TemplateResolver::new(project.path()))?;
    let connector = Arc::new(RecordingConnector::default());
    let selected: Arc<dyn Connector> = connector.clone();
    let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect());

    run_plan(&plan, &runtime, provisioning.inventory()).await?;

    let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    let validation = commands
        .iter()
        .find(|command| command.contains("nginx -t -c"))
        .ok_or_else(|| anyhow::anyhow!("nginx validation command was not executed"))?;
    let runuser = validation.split(" -- ").next().unwrap_or(validation);
    assert!(
        runuser.starts_with("runuser -u ") && runuser.contains(&context.runtime_user),
        "runtime-user validation did not run as the site runtime user: {validation}"
    );
    let path = validation
        .split("PATH=")
        .nth(1)
        .and_then(|remainder| remainder.split_whitespace().next())
        .ok_or_else(|| anyhow::anyhow!("runtime-user validation did not set PATH: {validation}"))?;
    let directories = path.split(':').collect::<Vec<_>>();
    for required in ["/usr/local/sbin", "/usr/local/bin", "/usr/sbin", "/usr/bin", "/sbin", "/bin"] {
        assert!(
            directories.contains(&required),
            "runtime-user validation omitted required PATH directory {required}: {validation}"
        );
    }
    Ok(())
}

// Site setup must assign the shared configuration parent to root:root 0755, the site configuration directory to root:site 0750, and the maintenance directory to site:site 0750. The exact executed ownership and mode commands protect control-plane files from unauthorized writes while keeping site maintenance content manageable by its runtime identity.
#[tokio::test]
async fn site_setup_provisions_the_site_configuration_directory_as_root_owned() -> Result<()> {
    let project = tempfile::tempdir()?;
    for (path, content) in [
        (names::INDEX_TEMPLATE, "{{ project_name }}"),
        (paths::TEMPLATE_CRON_BACKUP, "{{ backup_schedule }} root {{ bonesremote_path }}"),
        (names::ETCKEEPER_TEMPLATE, "#!/bin/sh\n"),
    ] {
        let path = project.path().join(paths::LOCAL_INFRA_TEMPLATES_DIR).join(path);
        fs::create_dir_all(path.parent().ok_or_else(|| anyhow::anyhow!("missing template parent"))?)?;
        fs::write(path, content)?;
    }
    let mut config = Bones::for_site("example");
    config.host = "server.example.com".into();
    config.ssh_user = "deploy".into();
    config.backup.passphrase.clear();
    let context = ProvisioningContext::from_bones(&config)?;
    let provisioning = ProvisioningRuntime::new(&context.server)?;
    let plan = prepare_site_setup(&context, &provisioning, &TemplateResolver::new(project.path()))?;
    let connector = Arc::new(RecordingConnector::default());
    let selected: Arc<dyn Connector> = connector.clone();
    let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect());

    run_plan(&plan, &runtime, provisioning.inventory()).await?;

    let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    for expected in [
        format!("chown root:root {}", paths::DEFAULT_CONF_ROOT_PARENT),
        format!("chmod 755 {}", paths::DEFAULT_CONF_ROOT_PARENT),
        format!("chown root:example {}", context.paths.conf_root),
        format!("chmod 750 {}", context.paths.conf_root),
        format!("chown example:example {}", context.paths.maintenance_dir),
        format!("chmod 750 {}", context.paths.maintenance_dir),
    ] {
        assert!(commands.iter().any(|command| command == &expected), "missing `{expected}`: {commands:?}");
    }
    Ok(())
}

// Site setup must upload the backup passphrase as file content without embedding it in shell commands, apply all required numeric permission modes, and skip the passphrase upload plus its chown/chmod when the existing secret hash already matches. The recording connector's uploads and commands protect secret confidentiality and idempotent reprovisioning from command-line leakage or unnecessary changes to an intact secret.
#[tokio::test]
async fn site_setup_uploads_the_backup_passphrase_without_putting_it_in_shell_commands() -> Result<()> {
    let project = tempfile::tempdir()?;
    for (path, content) in [
        (names::INDEX_TEMPLATE, "{{ project_name }}"),
        (paths::TEMPLATE_CRON_BACKUP, "{{ backup_schedule }} root {{ bonesremote_path }}"),
        (names::ETCKEEPER_TEMPLATE, "#!/bin/sh\n"),
    ] {
        let path = project.path().join(paths::LOCAL_INFRA_TEMPLATES_DIR).join(path);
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
    let plan = prepare_site_setup(&context, &provisioning, &TemplateResolver::new(project.path()))?;
    let connector = Arc::new(RecordingConnector::default());
    let selected: Arc<dyn Connector> = connector.clone();
    let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect());
    run_plan(&plan, &runtime, provisioning.inventory()).await?;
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
    run_plan(&plan, &runtime, provisioning.inventory()).await?;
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
