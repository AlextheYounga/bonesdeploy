use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use ron::ser::{PrettyConfig, to_string_pretty};
use serde::{Deserialize, Serialize};

use super::file::atomic_write;
use super::local_env::{LoadedLocal, load_sensitive_environment};
use super::model::{App, Backup, Bones, Build, Runtime, RuntimeBackend, parse_port, validate_host, validate_runtime};
use super::validation::{validate_domain, validate_email, validate_project_name};
use crate::paths;

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct ProjectConfig {
    app: ProjectApp,
    runtime: ProjectRuntime,
    build: ProjectBuild,
    backup: ProjectBackup,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
struct ProjectRuntime {
    backend: RuntimeBackend,
    template: String,
    web_root: String,
    node_version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    permissions: Option<toml::Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    compose_port: Option<u16>,
    compose_wait_timeout: u16,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    extra: BTreeMap<String, toml::Value>,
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
}

impl Default for ProjectBuild {
    fn default() -> Self {
        Self { timeout_seconds: Build::default().timeout_seconds }
    }
}

impl Default for ProjectBackup {
    fn default() -> Self {
        let backup = Backup::default();
        Self { schedule: backup.schedule, retention_days: backup.retention_days }
    }
}

impl From<&Bones> for ProjectConfig {
    fn from(config: &Bones) -> Self {
        Self {
            app: ProjectApp {
                project_name: config.project_name.clone(),
                ssh_user: config.ssh_user.clone(),
                port: config.port.clone(),
                branch: config.branch.clone(),
                releases_keep: config.releases_keep,
            },
            runtime: ProjectRuntime::from(config.runtime.clone()),
            build: ProjectBuild { timeout_seconds: config.build.timeout_seconds },
            backup: ProjectBackup {
                schedule: config.backup.schedule.clone(),
                retention_days: config.backup.retention_days,
            },
        }
    }
}

impl ProjectConfig {
    fn into_bones(self) -> Bones {
        let project_name = self.app.project_name;
        Bones {
            app: App {
                project_root: paths::default_project_root_for(&project_name),
                project_name,
                ssh_user: self.app.ssh_user,
                port: self.app.port,
                branch: self.app.branch,
                releases_keep: self.app.releases_keep,
                ..App::default()
            },
            runtime: self.runtime.into(),
            build: Build { timeout_seconds: self.build.timeout_seconds },
            backup: Backup {
                schedule: self.backup.schedule,
                retention_days: self.backup.retention_days,
                ..Backup::default()
            },
        }
    }
}

/// Loads committed project configuration and overlays local sensitive values
/// from the sibling `.env` file.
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
    let project: ProjectConfig =
        ron::from_str(&content).with_context(|| format!("Failed to parse {}", path.display()))?;
    let mut config = project.into_bones();
    let env_path = path.parent().unwrap_or_else(|| Path::new(".")).join(paths::DOT_ENV);
    let applications = load_sensitive_environment(&mut config, &env_path)?;
    validate_project_name(&config.project_name)?;
    validate_host(&config.host)?;
    parse_port(&config.port)?;
    if config.releases_keep == 0 {
        bail!("releases_keep must be at least 1");
    }
    if !config.domain.is_empty() {
        validate_domain(&config.domain)?;
    }
    if !config.email.is_empty() {
        validate_email(&config.email)?;
    }
    validate_runtime(&config.runtime)?;
    Ok(LoadedLocal { environment: config, applications })
}

/// Atomically writes the non-sensitive portion of project configuration as RON.
///
/// # Errors
/// Returns an error when serialization or writing fails.
pub fn write_project_config(config: &Bones, path: &Path) -> Result<()> {
    let pretty = PrettyConfig::new().struct_names(false).compact_arrays(true);
    let mut content = to_string_pretty(&ProjectConfig::from(config), pretty)
        .context("Failed to serialize BonesDeploy project configuration")?;
    content.push('\n');
    atomic_write(path, content.as_bytes())
}
