use anyhow::{Context, Result, bail};
use bonesdeploy_core::framework::built_in;
use bonesdeploy_core::framework::{Condition, Framework, Installer, Listener, Service, Variant, Web};
use bonesdeploy_core::{mise, names, paths};

use crate::ProvisioningContext;

mod model;
mod values;

pub use model::{PhpFpmPlan, ProjectServicePlan, RuntimeInstaller, RuntimePlan, ServerPlan};
use values::{Renderer, Values, render_paths, validate_rendered_paths};

/// Interprets the framework definition embedded in the provisioning context.
///
/// # Errors
/// Returns an error for a missing or invalid definition, an unselected
/// variant, or values that cannot be converted into a native runtime plan.
pub fn plan(context: &ProvisioningContext) -> Result<RuntimePlan> {
    let framework = context
        .framework_definition
        .as_ref()
        .with_context(|| format!("config.ron does not contain a definition for framework {}", context.framework))?;
    if !context.framework.is_empty() && context.framework != framework.id {
        bail!(
            "config.ron selects framework {} but its embedded definition declares {}",
            context.framework,
            framework.id
        );
    }
    let values = Values::new(context, framework);
    let variant = select_variant(framework, &values)?;
    match &variant.web {
        Web::Static => Ok(RuntimePlan::Static { root: variant.web_root.clone() }),
        Web::Proxy { .. } => Ok(RuntimePlan::Server(server_plan(context, framework, variant, &values)?)),
        Web::FastCgi { version, template } => {
            let version = values.string(version)?;
            validate_php_version(&version)?;
            if variant.install.iter().filter(|installer| matches!(installer, Installer::Php { .. })).count() != 1
                || variant
                    .install
                    .iter()
                    .any(|installer| !matches!(installer, Installer::Php { .. } | Installer::Apt { .. }))
            {
                bail!("FastCGI runtime supports one PHP installer and optional apt packages");
            }
            let installer = variant.install.iter().find_map(|installer| match installer {
                Installer::Php { version: installer_version, extensions, composer }
                    if values.string(installer_version).is_ok_and(|candidate| candidate == version) =>
                {
                    Some((extensions.clone(), *composer))
                }
                _ => None,
            });
            let (extensions, composer) = installer.context("FastCGI runtime requires a matching PHP installer")?;
            let services = variant
                .services
                .iter()
                .map(|service| project_service_plan(context, service, &values))
                .collect::<Result<_>>()?;
            Ok(RuntimePlan::PhpFpm(PhpFpmPlan {
                version,
                extensions,
                composer,
                packages: variant
                    .install
                    .iter()
                    .filter_map(|installer| match installer {
                        Installer::Apt { packages } => Some(packages.iter().cloned()),
                        _ => None,
                    })
                    .flatten()
                    .collect(),
                nginx_template: template.clone(),
                shared_directories: framework.shared.iter().map(|directory| directory.path.clone()).collect(),
                services,
            }))
        }
    }
}

fn validate_php_version(version: &str) -> Result<()> {
    let mut components = version.split('.');
    let valid = components.clone().count() == 2
        && components.all(|component| !component.is_empty() && component.bytes().all(|byte| byte.is_ascii_digit()));
    if !valid {
        bail!("PHP version must be a numeric major.minor version");
    }
    Ok(())
}

fn select_variant<'a>(framework: &'a Framework, values: &Values<'_>) -> Result<&'a Variant> {
    let selected = framework
        .variants
        .iter()
        .filter(|variant| match &variant.when {
            None => true,
            Some(Condition::Bool { key, equals }) => values.boolean(key).is_ok_and(|value| value == *equals),
        })
        .collect::<Vec<_>>();
    match selected.as_slice() {
        [variant] => Ok(variant),
        [] => bail!("framework configuration does not select a runtime variant"),
        _ => bail!("framework configuration selects more than one runtime variant"),
    }
}

fn server_plan(
    context: &ProvisioningContext,
    framework: &Framework,
    variant: &Variant,
    values: &Values<'_>,
) -> Result<ServerPlan> {
    let Web::Proxy { service: service_name, template } = &variant.web else {
        bail!("server runtime requires a proxy web declaration");
    };
    let service = variant
        .services
        .iter()
        .find(|candidate| candidate.name == *service_name)
        .context("proxy service disappeared after framework validation")?;
    let (tcp_port, socket_path) = match &service.listener {
        Listener::None => bail!("proxy service {} must declare a listener", service.name),
        Listener::Unix { name } => (None, Some(paths::joined(&context.paths.runtime_service_dir(&service.name), name))),
        Listener::Tcp { port } => (Some(values.port(port)?), None),
    };
    let installers = runtime_installers(variant, values)?;
    let renderer = Renderer { context, values, service, tcp_port, socket_path: socket_path.as_deref() };
    let command = renderer.command(&service.command)?;
    let exec_paths = service.executable_paths.iter().map(|path| renderer.value(path)).collect::<Result<Vec<_>>>()?;
    let writable_paths = service.writable_paths.iter().map(|path| renderer.value(path)).collect::<Result<Vec<_>>>()?;
    validate_rendered_paths(&exec_paths, context)?;
    validate_rendered_paths(&writable_paths, context)?;
    Ok(ServerPlan {
        name: service.name.clone(),
        label: service.label.clone(),
        installers,
        nginx_template: template.clone(),
        command,
        exec_paths,
        writable_paths,
        shared_directories: framework.shared.iter().map(|directory| directory.path.clone()).collect(),
        tcp_port,
        socket_path,
        capabilities: service.capabilities.clone(),
        project_services: variant
            .services
            .iter()
            .filter(|candidate| candidate.name != service.name)
            .map(|candidate| project_service_plan(context, candidate, values))
            .collect::<Result<_>>()?,
    })
}

fn runtime_installers(variant: &Variant, values: &Values<'_>) -> Result<Vec<RuntimeInstaller>> {
    variant
        .install
        .iter()
        .map(|installer| match installer {
            Installer::Node { version } | Installer::PythonVersion { version } | Installer::RubyVersion { version } => {
                let version = values.string(version)?;
                if matches!(installer, Installer::Node { .. }) {
                    mise::validate_node_version(&version)?;
                } else {
                    mise::validate_version(&version)?;
                }
                Ok(match installer {
                    Installer::Node { .. } => RuntimeInstaller::Node { version },
                    Installer::PythonVersion { .. } => RuntimeInstaller::Python { version },
                    _ => RuntimeInstaller::Ruby { version },
                })
            }
            Installer::Python => {
                let has_selected_version = values.framework.question(names::PYTHON_VERSION).is_some()
                    || values.framework.defaults.values.contains_key(names::PYTHON_VERSION)
                    || values.context.extra.contains_key(names::PYTHON_VERSION);
                let version = if has_selected_version {
                    values.string(names::PYTHON_VERSION)?
                } else {
                    built_in::default_version(&values.context.framework, names::PYTHON_VERSION)?
                        .with_context(|| {
                            "framework definition installs Python without a version; set framework.settings.python_version in infra/config.ron"
                        })?
                };
                mise::validate_version(&version)?;
                Ok(RuntimeInstaller::Python { version })
            }
            Installer::Ruby => {
                let version = values.string(names::RUBY_VERSION)?;
                mise::validate_version(&version)?;
                Ok(RuntimeInstaller::Ruby { version })
            }
            Installer::Apt { packages } => Ok(RuntimeInstaller::Apt { packages: packages.clone() }),
            Installer::Php { .. } => bail!("PHP installers require a FastCGI web runtime"),
        })
        .collect()
}

fn project_service_plan(
    context: &ProvisioningContext,
    service: &Service,
    values: &Values<'_>,
) -> Result<ProjectServicePlan> {
    let renderer = Renderer { context, values, service, tcp_port: None, socket_path: None };
    Ok(ProjectServicePlan {
        name: service.name.clone(),
        label: service.label.clone(),
        command: renderer.command(&service.command)?,
        exec_paths: render_paths(service, &renderer, context, true)?,
        writable_paths: render_paths(service, &renderer, context, false)?,
        start_when: service.start_when.clone(),
    })
}

/// Whether the selected runtime serves an application rather than static
/// files, so a runtime switch must hide the site behind the maintenance page.
///
/// Compose stacks always serve an application, even when their framework
/// package declares a static web root.
///
/// # Errors
/// Returns an error when the embedded framework definition cannot be
/// interpreted into a runtime plan.
pub fn serves_application(context: &ProvisioningContext) -> Result<bool> {
    if context.backend.is_docker() {
        return Ok(true);
    }
    Ok(!matches!(plan(context)?, RuntimePlan::Static { .. }))
}
