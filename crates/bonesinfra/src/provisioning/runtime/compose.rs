use bonesdeploy_core::{artifact::COMPOSE_BASE_FILES, names, paths};

use std::io::Error;
use std::path::{Path, PathBuf};

use anyhow::Result;
use rustinfra::api::FileMode;
use rustinfra::connectors::Connector;
use rustinfra::facts::server::LinuxDistribution;
use rustinfra::facts::{FactExecutor, FactOptions};
use rustinfra::operations::apt::{Packages, PackagesInput};
use rustinfra::operations::files::{DirectoryInput, Download, DownloadInput, Template, TemplateInput};
use rustinfra::operations::systemd::{DaemonReload, DaemonReloadInput, ServiceInput};
use rustinfra::operations::{DeployError, DeployHost, StatefulOperation, StatefulOperationFuture};
use serde_json::{Map, Value, json};

use super::super::operations::{directory, named, service, shell, template};
use super::common::{self, require_service};
use crate::{ProvisioningContext, TemplateResolver};

pub(super) struct Assets {
    service: PathBuf,
    pub(super) nginx: PathBuf,
    docker_source: PathBuf,
    pub(super) common: common::Assets,
}

impl Assets {
    pub(super) fn resolve(templates: &TemplateResolver) -> Result<Self> {
        Ok(Self {
            service: templates.resolve(paths::TEMPLATE_SYSTEMD_COMPOSE)?,
            nginx: templates.resolve(paths::TEMPLATE_NGINX_COMPOSE_SITE)?,
            docker_source: templates.resolve(paths::TEMPLATE_APT_DOCKER_SOURCES)?,
            common: common::Assets::resolve(templates)?,
        })
    }
}

#[derive(Clone, Debug)]
struct DockerRepositoryInput {
    source: PathBuf,
}

#[derive(Clone, Copy, Debug, Default)]
struct DockerRepository;

impl StatefulOperation for DockerRepository {
    type Input = DockerRepositoryInput;

    fn name(&self) -> &'static str {
        "bonesinfra.docker_repository"
    }

    fn is_idempotent(&self) -> bool {
        true
    }

    fn commands<'a>(
        &'a self,
        input: &'a Self::Input,
        connector: &'a dyn Connector,
        fact_options: &'a FactOptions,
    ) -> StatefulOperationFuture<'a> {
        Box::pin(async move {
            let info = FactExecutor::new(connector, fact_options).get(&LinuxDistribution, &()).await?;
            let distribution = info
                .release_meta
                .get("ID")
                .filter(|value| matches!(value.as_str(), "debian" | "ubuntu"))
                .ok_or_else(|| Error::other("Docker repository requires Debian or Ubuntu"))?;
            let codename = info
                .release_meta
                .get("CODENAME")
                .filter(|value| !value.is_empty())
                .ok_or_else(|| Error::other("host distribution codename is unavailable"))?;

            let mut key = DownloadInput::new(
                format!("https://download.docker.com/linux/{distribution}/gpg"),
                paths::DOCKER_APT_GPG_KEY,
            );
            key.user = Some("root".to_owned());
            key.group = Some("root".to_owned());
            key.mode = FileMode::from_bits(0o644);
            let mut commands = Download.commands(&key, connector, fact_options).await?;

            let mut source = TemplateInput::new(&input.source, paths::DOCKER_APT_SOURCES);
            source.data = Map::from_iter([
                ("distribution".to_owned(), json!(distribution)),
                ("codename".to_owned(), json!(codename)),
            ]);
            source.user = Some("root".to_owned());
            source.group = Some("root".to_owned());
            source.mode = FileMode::from_bits(0o644);
            commands.extend(Template.commands(&source, connector, fact_options).await?);
            Ok(commands)
        })
    }
}

pub(super) fn add_install(host: &mut DeployHost<'_>, assets: &Assets) -> Result<(), DeployError> {
    install_docker(host, &assets.docker_source)
}

/// Deploys the per-site nginx configuration proxying to the Compose stack.
///
/// The maintenance ingress upgrade reuses it to bring a stale site's ingress
/// current before the switch.
pub(super) fn add_ingress_config(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    data: &Map<String, Value>,
    nginx: &Path,
) -> Result<(), DeployError> {
    let Some(port) = context.compose_port else { return Ok(()) };
    let mut nginx_data = data.clone();
    nginx_data.insert(names::APP_PROXY_TARGET.to_owned(), json!(names::tcp_proxy_target(port)));
    let mut site_nginx = TemplateInput::new(nginx, &context.paths.site_nginx_config);
    site_nginx.data = nginx_data;
    site_nginx.user = Some("root".to_owned());
    site_nginx.group = Some(context.runtime_group.clone());
    site_nginx.mode = FileMode::from_bits(0o640);
    template(host, "Deploy per-site app nginx config", site_nginx)?;
    Ok(())
}

pub(super) fn add_configuration(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    data: &Map<String, Value>,
    assets: &Assets,
) -> Result<(), DeployError> {
    remove_stale_runtime(host, context)?;
    if context.compose_port.is_some() {
        common::setup(host, context, data, &assets.common, true)?;
    } else {
        common::ensure_conf_root(host, context)?;
        common::template(
            host,
            "Deploy site systemd target",
            &assets.common.site_target,
            &context.paths.systemd_site_target,
            data.clone(),
            FileMode::from_bits(0o644),
        )?;
    }
    let mut compose_data = data.clone();
    compose_data.insert("compose_base_files".to_owned(), json!(COMPOSE_BASE_FILES));
    common::template(
        host,
        "Deploy Compose runtime service",
        &assets.service,
        &context.paths.systemd_service("compose"),
        compose_data,
        FileMode::from_bits(0o644),
    )?;
    require_service(host, context, "compose")?;
    add_ingress_config(host, context, data, &assets.nginx)?;
    Ok(())
}

pub(super) fn finish(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    assets: &Assets,
) -> Result<(), DeployError> {
    if context.compose_port.is_some() {
        common::finish(host, context, &assets.common)
    } else {
        common::enable_site_target(host, context)
    }
}

fn install_docker(host: &mut DeployHost<'_>, docker_source: &Path) -> Result<(), DeployError> {
    let mut prerequisites = PackagesInput::new(["ca-certificates", "curl"]);
    prerequisites.update = true;
    host.add_stateful(Packages, prerequisites, named("Install Docker repository prerequisites"))?;
    let mut keyring = DirectoryInput::new(names::APT_KEYRINGS);
    keyring.user = Some("root".to_owned());
    keyring.group = Some("root".to_owned());
    keyring.mode = FileMode::from_bits(0o755);
    directory(host, "Ensure APT keyring directory exists", keyring)?;
    host.add_stateful(
        DockerRepository,
        DockerRepositoryInput { source: docker_source.to_path_buf() },
        named("Install Docker package repository"),
    )?;
    let mut conflicts = PackagesInput::new(["docker.io", "docker-compose", "podman-docker", "containerd", "runc"]);
    conflicts.present = false;
    host.add_stateful(Packages, conflicts, named("Remove packages that conflict with Docker Engine"))?;
    let mut docker = PackagesInput::new([
        "docker-ce",
        "docker-ce-cli",
        "containerd.io",
        "docker-buildx-plugin",
        "docker-compose-plugin",
    ]);
    docker.update = true;
    host.add_stateful(Packages, docker, named("Install Docker Engine and Compose plugin"))?;
    let mut docker_service = ServiceInput::new("docker");
    docker_service.enabled = Some(true);
    service(host, "Enable Docker Engine", docker_service)?;
    shell(host, "Verify Docker Compose plugin", "docker compose version >/dev/null")
}

fn remove_stale_runtime(host: &mut DeployHost<'_>, context: &ProvisioningContext) -> Result<(), DeployError> {
    let names = [
        "docker",
        "nginx",
        "worker",
        "django",
        "gunicorn",
        "hono",
        "next",
        "nuxt",
        "puma",
        "rails",
        "sveltekit",
        "vue",
    ];
    let units = names.iter().map(|name| names::service_unit(&context.project_name, name)).collect::<Vec<_>>().join(" ");
    shell(
        host,
        "Stop stale managed native runtime services",
        &format!("systemctl disable --now {units} 2>/dev/null || true"),
    )?;
    let files = names
        .iter()
        .flat_map(|name| [context.paths.systemd_service(name), context.paths.systemd_service_requirement(name)])
        .collect::<Vec<_>>()
        .join(" ");
    shell(
        host,
        "Remove stale managed native runtime files",
        &format!(
            "rm -f -- {files} {} {} {}",
            context.paths.site_nginx_config, context.paths.nginx_site_available, context.paths.nginx_site_enabled
        ),
    )?;
    shell(
        host,
        "Remove stale PHP Docker artifacts",
        &format!(
            "rm -rf -- {}/{project}; rm -f -- /etc/php/*/fpm/pool.d/{project}.conf /run/php/php*-fpm-{project}.sock",
            paths::BONESDEPLOY_RUNTIME_IMAGES_ROOT,
            project = context.project_name,
        ),
    )?;
    host.add_with_options(
        DaemonReload,
        DaemonReloadInput::default(),
        named("Reload systemd after stale runtime removal"),
    )?;
    let mut nginx = ServiceInput::new("nginx");
    nginx.running = None;
    nginx.reloaded = true;
    service(host, "Reload nginx after stale ingress removal", nginx)?;
    Ok(())
}
