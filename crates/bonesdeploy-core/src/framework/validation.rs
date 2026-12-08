//! Syntax validators shared by framework definition checks.

use std::path::{Component, Path};

use super::Framework;
use crate::names::NODE_VERSION;
use crate::names::{RUNTIME_DIR, SITE_LOGS, SITE_URL};
use anyhow::{Result, bail};

pub(super) fn validate_relative(value: &str, label: &str) -> Result<()> {
    let path = Path::new(value);
    if value.is_empty()
        || path.is_absolute()
        || value.chars().any(char::is_control)
        || path.components().any(|component| !matches!(component, Component::Normal(_)))
    {
        bail!("{label} must be a non-empty relative path: {value}");
    }
    Ok(())
}

pub(super) fn validate_interpolations(value: &str, framework: &Framework) -> Result<()> {
    let mut remainder = value;
    while let Some(start) = remainder.find('{') {
        let after = &remainder[start + 1..];
        let Some(end) = after.find('}') else {
            bail!("unterminated framework value reference in {value}");
        };
        let key = &after[..end];
        if !matches!(
            key,
            "current"
                | "releases"
                | "shared"
                | "socket"
                | RUNTIME_DIR
                | "port"
                | SITE_URL
                | SITE_LOGS
                | "node"
                | "python"
                | "ruby"
        ) {
            validate_value_reference(framework, key)?;
        }
        remainder = &after[end + 1..];
    }
    if remainder.contains('}') {
        bail!("unmatched closing brace in {value}");
    }
    Ok(())
}

pub(super) fn validate_value_reference(framework: &Framework, key: &str) -> Result<()> {
    if key == NODE_VERSION || framework.question(key).is_some() || framework.defaults.values.contains_key(key) {
        return Ok(());
    }
    bail!("framework references unknown value {key}")
}

pub(super) fn validate_optional_template(template: &Option<String>) -> Result<()> {
    if let Some(template) = template {
        validate_relative(template, "framework template")?;
    }
    Ok(())
}

pub(super) fn validate_mode(mode: u16) -> Result<()> {
    if mode > 777 || mode.to_string().bytes().any(|digit| !matches!(digit, b'0'..=b'7')) {
        bail!("permission mode must contain only octal permission digits up to 777");
    }
    Ok(())
}

pub(super) fn identifier(value: &str, label: &str) -> Result<()> {
    if value.is_empty()
        || !value.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        || !value.as_bytes()[0].is_ascii_lowercase()
    {
        bail!("{label} must start with a lowercase letter and contain only lowercase letters, digits, and hyphens");
    }
    Ok(())
}

pub(super) fn config_key(value: &str, label: &str) -> Result<()> {
    if value.is_empty()
        || !value.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        || !value.as_bytes()[0].is_ascii_lowercase()
    {
        bail!("{label} must start with a lowercase letter and contain only lowercase letters, digits, and underscores");
    }
    Ok(())
}

pub(super) fn validate_wsgi(value: &str, key: &str) -> Result<()> {
    let Some((module, callable)) = value.split_once(':') else {
        bail!("{key} must use the form package.module:callable");
    };
    if !python_identifier(callable) || !module.split('.').all(python_identifier) {
        bail!("{key} must use the form package.module:callable");
    }
    Ok(())
}

fn python_identifier(value: &str) -> bool {
    let mut chars = value.chars();
    chars.next().is_some_and(|ch| ch == '_' || ch.is_ascii_alphabetic())
        && chars.all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
}

pub(super) fn safe_package_name(value: &str) -> bool {
    value.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && value.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'.' | b'-'))
}

pub(super) fn validate_service_path(value: &str) -> Result<()> {
    const ALLOWED_PATH_CHARS: &str = "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789/_.*-{}";
    let path = Path::new(value);
    if value.is_empty()
        || value.chars().any(|character| !ALLOWED_PATH_CHARS.contains(character))
        || path.components().any(|component| matches!(component, Component::ParentDir | Component::CurDir))
    {
        bail!("service path contains unsupported characters: {value}");
    }
    let allowed_root = [
        "/usr/bin/",
        "/bin/",
        "{current}/",
        "{releases}/",
        "{shared}/",
        "{runtime_dir}/",
        "{site_logs}",
        "{node}",
        "{python}",
        "{ruby}",
    ];
    if !allowed_root.iter().any(|root| value.starts_with(root)) {
        bail!("service path must use a managed application or runtime root: {value}");
    }
    Ok(())
}
