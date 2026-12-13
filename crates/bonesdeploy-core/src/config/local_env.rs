use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result, bail};

use super::file::atomic_write;
use super::model::Bones;
use crate::paths;

pub(crate) mod keys;

#[derive(Clone, Debug, PartialEq)]
pub struct ParsedDotEnv {
    pub managed: BTreeMap<String, String>,
    pub applications: BTreeMap<String, String>,
    pub needs_rewrite: bool,
}

#[derive(Clone, Debug)]
pub struct LoadedLocal {
    pub environment: Bones,
    pub applications: BTreeMap<String, String>,
}

/// Parses application values and the four permitted local BonesDeploy values.
///
/// Unprefixed names always belong to the application. BonesDeploy values must
/// use `BONES_HOST`, `BONES_DOMAIN`, `BONES_EMAIL`, or `BONES_BORG_PASSPHRASE`.
///
/// # Errors
/// Returns an error for malformed entries, unsupported `BONES_*` names,
/// unmatched blocks, or duplicates.
pub fn parse_dotenv(content: &str) -> Result<ParsedDotEnv> {
    let mut parsed = ParsedDotEnv { managed: BTreeMap::new(), applications: BTreeMap::new(), needs_rewrite: false };
    for (number, raw) in content.lines().enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((key, value)) = trimmed.split_once('=') else {
            bail!("Invalid .env entry on line {}", number + 1);
        };
        let key = key.trim();
        if !is_valid_env_name(key) {
            bail!("Invalid .env key on line {}", number + 1);
        }
        let value = strip_quotes(value.trim()).to_string();
        if let Some(logical) = key.strip_prefix(keys::MANAGED_PREFIX) {
            if !keys::LOCAL.contains(&logical) {
                bail!("BONES_{logical} is not a local setting; place public configuration in {}", paths::CONFIG_FILE);
            }
            if parsed.managed.insert(logical.to_string(), value).is_some() {
                bail!("Duplicate .env key `{key}` on line {}", number + 1);
            }
        } else {
            if parsed.applications.insert(key.to_string(), value).is_some() {
                bail!("Duplicate .env key `{key}` on line {}", number + 1);
            }
        }
    }
    parsed.needs_rewrite = keys::LOCAL.iter().any(|key| !parsed.managed.contains_key(*key));
    Ok(parsed)
}

pub(super) fn load_sensitive_environment(config: &mut Bones, path: &Path) -> Result<BTreeMap<String, String>> {
    let content = fs::read_to_string(path).with_context(|| format!("Failed to read {}", path.display()))?;
    let parsed = parse_dotenv(&content)?;
    config.host = parsed.managed.get(keys::HOST).cloned().unwrap_or_default();
    config.domain = parsed.managed.get(keys::DOMAIN).cloned().unwrap_or_default();
    config.email = parsed.managed.get(keys::EMAIL).cloned().unwrap_or_default();
    config.backup.passphrase = parsed.managed.get(keys::BORG_PASSPHRASE).cloned().unwrap_or_default();
    Ok(parsed.applications)
}

/// Validates a complete application environment file.
///
/// Application environments are production-bound. They use the same lexical
/// grammar as the local operator file but must not contain any reserved
/// `BONES_*` setting; those values belong only in the project-root local
/// environment.
///
/// # Errors
/// Returns an error when parsing fails or an operator-only key is present.
pub fn validate_dotenv(content: &str) -> Result<()> {
    let parsed = parse_dotenv(content)?;
    if let Some(key) = parsed.managed.keys().next() {
        bail!("BONES_{key} is a local operator setting and cannot appear in an application environment");
    }
    Ok(())
}

/// Returns application-owned values. Reserved `BONES_*` values are excluded.
///
/// # Errors
/// This currently cannot fail; the result type is retained for the derivation boundary.
pub fn production_application_keys(parsed: &ParsedDotEnv) -> Result<BTreeMap<String, String>> {
    Ok(parsed.applications.clone())
}

/// Writes sensitive BonesDeploy values atomically while preserving all
/// application-owned text.
///
/// # Errors
/// Returns an error for invalid values or filesystem failures.
pub fn write_local_environment(config: &Bones, path: &Path) -> Result<()> {
    let old = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => String::new(),
        Err(error) => return Err(error).with_context(|| format!("Failed to read {}", path.display())),
    };
    parse_dotenv(&old)?;
    let mut output = replace_managed_lines(&old, config)?;
    for (key, value) in [
        (keys::HOST, config.host.as_str()),
        (keys::DOMAIN, config.domain.as_str()),
        (keys::EMAIL, config.email.as_str()),
        (keys::BORG_PASSPHRASE, config.backup.passphrase.as_str()),
    ] {
        if !output.lines().any(|line| line.trim_start().starts_with(&format!("{}{}=", keys::MANAGED_PREFIX, key))) {
            append_value(&mut output, key, value)?;
        }
    }
    atomic_write(path, output.as_bytes())
}

fn replace_managed_lines(content: &str, config: &Bones) -> Result<String> {
    let managed = [
        (keys::HOST, config.host.as_str()),
        (keys::DOMAIN, config.domain.as_str()),
        (keys::EMAIL, config.email.as_str()),
        (keys::BORG_PASSPHRASE, config.backup.passphrase.as_str()),
    ]
    .into_iter()
    .collect::<BTreeMap<_, _>>();
    let mut output = String::new();
    let mut found = BTreeMap::new();
    for raw in content.split_inclusive('\n') {
        let trimmed = raw.trim();
        if matches!(trimmed, "# >>> BonesDeploy local configuration >>>" | "# <<< BonesDeploy local configuration <<<")
        {
            continue;
        }
        if let Some((key, _)) = trimmed.split_once('=') {
            if let Some(logical) = key.trim().strip_prefix(keys::MANAGED_PREFIX) {
                if let Some(value) = managed.get(logical) {
                    append_value(&mut output, logical, value)?;
                    if raw.ends_with('\n') && !output.ends_with('\n') {
                        output.push('\n');
                    }
                    found.insert(logical, ());
                    continue;
                }
            }
        }
        output.push_str(raw);
    }
    for (key, value) in managed {
        if !found.contains_key(key) {
            if !output.is_empty() && !output.ends_with('\n') {
                output.push('\n');
            }
            append_value(&mut output, key, value)?;
        }
    }
    Ok(output)
}

fn append_value(output: &mut String, key: &str, value: &str) -> Result<()> {
    if value.contains(['\n', '\r']) {
        bail!(".env values must not contain newlines");
    }
    output.push_str(keys::MANAGED_PREFIX);
    output.push_str(key);
    output.push('=');
    output.push_str(&format_dotenv_value(value));
    output.push('\n');
    Ok(())
}

fn is_valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else { return false };
    (first.is_ascii_alphabetic() || first == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn strip_quotes(value: &str) -> &str {
    let bytes = value.as_bytes();
    if bytes.len() >= 2
        && ((bytes[0] == b'"' && bytes[bytes.len() - 1] == b'"')
            || (bytes[0] == b'\'' && bytes[bytes.len() - 1] == b'\''))
    {
        &value[1..value.len() - 1]
    } else {
        value
    }
}

fn format_dotenv_value(value: &str) -> String {
    if value.trim() != value || value.starts_with(['"', '\'']) || value.ends_with(['"', '\'']) {
        format!("\"{value}\"")
    } else {
        value.into()
    }
}
