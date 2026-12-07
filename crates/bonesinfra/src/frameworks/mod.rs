use std::collections::BTreeMap;
use std::fs;
use std::path::{Component, Path};

use anyhow::{Context, Result, bail};
use bonesdeploy_core::framework::built_in;
use bonesdeploy_core::framework::{
    Command, Condition, Framework, FrameworkValue, Installer, Listener, Service, Variant, Web,
};
use bonesdeploy_core::{mise, names, paths};

use crate::ProvisioningContext;
use crate::shell_quote;

mod model;
pub use model::{PhpFpmPlan, ProjectServicePlan, RuntimeInstaller, RuntimePlan, ServerPlan};

/// Loads and interprets the project's installed framework definition.
///
/// # Errors
/// Returns an error for a missing or invalid definition, an unselected
/// variant, or values that cannot be converted into a native runtime plan.
pub fn plan(context: &ProvisioningContext, project_root: &Path) -> Result<RuntimePlan> {
    let definition = project_root.join(paths::LOCAL_INFRA_DIR).join("framework/framework.ron");
    if context.framework.is_empty() || context.framework == "custom" {
        if !definition.is_file() {
            return Ok(RuntimePlan::Custom);
        }
    }
    let source = fs::read_to_string(&definition)
        .with_context(|| format!("Installed framework definition {} is missing", definition.display()))?;
    let framework = Framework::from_ron(&source)?;
    if !context.framework.is_empty() && context.framework != framework.id {
        bail!(
            "bonesdeploy.toml selects framework {} but {} declares {}",
            context.framework,
            definition.display(),
            framework.id
        );
    }
    let values = Values::new(context, &framework);
    let variant = select_variant(&framework, &values)?;
    match &variant.web {
        Web::Static => Ok(RuntimePlan::Static { root: variant.web_root.clone() }),
        Web::Proxy { .. } => Ok(RuntimePlan::Server(server_plan(context, &framework, variant, &values)?)),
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
    let (tcp_port, socket_path, network) = match &service.listener {
        Listener::None => bail!("proxy service {} must declare a listener", service.name),
        Listener::Unix { name } => (
            None,
            Some(paths::joined(&context.paths.runtime_service_dir(&service.name), name)),
            "network unix stream,".to_owned(),
        ),
        Listener::Tcp { port } => (Some(values.port(port)?), None, "network inet stream,".to_owned()),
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
        apparmor_network: network,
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
                mise::validate_version(&version)?;
                Ok(match installer {
                    Installer::Node { .. } => RuntimeInstaller::Node { version },
                    Installer::PythonVersion { .. } => RuntimeInstaller::Python { version },
                    _ => RuntimeInstaller::Ruby { version },
                })
            }
            Installer::Python => {
                let has_selected_version = values.framework.question("python_version").is_some()
                    || values.framework.defaults.values.contains_key("python_version")
                    || values.context.extra.contains_key("python_version");
                let version = if has_selected_version {
                    values.string("python_version")?
                } else {
                    built_in::default_version(&values.context.framework, "python_version")?
                        .with_context(|| {
                            "framework definition installs Python without a version; set runtime.python_version in bonesdeploy.toml"
                        })?
                };
                mise::validate_version(&version)?;
                Ok(RuntimeInstaller::Python { version })
            }
            Installer::Ruby => {
                let version = values.string("ruby_version")?;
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

fn render_paths(
    service: &Service,
    renderer: &Renderer<'_>,
    context: &ProvisioningContext,
    executable: bool,
) -> Result<Vec<String>> {
    let paths = if executable { &service.executable_paths } else { &service.writable_paths };
    let rendered = paths.iter().map(|path| renderer.value(path)).collect::<Result<Vec<_>>>()?;
    validate_rendered_paths(&rendered, context)?;
    Ok(rendered)
}

fn validate_rendered_paths(paths: &[String], context: &ProvisioningContext) -> Result<()> {
    let allowed_roots = [
        context.paths.current.as_str(),
        context.paths.releases.as_str(),
        context.paths.shared.as_str(),
        context.paths.runtime_socket_dir.as_str(),
        context.paths.site_log_dir.as_str(),
        "/usr/bin",
        "/bin",
        &paths::joined(&context.paths.project_root, "runtimes"),
    ];
    for path in paths {
        if path.chars().any(|character| {
            !(character.is_ascii_alphanumeric() || matches!(character, '/' | '_' | '-' | '.' | '*' | '?'))
        }) || Path::new(path)
            .components()
            .any(|component| matches!(component, Component::ParentDir | Component::CurDir))
            || !allowed_roots.iter().any(|root| path == *root || path.starts_with(&format!("{root}/")))
        {
            bail!("resolved service path is outside supported runtime roots: {path}");
        }
    }
    Ok(())
}

struct Values<'a> {
    context: &'a ProvisioningContext,
    framework: &'a Framework,
    defaults: BTreeMap<String, FrameworkValue>,
}

impl<'a> Values<'a> {
    fn new(context: &'a ProvisioningContext, framework: &'a Framework) -> Self {
        let mut defaults = framework.defaults.values.clone();
        defaults.extend(framework.questions.iter().map(|question| (question.key.clone(), question.default_value())));
        Self { context, framework, defaults }
    }

    fn value(&self, key: &str) -> Result<FrameworkValue> {
        if key == names::NODE_VERSION {
            return Ok(FrameworkValue::String(self.context.node_version.clone()));
        }
        if let Some(value) = self.context.extra.get(key) {
            let value = match value {
                serde_json::Value::String(value) => FrameworkValue::String(value.clone()),
                serde_json::Value::Bool(value) => FrameworkValue::Bool(*value),
                serde_json::Value::Number(value) => FrameworkValue::Integer(
                    value.as_i64().with_context(|| format!("framework value {key} is outside the integer range"))?,
                ),
                _ => bail!("framework value {key} must be a string, boolean, or integer"),
            };
            if let Some(question) = self.framework.question(key) {
                question.validate_value(&value)?;
            }
            return Ok(value);
        }
        self.defaults.get(key).cloned().with_context(|| format!("framework value {key} is missing"))
    }

    fn string(&self, key: &str) -> Result<String> {
        match self.value(key)? {
            FrameworkValue::String(value) => Ok(value),
            _ => bail!("framework value {key} must be a string"),
        }
    }

    fn boolean(&self, key: &str) -> Result<bool> {
        match self.value(key)? {
            FrameworkValue::Bool(value) => Ok(value),
            _ => bail!("framework value {key} must be a boolean"),
        }
    }

    fn port(&self, key: &str) -> Result<u16> {
        match self.value(key)? {
            FrameworkValue::Integer(value) => {
                u16::try_from(value).ok().filter(|value| *value != 0).context("framework TCP port is invalid")
            }
            _ => bail!("framework value {key} must be an integer"),
        }
    }
}

struct Renderer<'a> {
    context: &'a ProvisioningContext,
    values: &'a Values<'a>,
    service: &'a Service,
    tcp_port: Option<u16>,
    socket_path: Option<&'a str>,
}

impl<'a> Renderer<'a> {
    fn command(&self, command: &Command) -> Result<String> {
        let executable = shell_quote::quote(&self.value(&command.executable)?)?;
        let arguments = command
            .arguments
            .iter()
            .map(|argument| self.value(argument).and_then(|value| Ok(shell_quote::quote(&value)?)))
            .collect::<Result<Vec<_>>>()?;
        let environment = command
            .environment
            .iter()
            .map(|(key, value)| {
                self.value(value)
                    .and_then(|value| Ok(shell_quote::quote(&value)?))
                    .map(|value| format!("{key}={value}"))
            })
            .collect::<Result<Vec<_>>>()?;
        let mut parts = vec!["/usr/bin/env".to_owned()];
        parts.extend(environment);
        parts.push(executable);
        parts.extend(arguments);
        Ok(parts.join(" "))
    }

    fn value(&self, template: &str) -> Result<String> {
        let mut rendered = template.to_owned();
        for (key, value) in [
            ("current", self.context.paths.current.clone()),
            ("releases", self.context.paths.releases.clone()),
            ("shared", self.context.paths.shared.clone()),
            ("runtime_dir", self.context.paths.runtime_service_dir(&self.service.name)),
            (
                "site_url",
                if self.context.domain.is_empty() {
                    "https://localhost".to_owned()
                } else {
                    format!("https://{}", self.context.domain)
                },
            ),
            ("site_logs", self.context.paths.site_log_dir.clone()),
            ("node", mise::site_binary(&self.context.paths.project_root, "node")),
            ("python", mise::site_binary(&self.context.paths.project_root, "python")),
            ("ruby", mise::site_binary(&self.context.paths.project_root, "ruby")),
            ("socket", self.socket_path.unwrap_or_default().to_owned()),
            ("port", self.tcp_port.map_or_else(String::new, |port| port.to_string())),
        ] {
            rendered = rendered.replace(&format!("{{{key}}}"), &value);
        }
        for question in &self.framework_questions() {
            let value = match self.values.value(question)? {
                FrameworkValue::String(value) => value,
                FrameworkValue::Bool(value) => value.to_string(),
                FrameworkValue::Integer(value) => value.to_string(),
            };
            rendered = rendered.replace(&format!("{{{question}}}"), &value);
        }
        Ok(rendered)
    }

    fn framework_questions(&self) -> Vec<String> {
        self.values
            .framework
            .questions
            .iter()
            .map(|question| question.key.clone())
            .chain(self.values.framework.defaults.values.keys().cloned())
            .collect()
    }
}
