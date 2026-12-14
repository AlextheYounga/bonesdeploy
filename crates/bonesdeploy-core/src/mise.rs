//! Managed runtime installer policy shared by builds and native provisioning.
use anyhow::{Result, bail};

use crate::paths;

pub const VERSION: &str = "2026.10.0";
pub const BINARY_URL: &str = "https://github.com/jdx/mise/releases/download/v2026.10.0/mise-v2026.10.0-linux-x64";
pub const BINARY_SHA256: &str = "57ced973f968b8fbab07aa8e32bd7077d4a357e200a22356d98963c723c6de0a";
pub const ROOT: &str = paths::MISE_ROOT;
pub const INSTALLS: &str = paths::MISE_INSTALLS;

/// Reject floating versions before invoking the runtime installer.
pub fn validate_version(version: &str) -> Result<()> {
    let parts = version.split('.').collect::<Vec<_>>();
    if parts.len() != 3 || parts.iter().any(|part| part.is_empty() || !part.bytes().all(|byte| byte.is_ascii_digit())) {
        bail!("Runtime version must be an exact X.Y.Z version, got '{version}'; update config.ron");
    }
    Ok(())
}

/// Validates an exact Node.js version, including prereleases.
pub fn validate_node_version(version: &str) -> Result<()> {
    semver::Version::parse(version).map(|_| ()).map_err(|_| {
        anyhow::anyhow!("Node version must be an exact X.Y.Z version (optionally with a prerelease), got '{version}'")
    })
}

#[must_use]
pub fn runtime_root(tool: &str, version: &str) -> String {
    format!("{INSTALLS}/{tool}/{version}")
}

#[must_use]
pub fn runtime_binary(tool: &str, version: &str) -> String {
    format!("{}/bin/{tool}", runtime_root(tool, version))
}

#[must_use]
pub fn site_runtime(project_root: &str, tool: &str) -> String {
    format!("{project_root}/runtimes/{tool}")
}

#[must_use]
pub fn site_binary(project_root: &str, tool: &str) -> String {
    format!("{}/bin/{tool}", site_runtime(project_root, tool))
}
