#![allow(
    clippy::too_many_arguments,
    reason = "framework operation registrars keep runtime paths, assets, and permissions explicit"
)]

mod languages;
mod php_fpm;
mod server;

use std::path::{Path, PathBuf};

use anyhow::Result;
use bonesdeploy_core::paths;
use rustinfra::api::FileMode;
use rustinfra::operations::files::{DirectoryInput, TemplateInput};
use rustinfra::operations::{DeployError, DeployHost, OperationId};
use serde_json::{Map, Value, json};

use super::super::operations::{directory as add_directory, escaped, shell, template as add_template};
use crate::frameworks::RuntimePlan;
use crate::{ProvisioningContext, TemplateResolver};

const RUNTIME_COMMAND_PATH: &str = "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin";

pub(super) enum Assets {
    Custom,
    Static {
        nginx: PathBuf,
    },
    Server {
        nginx: PathBuf,
        apparmor: PathBuf,
        service: PathBuf,
        project_service: PathBuf,
        install_mise: Option<PathBuf>,
    },
    PhpFpm {
        nginx: PathBuf,
        service: PathBuf,
        php_pool: PathBuf,
        cleanup_pools: PathBuf,
    },
}

impl Assets {
    pub(super) fn resolve(templates: &TemplateResolver, plan: &RuntimePlan) -> Result<Self> {
        Ok(match plan {
            RuntimePlan::Custom => Self::Custom,
            RuntimePlan::Static { .. } => Self::Static { nginx: templates.resolve(paths::TEMPLATE_NGINX_STATIC_SITE)? },
            RuntimePlan::Server(server) => Self::Server {
                nginx: match &server.nginx_template {
                    Some(template) => templates.resolve_framework(template)?,
                    None => templates.resolve(paths::TEMPLATE_NGINX_APP_SITE)?,
                },
                apparmor: templates.resolve(paths::TEMPLATE_APPARMOR_APP)?,
                service: templates.resolve(paths::TEMPLATE_SYSTEMD_APP)?,
                project_service: templates.resolve(paths::TEMPLATE_SYSTEMD_PROJECT)?,
                install_mise: server
                    .installers
                    .iter()
                    .any(|installer| installer.managed_runtime().is_some())
                    .then(|| templates.resolve(paths::ASSET_INSTALL_MISE_RUNTIME))
                    .transpose()?,
            },
            RuntimePlan::PhpFpm(plan) => Self::PhpFpm {
                nginx: match &plan.nginx_template {
                    Some(template) => templates.resolve_framework(template)?,
                    None => templates.resolve(paths::TEMPLATE_NGINX_PHP_SITE)?,
                },
                service: templates.resolve(paths::TEMPLATE_SYSTEMD_PROJECT)?,
                php_pool: templates.resolve(paths::TEMPLATE_PHP_FPM_POOL)?,
                cleanup_pools: templates.resolve(paths::TEMPLATE_SCRIPTS_CLEANUP_ORPHANED_PHP_POOLS)?,
            },
        })
    }
}

pub(super) fn add_runtimes(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    plan: &RuntimePlan,
    assets: &Assets,
) -> Result<(), DeployError> {
    match (plan, assets) {
        (RuntimePlan::Server(plan), Assets::Server { install_mise, .. }) => {
            languages::add(host, context, &plan.installers, install_mise.as_deref())
        }
        _ => Ok(()),
    }
}

pub(super) fn add(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    template_data: &Map<String, Value>,
    plan: &RuntimePlan,
    assets: &Assets,
) -> Result<(), DeployError> {
    match (plan, assets) {
        (RuntimePlan::Custom, Assets::Custom) => Ok(()),
        (RuntimePlan::Static { root }, Assets::Static { nginx }) => {
            add_static(host, context, template_data, root, nginx)
        }
        (RuntimePlan::Server(plan), Assets::Server { nginx, apparmor, service, project_service, .. }) => server::add(
            host,
            context,
            template_data,
            plan,
            server::Assets { nginx, apparmor, service, project_service },
        ),
        (RuntimePlan::PhpFpm(plan), Assets::PhpFpm { nginx, service, php_pool, cleanup_pools }) => {
            php_fpm::add(host, context, template_data, plan, nginx, service, php_pool, cleanup_pools)
        }
        _ => Err(DeployError::InconsistentOperation { id: OperationId::new("framework-plan-assets-mismatch") }),
    }
}

/// Deploys the per-site nginx configuration and validates it, without touching
/// backend services or restarting anything.
///
/// The maintenance ingress upgrade uses this to bring a site provisioned
/// before maintenance mode up to the current ingress contract before the
/// switch, reusing the exact configuration the switch itself would deploy.
pub(super) fn add_ingress_config(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    template_data: &Map<String, Value>,
    plan: &RuntimePlan,
    assets: &Assets,
) -> Result<(), DeployError> {
    match (plan, assets) {
        (RuntimePlan::Static { root }, Assets::Static { nginx }) => {
            add_static(host, context, template_data, root, nginx)
        }
        (RuntimePlan::Server(plan), Assets::Server { nginx, .. }) => {
            server::add_ingress_config(host, context, template_data, plan, nginx)
        }
        (RuntimePlan::PhpFpm(plan), Assets::PhpFpm { nginx, .. }) => {
            php_fpm::add_ingress_config(host, context, template_data, plan, nginx)
        }
        _ => Err(DeployError::InconsistentOperation { id: OperationId::new("framework-plan-assets-mismatch") }),
    }
}

fn add_static(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    data: &Map<String, Value>,
    root: &str,
    nginx: &Path,
) -> Result<(), DeployError> {
    runtime_directory(host, context)?;
    let mut nginx_data = data.clone();
    nginx_data.insert("static_root".to_owned(), json!(root));
    framework_template(
        host,
        "Deploy per-site static nginx config",
        nginx,
        &context.paths.site_nginx_config,
        nginx_data,
        context,
        FileMode::from_bits(0o640),
    )?;
    ensure_nginx_dirs(host, context)?;
    run_as_runtime(
        host,
        context,
        "Validate nginx configuration with static config",
        &format!("nginx -t -c {}", escaped(&context.paths.site_nginx_config)?),
    )
}

fn runtime_directory(host: &mut DeployHost<'_>, context: &ProvisioningContext) -> Result<(), DeployError> {
    directory(
        host,
        "Ensure runtime socket directory exists",
        &context.paths.runtime_socket_dir,
        context,
        FileMode::from_bits(0o711),
    )
}

fn log_directories(host: &mut DeployHost<'_>, context: &ProvisioningContext) -> Result<(), DeployError> {
    let mut root = DirectoryInput::new(paths::BONESDEPLOY_LOG_ROOT);
    root.user = Some("root".to_owned());
    root.group = Some("root".to_owned());
    root.mode = FileMode::from_bits(0o755);
    add_directory(host, "Ensure BonesDeploy log root exists", root)?;
    directory(
        host,
        "Ensure per-project log directory exists",
        &context.paths.site_log_dir,
        context,
        FileMode::from_bits(0o750),
    )
}

fn shared_directories(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    paths: &[String],
) -> Result<(), DeployError> {
    for path in paths {
        directory(
            host,
            &format!("Ensure shared directory {path}"),
            &paths::joined(&context.paths.shared, path),
            context,
            FileMode::from_bits(0o770),
        )?;
    }
    Ok(())
}

fn ensure_nginx_dirs(host: &mut DeployHost<'_>, context: &ProvisioningContext) -> Result<(), DeployError> {
    directory(
        host,
        "Ensure runtime socket directory exists before nginx validation",
        &context.paths.runtime_socket_dir,
        context,
        FileMode::from_bits(0o711),
    )?;
    directory(
        host,
        "Ensure nginx runtime directory exists before nginx validation",
        &context.paths.runtime_nginx_dir,
        context,
        FileMode::from_bits(0o711),
    )
}

fn directory(
    host: &mut DeployHost<'_>,
    name: &str,
    path: &str,
    context: &ProvisioningContext,
    mode: Option<FileMode>,
) -> Result<(), DeployError> {
    let mut input = DirectoryInput::new(path);
    input.user = Some(context.runtime_user.clone());
    input.group = Some(context.runtime_group.clone());
    input.mode = mode;
    add_directory(host, name, input)
}

fn framework_template(
    host: &mut DeployHost<'_>,
    name: &str,
    source: &Path,
    destination: &str,
    data: Map<String, Value>,
    context: &ProvisioningContext,
    mode: Option<FileMode>,
) -> Result<(), DeployError> {
    let mut input = TemplateInput::new(source, destination);
    input.data = data;
    input.user = Some("root".to_owned());
    input.group = Some(context.runtime_group.clone());
    input.mode = mode;
    add_template(host, name, input)
}

fn run_as_runtime(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    name: &str,
    command: &str,
) -> Result<(), DeployError> {
    shell(
        host,
        name,
        &format!(
            "runuser -u {} -- sh -lc {}",
            escaped(&context.runtime_user)?,
            escaped(&format!(
                "cd {} && HOME=$(getent passwd {} | cut -d: -f6) XDG_CONFIG_HOME=$HOME/.config PATH={RUNTIME_COMMAND_PATH} {command}",
                context.paths.current, context.runtime_user,
            ))?
        ),
    )
}
