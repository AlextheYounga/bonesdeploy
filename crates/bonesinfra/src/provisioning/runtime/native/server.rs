use std::path::Path;

use bonesdeploy_core::framework::RuntimeCapability;
use bonesdeploy_core::names;
use rustinfra::api::FileMode;
use rustinfra::operations::apt::{Packages, PackagesInput};
use rustinfra::operations::server::{Script, ScriptInput};
use rustinfra::operations::{DeployError, DeployHost, OperationId};
use serde_json::{Map, Value, json};

use super::{
    ensure_nginx_dirs, framework_template, log_directories, run_as_runtime, runtime_directory, shared_directories,
};
use crate::ProvisioningContext;
use crate::frameworks::{RuntimeInstaller, ServerPlan};
use crate::provisioning::operations::{escaped, named, shell};
use crate::provisioning::runtime::common::{require_service, template};

#[derive(Clone, Copy)]
pub(super) struct Assets<'a> {
    pub(super) nginx: &'a Path,
    pub(super) apparmor: &'a Path,
    pub(super) service: &'a Path,
    pub(super) project_service: &'a Path,
    pub(super) install_node: Option<&'a Path>,
}

pub(super) fn add(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    data: &Map<String, Value>,
    plan: &ServerPlan,
    assets: Assets<'_>,
) -> Result<(), DeployError> {
    install_runtimes(host, &plan.installers, assets.install_node)?;
    runtime_directory(host, context)?;
    log_directories(host, context)?;
    shared_directories(host, context, &plan.shared_directories)?;

    let profile_name = format!("bonesdeploy-{}-{}", context.project_name, plan.name);
    let mut profile_data = data.clone();
    profile_data.extend([
        (names::APPARMOR_PROFILE_NAME.to_owned(), json!(profile_name)),
        ("apparmor_runtime".to_owned(), json!(plan.name)),
        ("apparmor_exec_paths".to_owned(), json!(plan.exec_paths)),
        ("apparmor_writable_paths".to_owned(), json!(plan.writable_paths)),
        ("apparmor_network".to_owned(), json!(plan.apparmor_network)),
        ("apparmor_python".to_owned(), json!(plan.capabilities.contains(&RuntimeCapability::Python))),
        (
            "apparmor_shared_libraries".to_owned(),
            json!(plan.capabilities.contains(&RuntimeCapability::SharedLibraries)),
        ),
        (
            "apparmor_shared_environment".to_owned(),
            json!(plan.capabilities.contains(&RuntimeCapability::SharedEnvironment)),
        ),
    ]);
    let profile_path = context.paths.apparmor_profile(&plan.name);
    template(
        host,
        &format!("Deploy {} AppArmor profile", plan.name),
        assets.apparmor,
        &profile_path,
        profile_data,
        FileMode::from_bits(0o644),
    )?;
    shell(
        host,
        &format!("Load {} AppArmor profile", plan.name),
        &format!("apparmor_parser -r -T -W {}", escaped(&profile_path)?),
    )?;
    shell(
        host,
        &format!("Enforce {} AppArmor profile", plan.name),
        &format!("aa-enforce {}", escaped(&profile_name)?),
    )?;

    let mut service_data = data.clone();
    service_data.extend([
        ("runtime_name".to_owned(), json!(plan.name)),
        ("runtime_label".to_owned(), json!(plan.label)),
        ("runtime_exec".to_owned(), json!(plan.command)),
        (names::APPARMOR_PROFILE_NAME.to_owned(), json!(profile_name)),
        ("runtime_write_paths".to_owned(), json!(plan.writable_paths.join(" "))),
        (
            "runtime_address_families".to_owned(),
            json!(if plan.tcp_port.is_some() { names::AF_UNIX_INET } else { names::AF_UNIX }),
        ),
        ("runtime_condition_path".to_owned(), Value::Null),
    ]);
    template(
        host,
        &format!("Deploy {} systemd service", plan.name),
        assets.service,
        &context.paths.systemd_service(&plan.name),
        service_data,
        FileMode::from_bits(0o644),
    )?;
    require_service(host, context, &plan.name)?;
    for process in &plan.project_services {
        let mut process_data = data.clone();
        process_data.extend([
            ("runtime_name".to_owned(), json!(process.name)),
            ("runtime_label".to_owned(), json!(process.label)),
            ("runtime_exec".to_owned(), json!(process.command)),
            ("runtime_write_paths".to_owned(), json!(process.writable_paths.join(" "))),
            ("runtime_condition_path".to_owned(), json!(process.start_when)),
        ]);
        template(
            host,
            &format!("Deploy {} systemd service", process.name),
            assets.project_service,
            &context.paths.systemd_service(&process.name),
            process_data,
            FileMode::from_bits(0o644),
        )?;
        require_service(host, context, &process.name)?;
    }

    let proxy = plan.tcp_port.map_or_else(
        || format!("http://unix:{}:", plan.socket_path.as_deref().unwrap_or_default()),
        names::tcp_proxy_target,
    );
    let mut nginx_data = data.clone();
    nginx_data.insert(names::APP_PROXY_TARGET.to_owned(), json!(proxy));
    framework_template(
        host,
        "Deploy per-site app nginx config",
        assets.nginx,
        &context.paths.site_nginx_config,
        nginx_data,
        context,
        FileMode::from_bits(0o640),
    )?;
    ensure_nginx_dirs(host, context)?;
    run_as_runtime(
        host,
        context,
        "Validate nginx configuration with app config",
        &format!("nginx -t -c {}", escaped(&context.paths.site_nginx_config)?),
    )
}

fn install_runtimes(
    host: &mut DeployHost<'_>,
    installers: &[RuntimeInstaller],
    node_script: Option<&Path>,
) -> Result<(), DeployError> {
    for installer in installers {
        match installer {
            RuntimeInstaller::Node { version } => {
                let script = node_script.ok_or_else(|| DeployError::InconsistentOperation {
                    id: OperationId::new("missing-node-installer"),
                })?;
                host.add_stateful(
                    Script,
                    ScriptInput { source: script.to_path_buf(), arguments: vec![version.clone()] },
                    named(&format!("Install Node.js v{version}")),
                )?;
            }
            RuntimeInstaller::Python => install_packages(
                host,
                [
                    "build-essential",
                    "ca-certificates",
                    "libffi-dev",
                    "libpq-dev",
                    "libssl-dev",
                    "pkg-config",
                    "python3",
                    "python3-dev",
                    "python3-pip",
                    "python3-venv",
                ],
                "Install distribution Python and native package build dependencies",
            )?,
            RuntimeInstaller::Ruby => install_packages(
                host,
                [
                    "build-essential",
                    "default-libmysqlclient-dev",
                    "git",
                    "libpq-dev",
                    "libsqlite3-dev",
                    "pkg-config",
                    "ruby",
                    "ruby-bundler",
                    "ruby-dev",
                ],
                "Install distribution Ruby and native gem build dependencies",
            )?,
            RuntimeInstaller::Apt { packages } => {
                let mut input = PackagesInput::new(packages.clone());
                input.update = true;
                host.add_stateful(Packages, input, named("Install framework apt packages"))?;
            }
        }
    }
    Ok(())
}

fn install_packages(
    host: &mut DeployHost<'_>,
    packages: impl IntoIterator<Item = &'static str>,
    label: &str,
) -> Result<(), DeployError> {
    let mut input = PackagesInput::new(packages);
    input.update = true;
    host.add_stateful(Packages, input, named(label))?;
    Ok(())
}
