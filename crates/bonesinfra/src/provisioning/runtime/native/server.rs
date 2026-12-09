use std::path::Path;

use bonesdeploy_core::framework::RuntimeCapability;
use bonesdeploy_core::{mise, names};
use rustinfra::api::FileMode;
use rustinfra::operations::{DeployError, DeployHost};
use serde_json::{Map, Value, json};

use super::{
    ensure_nginx_dirs, framework_template, log_directories, run_as_runtime, runtime_directory, shared_directories,
};
use crate::ProvisioningContext;
use crate::frameworks::ServerPlan;
use crate::provisioning::operations::{escaped, shell};
use crate::provisioning::runtime::common::{require_service, template};

/// Outbound DNS/HTTP(S) and bounded resolver reads shared by current and
/// pre-existing native application template snapshots.
const APPARMOR_NETWORK_POLICY: &str = "\
network unix stream,
  network inet stream,
  network inet dgram,
  network inet6 stream,
  network inet6 dgram,
  /run/resolvconf/resolv.conf r,
  /run/systemd/resolve/stub-resolv.conf r,
  /run/systemd/resolve/resolv.conf r,
  /run/systemd/resolve/io.systemd.Resolve rw,";

#[derive(Clone, Copy)]
pub(super) struct Assets<'a> {
    pub(super) nginx: &'a Path,
    pub(super) apparmor: &'a Path,
    pub(super) service: &'a Path,
    pub(super) project_service: &'a Path,
}

pub(super) fn add(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    data: &Map<String, Value>,
    plan: &ServerPlan,
    assets: Assets<'_>,
) -> Result<(), DeployError> {
    runtime_directory(host, context)?;
    log_directories(host, context)?;
    shared_directories(host, context, &plan.shared_directories)?;

    let profile_name = format!("bonesdeploy-{}-{}", context.project_name, plan.name);
    let mut profile_data = data.clone();
    profile_data.extend([
        (names::APPARMOR_PROFILE_NAME.to_owned(), json!(profile_name)),
        ("apparmor_runtime".to_owned(), json!(plan.name)),
        ("apparmor_exec_paths".to_owned(), json!(plan.exec_paths)),
        (
            "apparmor_managed_runtimes".to_owned(),
            json!(
                plan.installers
                    .iter()
                    .filter_map(|installer| installer.managed_runtime())
                    .map(|(tool, version)| json!({
                        "root": mise::runtime_root(tool, version),
                        "executable": mise::runtime_binary(tool, version),
                    }))
                    .collect::<Vec<_>>()
            ),
        ),
        ("apparmor_writable_paths".to_owned(), json!(plan.writable_paths)),
        ("apparmor_network".to_owned(), json!(APPARMOR_NETWORK_POLICY)),
        ("apparmor_python".to_owned(), json!(plan.capabilities.contains(&RuntimeCapability::Python))),
        (
            "apparmor_shared_libraries".to_owned(),
            json!(plan.capabilities.contains(&RuntimeCapability::SharedLibraries)),
        ),
        (
            "apparmor_shared_environment".to_owned(),
            json!(plan.capabilities.contains(&RuntimeCapability::SharedEnvironment)),
        ),
        (
            "apparmor_node_native_addons".to_owned(),
            json!(plan.capabilities.contains(&RuntimeCapability::NodeNativeAddons)),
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
        (names::RUNTIME_NAME.to_owned(), json!(plan.name)),
        (names::RUNTIME_LABEL.to_owned(), json!(plan.label)),
        (names::RUNTIME_EXEC.to_owned(), json!(plan.command)),
        (names::APPARMOR_PROFILE_NAME.to_owned(), json!(profile_name)),
        (names::RUNTIME_WRITE_PATHS.to_owned(), json!(plan.writable_paths.join(" "))),
        ("runtime_address_families".to_owned(), json!(names::AF_UNIX_INET_INET6)),
        (names::RUNTIME_CONDITION_PATH.to_owned(), Value::Null),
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
            (names::RUNTIME_NAME.to_owned(), json!(process.name)),
            (names::RUNTIME_LABEL.to_owned(), json!(process.label)),
            (names::RUNTIME_EXEC.to_owned(), json!(process.command)),
            (names::RUNTIME_WRITE_PATHS.to_owned(), json!(process.writable_paths.join(" "))),
            (names::RUNTIME_CONDITION_PATH.to_owned(), json!(process.start_when)),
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

    add_ingress_config(host, context, data, plan, assets.nginx)
}

/// Deploys the per-site nginx configuration for the application runtime and
/// validates it as the runtime user.
pub(super) fn add_ingress_config(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    data: &Map<String, Value>,
    plan: &ServerPlan,
    nginx: &Path,
) -> Result<(), DeployError> {
    let proxy = plan.tcp_port.map_or_else(
        || format!("http://unix:{}:", plan.socket_path.as_deref().unwrap_or_default()),
        names::tcp_proxy_target,
    );
    let mut nginx_data = data.clone();
    nginx_data.insert(names::APP_PROXY_TARGET.to_owned(), json!(proxy));
    framework_template(
        host,
        "Deploy per-site app nginx config",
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
        "Validate nginx configuration with app config",
        &format!("nginx -t -c {}", escaped(&context.paths.site_nginx_config)?),
    )
}
