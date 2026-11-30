//! Human-edited TOML through the public project configuration boundary.

use std::fs;

use anyhow::Result;
use bonesdeploy_core::config::{self, BUILD_TIMEOUT_SECONDS_DEFAULT, RuntimeBackend};
use tempfile::tempdir;

#[test]
fn handwritten_toml_loads_comments_permissions_framework_settings_and_defaults() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("bonesdeploy.toml");
    fs::write(
        &path,
        r#"
# Public deployment settings; credentials stay in .env.
[app]
project_name = "atlas"

[runtime]
template = "laravel"
permissions = [{ path = "storage", type = "dir", mode = 775, recursive = true }]

[runtime.extra]
php_version = "8.5"
"#,
    )?;
    fs::write(dir.path().join(".env"), "BONES_HOST=deploy.example.com\n")?;

    let loaded = config::load(&path)?;
    assert_eq!(loaded.project_name, "atlas");
    assert_eq!(loaded.host, "deploy.example.com");
    assert_eq!(loaded.ssh_user, "root");
    assert_eq!(loaded.branch, "main");
    assert_eq!(loaded.runtime.backend, RuntimeBackend::Native);
    assert_eq!(loaded.runtime.compose_port, None);
    assert_eq!(loaded.build.timeout_seconds, BUILD_TIMEOUT_SECONDS_DEFAULT);
    assert_eq!(loaded.runtime.extra.get("php_version").and_then(toml::Value::as_str), Some("8.5"));
    assert_eq!(loaded.runtime.permissions.as_ref().and_then(toml::Value::as_array).map(Vec::len), Some(1));
    let permissions = loaded.runtime.permissions.clone();

    config::write_project_config(&loaded, &path)?;
    let reloaded = config::load(&path)?;
    assert_eq!(reloaded.runtime.permissions, permissions);
    assert_eq!(reloaded.runtime.extra, loaded.runtime.extra);
    Ok(())
}

#[test]
fn invalid_toml_reports_the_configuration_path_and_parse_error() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("bonesdeploy.toml");
    fs::write(&path, "[app\nproject_name = \"atlas\"\n")?;

    let error = config::load(&path).expect_err("malformed TOML must be rejected");
    let message = format!("{error:#}");
    assert!(message.contains(&format!("Failed to parse {}", path.display())));
    assert!(message.contains("TOML parse error"));
    Ok(())
}
