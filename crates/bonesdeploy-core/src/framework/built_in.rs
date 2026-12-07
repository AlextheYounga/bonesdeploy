//! Built-in framework definitions embedded in the crate.

use std::str;

use anyhow::{Context, Result, bail};

use super::{DEFINITION_PATH, Framework, FrameworkValue, assets};

/// Loads one built-in framework definition.
///
/// # Errors
/// Returns an error when the identifier does not name a built-in package, the
/// definition cannot be read, or it is invalid.
pub fn definition(id: &str) -> Result<Framework> {
    let definition_path = format!("{id}/{DEFINITION_PATH}");
    let source = assets::get(&definition_path).with_context(|| format!("Unknown framework template: {id}"))?;
    let source = str::from_utf8(source.as_ref())
        .with_context(|| format!("Built-in framework definition {definition_path} is not UTF-8"))?;
    let framework =
        Framework::from_ron(source).with_context(|| format!("Invalid built-in framework definition for {id}"))?;
    if framework.id != id {
        bail!("Built-in framework directory {id} declares id {}", framework.id);
    }
    Ok(framework)
}

/// Returns the built-in definition for `id`, or `None` when `id` names no
/// built-in package (for example a custom framework).
///
/// # Errors
/// Returns an error when the built-in definition cannot be read or is invalid.
pub fn find(id: &str) -> Result<Option<Framework>> {
    if assets::get(&format!("{id}/{DEFINITION_PATH}")).is_none() {
        return Ok(None);
    }
    definition(id).map(Some)
}

/// Returns the version a built-in framework declares for a runtime key such
/// as `python_version`, or `None` when the identifier names no built-in
/// package or the definition declares no value for the key.
///
/// # Errors
/// Returns an error when the built-in definition cannot be interpreted.
pub fn default_version(id: &str, key: &str) -> Result<Option<String>> {
    let Some(framework) = find(id)? else {
        return Ok(None);
    };
    declared_version(&framework, key)
        .with_context(|| format!("Built-in framework {id} declares an invalid default for {key}"))
}

/// Returns the version a framework declares for `key`, from a default entry
/// or a question default.
///
/// # Errors
/// Returns an error when the declared value is not a string.
pub fn declared_version(framework: &Framework, key: &str) -> Result<Option<String>> {
    if let Some(FrameworkValue::String(version)) = framework.defaults.values.get(key) {
        return Ok(Some(version.clone()));
    }
    match framework.question(key).map(|question| question.default_value()) {
        Some(FrameworkValue::String(version)) => Ok(Some(version)),
        Some(_) => bail!("framework default {key} must be a string version"),
        None => Ok(None),
    }
}
