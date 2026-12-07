//! Human-edited JSON through the public project configuration boundary.

use std::fs;

use anyhow::Result;
use bonesdeploy_core::config::{self, BUILD_TIMEOUT_SECONDS_DEFAULT, RuntimeBackend};
use tempfile::tempdir;

#[test]
fn handwritten_json_loads_permissions_framework_settings_and_defaults() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("bonesdeploy.json");
    fs::write(
        &path,
        r#"
{
    "app": {
        "project_name": "atlas"
    },
    "runtime": {
        "template": "laravel",
        "permissions": [
            {"path": "*", "type": "dir", "mode": 750, "recursive": false},
            {"path": "storage", "type": "dir", "mode": 770, "recursive": true},
            {"path": "database/database.sqlite", "type": "file", "mode": 660, "recursive": false}
        ],
        "extra": {
            "php_version": "8.5"
        }
    }
}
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
    assert_eq!(loaded.runtime.extra.get("php_version").and_then(serde_json::Value::as_str), Some("8.5"));
    let permissions = loaded.runtime.permissions.clone().expect("permissions array");
    assert_eq!(permissions.as_array().map(Vec::len), Some(3));
    assert_eq!(permissions[1]["path"], "storage");
    assert_eq!(permissions[2]["mode"], 660);

    config::write_project_config(&loaded, &path)?;
    let written = fs::read_to_string(&path)?;
    assert!(written.contains("\"permissions\": ["));
    let reloaded = config::load(&path)?;
    assert_eq!(reloaded.runtime.permissions, Some(permissions));
    assert_eq!(reloaded.runtime.extra, loaded.runtime.extra);
    Ok(())
}

#[test]
fn malformed_json_reports_the_configuration_path_and_parse_error() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join("bonesdeploy.json");
    fs::write(&path, "{\"app\": ")?;

    let error = config::load(&path).expect_err("malformed JSON must be rejected");
    let message = format!("{error:#}");
    assert!(message.contains(&format!("Failed to parse {}", path.display())));
    assert!(message.contains("EOF while parsing"));
    Ok(())
}
