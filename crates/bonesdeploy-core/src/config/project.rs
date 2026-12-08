use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use super::file::atomic_write;
use super::local_env::{LoadedLocal, load_sensitive_environment};
use super::model::{App, Backup, Bones, Build, Runtime, RuntimeBackend, parse_port, validate_host, validate_runtime};
use super::validation::{validate_domain, validate_email, validate_project_name};
use crate::framework::{DEFINITION_PATH, Framework, FrameworkValue};
use crate::names::NODE_VERSION;
use crate::paths;
use ron::ser::{PrettyConfig, to_string_pretty};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Config {
    schema: u16,
    framework: Framework,
    deployment: Deployment,
}

impl Default for Config {
    fn default() -> Self {
        Self { schema: 1, framework: Framework::custom(), deployment: Deployment::default() }
    }
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct Deployment {
    app: ProjectApp,
    runtime: ProjectRuntime,
    build: ProjectBuild,
    backup: ProjectBackup,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct ProjectRuntime {
    backend: RuntimeBackend,
    #[serde(skip_serializing)]
    template: String,
    #[serde(skip_serializing)]
    web_root: String,
    #[serde(skip_serializing)]
    node_version: String,
    #[serde(skip_serializing)]
    permissions: Option<serde_json::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    compose_port: Option<u16>,
    compose_wait_timeout: u16,
    #[serde(skip_serializing)]
    extra: BTreeMap<String, serde_json::Value>,
}

impl Default for ProjectRuntime {
    fn default() -> Self {
        let runtime = Runtime::default();
        Self::from(runtime)
    }
}

impl From<Runtime> for ProjectRuntime {
    fn from(runtime: Runtime) -> Self {
        Self {
            backend: runtime.backend,
            template: runtime.template,
            web_root: runtime.web_root,
            node_version: runtime.node_version,
            permissions: runtime.permissions,
            compose_port: runtime.compose_port,
            compose_wait_timeout: runtime.compose_wait_timeout,
            extra: runtime.extra,
        }
    }
}

impl From<ProjectRuntime> for Runtime {
    fn from(runtime: ProjectRuntime) -> Self {
        Self {
            backend: runtime.backend,
            template: runtime.template,
            web_root: runtime.web_root,
            node_version: runtime.node_version,
            permissions: runtime.permissions,
            compose_port: runtime.compose_port,
            compose_wait_timeout: runtime.compose_wait_timeout,
            extra: runtime.extra,
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct ProjectApp {
    project_name: String,
    ssh_user: String,
    port: String,
    branch: String,
    releases_keep: usize,
}

impl Default for ProjectApp {
    fn default() -> Self {
        let app = App::default();
        Self {
            project_name: app.project_name,
            ssh_user: app.ssh_user,
            port: app.port,
            branch: app.branch,
            releases_keep: app.releases_keep,
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct ProjectBackup {
    schedule: String,
    retention_days: u16,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct ProjectBuild {
    timeout_seconds: u64,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    env: BTreeMap<String, String>,
}

impl Default for ProjectBuild {
    fn default() -> Self {
        Self { timeout_seconds: Build::default().timeout_seconds, env: BTreeMap::new() }
    }
}

impl Default for ProjectBackup {
    fn default() -> Self {
        let backup = Backup::default();
        Self { schedule: backup.schedule, retention_days: backup.retention_days }
    }
}

impl From<&Bones> for Config {
    fn from(config: &Bones) -> Self {
        let mut framework = config.framework.clone().unwrap_or_else(Framework::custom);
        framework.settings = config
            .runtime
            .extra
            .iter()
            .filter_map(|(key, value)| {
                let value = match value {
                    serde_json::Value::String(value) => FrameworkValue::String(value.clone()),
                    serde_json::Value::Bool(value) => FrameworkValue::Bool(*value),
                    serde_json::Value::Number(value) => FrameworkValue::Integer(value.as_i64()?),
                    _ => return None,
                };
                Some((key.clone(), value))
            })
            .collect();
        framework.settings.insert(NODE_VERSION.to_owned(), FrameworkValue::String(config.runtime.node_version.clone()));
        Self {
            schema: 1,
            framework,
            deployment: Deployment {
                app: ProjectApp {
                    project_name: config.project_name.clone(),
                    ssh_user: config.ssh_user.clone(),
                    port: config.port.clone(),
                    branch: config.branch.clone(),
                    releases_keep: config.releases_keep,
                },
                runtime: ProjectRuntime::from(config.runtime.clone()),
                build: ProjectBuild { timeout_seconds: config.build.timeout_seconds, env: config.build.env.clone() },
                backup: ProjectBackup {
                    schedule: config.backup.schedule.clone(),
                    retention_days: config.backup.retention_days,
                },
            },
        }
    }
}

impl Config {
    fn into_bones(self) -> Result<Bones> {
        let project_name = self.deployment.app.project_name.clone();
        let mut runtime: Runtime = self.deployment.runtime.into();
        {
            runtime.template = self.framework.id.clone();
            runtime.extra = self
                .framework
                .settings
                .iter()
                .map(|(key, value)| {
                    let value = match value {
                        FrameworkValue::String(value) => serde_json::Value::String(value.clone()),
                        FrameworkValue::Bool(value) => serde_json::Value::Bool(*value),
                        FrameworkValue::Integer(value) => serde_json::json!(value),
                    };
                    (key.clone(), value)
                })
                .collect();
            runtime.web_root = self.framework.selected_variant()?.web_root.clone();
            runtime.node_version = match self.framework.settings.get(NODE_VERSION) {
                Some(FrameworkValue::String(version)) => version.clone(),
                _ => self.framework.defaults.node_version.clone().unwrap_or_else(super::model::default_node_version),
            };
        }
        Ok(Bones {
            framework: Some(self.framework),
            app: App {
                project_root: paths::default_project_root_for(&project_name),
                project_name,
                ssh_user: self.deployment.app.ssh_user,
                port: self.deployment.app.port,
                branch: self.deployment.app.branch,
                releases_keep: self.deployment.app.releases_keep,
                ..App::default()
            },
            runtime,
            build: Build { timeout_seconds: self.deployment.build.timeout_seconds, env: self.deployment.build.env },
            backup: Backup {
                schedule: self.deployment.backup.schedule,
                retention_days: self.deployment.backup.retention_days,
                ..Backup::default()
            },
        })
    }
}

/// Loads committed project configuration and overlays local sensitive values
/// from the project-root `.env` file.
///
/// # Errors
/// Returns an error when either file cannot be read or contains invalid values.
pub fn load(path: &Path) -> Result<Bones> {
    Ok(load_local(path)?.environment)
}

/// Loads project configuration while retaining application-owned `.env` values.
///
/// # Errors
/// Returns an error when either file cannot be read or contains invalid values.
pub fn load_local(path: &Path) -> Result<LoadedLocal> {
    let content = fs::read_to_string(path).with_context(|| format!("Failed to read {}", path.display()))?;
    reject_previous_layout_files(path)?;
    let mut config = parse_project(&content).with_context(|| format!("Failed to parse {}", path.display()))?;
    let env_path = project_root(path).join(paths::DOT_ENV);
    let applications = load_sensitive_environment(&mut config, &env_path)?;
    validate_host(&config.host)?;
    if !config.domain.is_empty() {
        validate_domain(&config.domain)?;
    }
    if !config.email.is_empty() {
        validate_email(&config.email)?;
    }
    Ok(LoadedLocal { environment: config, applications })
}

/// Parses committed project configuration from `config.ron` content.
///
/// Machine-local values in `.env` are not applied, so the result is exactly
/// what the committed file declares. This is also the validation used for the
/// synchronized remote snapshot.
///
/// # Errors
/// Returns an error when the content is malformed or contains invalid values.
pub fn parse_project(content: &str) -> Result<Bones> {
    let project: Config = ron::from_str(content)?;
    if project.schema != 1 {
        bail!("Unsupported config.ron schema {}", project.schema);
    }
    project.framework.validate()?;
    let config = project.into_bones()?;
    validate_project_name(&config.project_name)?;
    parse_port(&config.port)?;
    if config.releases_keep == 0 {
        bail!("releases_keep must be at least 1");
    }
    validate_runtime(&config.runtime)?;
    super::build_env::validate_entries(&config.build.env)?;
    Ok(config)
}

fn reject_previous_layout_files(config_path: &Path) -> Result<()> {
    let root = project_root(config_path);
    for (previous_file, replacement) in [
        (paths::LEGACY_PROJECT_CONFIG_JSON, paths::CONFIG_FILE),
        (paths::LEGACY_BUILD_ENV_FILE, "deployment.build.env in config.ron"),
        (DEFINITION_PATH, "the framework field in config.ron"),
    ] {
        if root.join(previous_file).exists() {
            bail!(
                "Previous project file `{previous_file}` is unsupported; store its settings in {replacement} and remove the old file"
            );
        }
    }
    Ok(())
}

fn project_root(config_path: &Path) -> &Path {
    let parent = config_path.parent().unwrap_or_else(|| Path::new("."));
    if parent.file_name().is_some_and(|name| name == paths::LOCAL_INFRA_DIR) {
        parent.parent().unwrap_or_else(|| Path::new("."))
    } else {
        parent
    }
}

/// Serializes the committed portion of project configuration as `config.ron`.
///
/// Machine-local values such as the host, domain, email, and backup passphrase
/// live in `.env` and are never part of the result.
///
/// # Errors
/// Returns an error when serialization fails.
pub fn to_ron(config: &Bones) -> Result<String> {
    let serialized = to_string_pretty(&Config::from(config), PrettyConfig::default())
        .context("Failed to serialize BonesDeploy project configuration")?;
    Ok(format!("Config{serialized}\n"))
}

/// Atomically writes the non-sensitive portion of project configuration as RON.
///
/// # Errors
/// Returns an error when serialization or writing fails.
pub fn write_project_config(config: &Bones, path: &Path) -> Result<()> {
    atomic_write(path, to_ron(config)?.as_bytes())
}
