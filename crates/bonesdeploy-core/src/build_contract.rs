//! Shared local native build contract.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::de::Error as DeError;
use serde_json::Value;

use crate::config::{Bones, RuntimeBackend, build_env, is_numbered_shell_script, variables};
use crate::framework::{self, DEFINITION_PATH, Framework};
use crate::{mise, paths};

/// The immutable builder image used by local builds.
pub const BUILDER_IMAGE: &str = paths::IMAGE_STORE_BASE_IMAGE;
pub const BUILDER_IMAGE_DIGEST: &str = paths::IMAGE_STORE_BASE_IMAGE_DIGEST;

/// The only build target supported by the shared contract.
pub const TARGET_PLATFORM_NAME: &str = "linux/amd64";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TargetPlatform {
    #[default]
    LinuxAmd64,
}

impl serde::Serialize for TargetPlatform {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(TARGET_PLATFORM_NAME)
    }
}

impl<'de> serde::Deserialize<'de> for TargetPlatform {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = <String as serde::Deserialize>::deserialize(deserializer)?;
        if value == TARGET_PLATFORM_NAME {
            return Ok(Self::LinuxAmd64);
        }
        Err(DeError::unknown_variant(&value, &[TARGET_PLATFORM_NAME]))
    }
}

impl TargetPlatform {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::LinuxAmd64 => TARGET_PLATFORM_NAME,
        }
    }
}

pub const SOURCE_MOUNT: &str = "/workspace/source";
pub const CACHE_MOUNT: &str = "/workspace/cache";
pub const WORKSPACE_ROOT: &str = "/workspace";

/// Lists executable build scripts in lexical order by their two-digit prefix.
/// Files must use the established `NN_name.sh` convention.
///
/// # Errors
/// Returns an error when the scripts directory cannot be read.
pub fn numbered_scripts(scripts_dir: &Path) -> Result<Vec<PathBuf>> {
    let mut scripts = Vec::new();
    for entry in
        fs::read_dir(scripts_dir).with_context(|| format!("Failed to read scripts dir: {}", scripts_dir.display()))?
    {
        let path = entry?.path();
        if path.is_file() && path.file_name().and_then(|name| name.to_str()).is_some_and(is_numbered_shell_script) {
            scripts.push(path);
        }
    }
    scripts.sort();
    Ok(scripts)
}

const DERIVED_ENV_DENYLIST: &[&str] = &[
    "app.ssh_user",
    "app.host",
    "app.port",
    "app.branch",
    "app.project_root",
    "runtime.permissions",
    "runtime.backend",
    "runtime.node_version",
    "app.server.host",
    "app.server.port",
    "app.dns",
    "backup",
    "build.timeout_seconds",
];

/// Projects safe derived configuration and committed `.env.build` values.
/// Container-controlled variables cannot be overridden by project files.
///
/// # Errors
/// Returns an error when `.env.build` cannot be loaded or attempts to replace
/// a variable owned by the container contract.
pub fn environment(cfg: &Bones, source_context: &Path) -> Result<Vec<(String, String)>> {
    let mut values = derived_environment(cfg)?;
    for (key, value) in build_env::load(source_context)? {
        if variables::CONTAINER_CONTROLLED.contains(&key.as_str()) {
            bail!(".env.build variable `{key}` is reserved for the build container contract");
        }
        let runtime_key = match key.as_str() {
            "NODE_VERSION" => Some("node_version"),
            "PYTHON_VERSION" => Some("python_version"),
            "RUBY_VERSION" => Some("ruby_version"),
            _ => None,
        };
        if let Some(runtime_key) = runtime_key {
            let selected = if runtime_key == "node_version" {
                Some(cfg.runtime.node_version.as_str())
            } else {
                cfg.runtime.extra.get(runtime_key).and_then(serde_json::Value::as_str)
            };
            let matches_selected = match (runtime_key, selected) {
                ("node_version", Some(selected)) => {
                    value.strip_prefix('v').unwrap_or(&value) == selected.strip_prefix('v').unwrap_or(selected)
                }
                (_, Some(selected)) => selected == value,
                (_, None) => false,
            };
            if !value.is_empty() && !matches_selected {
                bail!(
                    ".env.build `{key}` conflicts with runtime.{runtime_key}; select the version in bonesdeploy.json and remove this override"
                );
            }
            continue;
        }
        if key.starts_with("MISE_") {
            bail!(".env.build `{key}` is reserved for the managed runtime installer");
        }
        values.push((key, value));
    }
    mise::validate_version(&cfg.runtime.node_version)?;
    values.push(("NODE_VERSION".to_owned(), cfg.runtime.node_version.clone()));
    let definition_path = source_context.join(DEFINITION_PATH);
    let (build_packages, build_php_extensions, build_corepack) = match cfg.runtime.backend {
        RuntimeBackend::Docker => (String::new(), String::new(), true),
        RuntimeBackend::Native => native_build_inputs(cfg, &definition_path)?,
    };
    values.push((variables::BUILD_APT_PACKAGES.to_owned(), build_packages));
    values.push((variables::BUILD_PHP_EXTENSIONS.to_owned(), build_php_extensions));
    values.push((variables::BUILD_COREPACK.to_owned(), build_corepack.to_string()));
    for (key, variable) in [("python_version", "PYTHON_VERSION"), ("ruby_version", "RUBY_VERSION")] {
        if let Some(version) = runtime_version(cfg, source_context, key)? {
            mise::validate_version(&version)?;
            values.push((variable.to_owned(), version));
        }
    }
    values.extend([
        ("BONES_MISE_VERSION".to_owned(), mise::VERSION.to_owned()),
        ("BONES_MISE_BINARY_URL".to_owned(), mise::BINARY_URL.to_owned()),
        ("BONES_MISE_BINARY_SHA256".to_owned(), mise::BINARY_SHA256.to_owned()),
    ]);
    Ok(values)
}

/// Resolves the build inputs a native build installs: the installed
/// definition, filled from the built-in package for fields the definition
/// predates, or the built-in package alone when no definition is installed.
///
/// # Errors
/// Returns an error when the installed definition is invalid, names a
/// different framework than the selected template, or cannot be read.
fn native_build_inputs(cfg: &Bones, definition_path: &Path) -> Result<(String, String, bool)> {
    let installed = match fs::read_to_string(definition_path) {
        Ok(source) => Some(Framework::from_ron(&source)?),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => {
            return Err(error).with_context(|| format!("Failed to read {}", definition_path.display()));
        }
    };
    let definition = match installed {
        Some(definition) => {
            if !cfg.runtime.template.is_empty() && definition.id != cfg.runtime.template {
                bail!(
                    "installed framework {} does not match selected framework {}",
                    definition.id,
                    cfg.runtime.template
                );
            }
            Some(definition.with_build_input_fallbacks()?)
        }
        None => framework::built_in::find(&cfg.runtime.template)?,
    };
    let Some(definition) = definition else {
        return Ok((String::new(), String::new(), true));
    };
    Ok((
        definition.build_packages.unwrap_or_default().join(" "),
        definition.build_php_extensions.unwrap_or_default().join(" "),
        definition.build_corepack,
    ))
}

/// Resolves a managed runtime version the way provisioning does: explicit
/// `runtime` configuration, then the installed framework definition, then the
/// built-in framework default that keeps legacy snapshots building.
///
/// # Errors
/// Returns an error when a configured or declared version is not a string or
/// the installed definition cannot be read.
fn runtime_version(cfg: &Bones, source_context: &Path, key: &str) -> Result<Option<String>> {
    if let Some(value) = cfg.runtime.extra.get(key) {
        let version = value.as_str().with_context(|| format!("runtime.{key} must be an exact version string"))?;
        return Ok(Some(version.to_owned()));
    }
    let definition_path = source_context.join(DEFINITION_PATH);
    let source = match fs::read_to_string(&definition_path) {
        Ok(source) => source,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return framework::built_in::default_version(&cfg.runtime.template, key);
        }
        Err(error) => {
            return Err(error).with_context(|| format!("Failed to read {}", definition_path.display()));
        }
    };
    let definition = Framework::from_ron(&source)?;
    let selects_definition = cfg.runtime.template.is_empty() || definition.id == cfg.runtime.template;
    if selects_definition && let Some(version) = framework::built_in::declared_version(&definition, key)? {
        return Ok(Some(version));
    }
    framework::built_in::default_version(&cfg.runtime.template, key)
}

pub fn derived_environment(cfg: &Bones) -> Result<Vec<(String, String)>> {
    let value = serde_json::to_value(cfg).context("Failed to serialize configuration for build environment")?;
    let mut values = Vec::new();
    flatten_scalars(&value, &mut Vec::new(), &mut values);
    Ok(values)
}

fn flatten_scalars<'a>(value: &'a Value, path: &mut Vec<&'a str>, values: &mut Vec<(String, String)>) {
    match value {
        Value::Object(entries) => {
            for (key, value) in entries {
                path.push(key);
                flatten_scalars(value, path, values);
                path.pop();
            }
        }
        Value::String(value) => add_scalar(path, value, values),
        Value::Bool(value) => add_scalar(path, &value.to_string(), values),
        Value::Number(value) => add_scalar(path, &value.to_string(), values),
        Value::Array(_) | Value::Null => {}
    }
}

fn add_scalar(path: &[&str], value: &str, values: &mut Vec<(String, String)>) {
    let path_name = path.join(".");
    if path.is_empty()
        || DERIVED_ENV_DENYLIST
            .iter()
            .any(|denied| path_name == *denied || path_name.starts_with(&format!("{denied}.")))
    {
        return;
    }
    values.push((format!("BONES_{}", path.join("_").to_ascii_uppercase()), value.to_string()));
}

/// The cache location that keeps sites, platforms, and builder identities isolated.
#[must_use]
pub fn cache_path(cache_root: &Path, site: &str) -> PathBuf {
    let builder_key = BUILDER_IMAGE_DIGEST.replace(':', "-");
    cache_root.join(site).join(TargetPlatform::LinuxAmd64.name()).join(builder_key)
}
