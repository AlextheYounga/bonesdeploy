use std::path::Path;

use bonesdeploy_core::names;
use bonesdeploy_core::paths;
use rustinfra::api::FileMode;
use rustinfra::operations::apt::{Packages, PackagesInput};
use rustinfra::operations::files::{Download, DownloadInput};
use rustinfra::operations::server::{ScriptTemplate, ScriptTemplateInput};
use rustinfra::operations::systemd::ServiceInput;
use rustinfra::operations::{DeployError, DeployHost};
use serde_json::{Map, Value, json};

use super::{ensure_nginx_dirs, framework_template, log_directories, shared_directories};
use crate::ProvisioningContext;
use crate::frameworks::PhpFpmPlan;
use crate::provisioning::operations::{escaped, named, service, shell};
use crate::provisioning::runtime::common::{require_service, template};

/// Deploys the per-site nginx configuration for the PHP runtime and validates
/// it as the runtime user.
///
/// The configuration references the PHP-FPM socket but does not require the
/// pool to be running, so it can also be deployed before the backend is
/// upgraded, which is what the maintenance ingress upgrade does.
pub(super) fn add_ingress_config(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    data: &Map<String, Value>,
    plan: &PhpFpmPlan,
    nginx: &Path,
) -> Result<(), DeployError> {
    let socket = names::php_socket(&context.project_name, &plan.version);
    let mut nginx_data = data.clone();
    nginx_data.insert("php_fpm_socket_path".to_owned(), json!(socket));
    framework_template(
        host,
        "Deploy PHP framework per-site nginx config",
        nginx,
        &context.paths.site_nginx_config,
        nginx_data,
        context,
        FileMode::from_bits(0o640),
    )?;
    ensure_nginx_dirs(host, context)?;
    shell(
        host,
        "Validate nginx configuration with PHP config",
        &format!(
            "runuser -u {} -- nginx -t -c {}",
            escaped(&context.runtime_user)?,
            escaped(&context.paths.site_nginx_config)?
        ),
    )?;
    Ok(())
}

pub(super) fn add(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    data: &Map<String, Value>,
    plan: &PhpFpmPlan,
    nginx: &Path,
    service_template: &Path,
    php_pool: &Path,
    cleanup: &Path,
) -> Result<(), DeployError> {
    shared_directories(host, context, &plan.shared_directories)?;
    install_php(host, plan)?;
    log_directories(host, context)?;

    let pool = names::php_pool(&context.project_name, &plan.version);
    let socket = names::php_socket(&context.project_name, &plan.version);
    let cleanup_data =
        Map::from_iter([("project".to_owned(), json!(context.project_name)), ("current_pool".to_owned(), json!(pool))]);
    host.add_stateful(
        ScriptTemplate,
        ScriptTemplateInput { source: cleanup.to_path_buf(), arguments: Vec::new(), data: cleanup_data },
        named("Remove orphaned PHP-FPM pools from other PHP versions"),
    )?;
    let mut pool_data = data.clone();
    pool_data.extend([
        ("php_fpm_pool_name".to_owned(), json!(context.project_name)),
        ("php_fpm_socket_path".to_owned(), json!(socket)),
    ]);
    template(host, "Deploy PHP-FPM pool config", php_pool, &pool, pool_data, FileMode::from_bits(0o644))?;
    shell(host, "Validate PHP-FPM configuration", &format!("php-fpm{} --test", plan.version))?;
    let mut fpm = ServiceInput::new(format!("php{}-fpm", plan.version));
    fpm.enabled = Some(true);
    fpm.restarted = true;
    service(host, "Enable and restart PHP-FPM service", fpm)?;

    add_ingress_config(host, context, data, plan, nginx)?;

    for process in &plan.services {
        let mut service_data = data.clone();
        service_data.extend([
            (names::RUNTIME_NAME.to_owned(), json!(process.name)),
            (names::RUNTIME_LABEL.to_owned(), json!(process.label)),
            (names::RUNTIME_EXEC.to_owned(), json!(process.command)),
            (names::RUNTIME_WRITE_PATHS.to_owned(), json!(process.writable_paths.join(" "))),
            (names::RUNTIME_CONDITION_PATH.to_owned(), json!(process.start_when)),
        ]);
        template(
            host,
            &format!("Deploy {} systemd service", process.name),
            service_template,
            &context.paths.systemd_service(&process.name),
            service_data,
            FileMode::from_bits(0o644),
        )?;
        require_service(host, context, &process.name)?;
    }
    Ok(())
}

fn install_php(host: &mut DeployHost<'_>, plan: &PhpFpmPlan) -> Result<(), DeployError> {
    let mut prerequisites = PackagesInput::new(["apt-transport-https", "ca-certificates", "curl", "lsb-release"]);
    prerequisites.update = true;
    host.add_stateful(Packages, prerequisites, named("Install PHP repo prerequisites"))?;
    let keyring_package = paths::PHP_SURY_KEYRING_DOWNLOAD;
    host.add_stateful(
        Download,
        DownloadInput::new("https://packages.sury.org/debsuryorg-archive-keyring.deb", keyring_package),
        named("Download PHP repo keyring package"),
    )?;
    shell(host, "Install PHP repo keyring package", &format!("dpkg -i {}", escaped(keyring_package)?))?;
    shell(
        host,
        "Add PHP apt repository",
        &format!(
            ". /etc/os-release; printf 'deb [signed-by={}] https://packages.sury.org/php %s main\\n' \"$VERSION_CODENAME\" > /etc/apt/sources.list.d/php.list",
            paths::PHP_SURY_GPG_KEYRING,
        ),
    )?;
    let prefix = format!("php{}", plan.version);
    let mut packages = vec![format!("{prefix}-cli"), format!("{prefix}-fpm")];
    packages.extend(plan.extensions.iter().map(|extension| format!("{prefix}-{extension}")));
    packages.extend(plan.packages.iter().cloned());
    if plan.composer {
        packages.push("composer".to_owned());
    }
    let mut install = PackagesInput::new(packages);
    install.update = true;
    host.add_stateful(Packages, install, named(&format!("Install PHP {} runtime packages", plan.version)))?;
    Ok(())
}
