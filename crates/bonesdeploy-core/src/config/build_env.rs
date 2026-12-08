use std::collections::BTreeMap;

use crate::names::MANAGED_ENV_PREFIX;
use anyhow::{Result, bail};

/// Validates build variables persisted in `config.ron`.
///
/// # Errors
/// Returns an error for invalid names, reserved names, or control characters.
pub fn validate_entries(values: &BTreeMap<String, String>) -> Result<()> {
    for (key, value) in values {
        let mut chars = key.chars();
        let valid = chars.next().is_some_and(|character| character.is_ascii_alphabetic() || character == '_')
            && chars.all(|character| character.is_ascii_alphanumeric() || character == '_');
        if !valid || key.starts_with(MANAGED_ENV_PREFIX) || value.chars().any(char::is_control) {
            bail!("build.env contains an invalid or reserved variable `{key}`");
        }
    }
    Ok(())
}
