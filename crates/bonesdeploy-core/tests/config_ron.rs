//! The single project configuration boundary is config.ron.

use std::fs;

use anyhow::Result;
use bonesdeploy_core::config::{self, Bones, RuntimeBackend};
use bonesdeploy_core::framework::{Framework, FrameworkValue};
use bonesdeploy_core::paths;
use tempfile::tempdir;

#[test]
fn config_ron_round_trips_framework_and_deployment_without_duplicate_runtime_fields() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join(paths::LEGACY_PROJECT_CONFIG_FILE);
    let mut config = Bones::for_site("atlas");
    let mut framework = Framework::custom();
    framework.settings.insert("node_version".into(), FrameworkValue::String("22.3.0".into()));
    config.framework = Some(framework);
    config.runtime.template = "custom".into();
    config.runtime.node_version = "22.3.0".into();
    config.runtime.backend = RuntimeBackend::Docker;
    config.runtime.compose_port = Some(8080);
    config.build.env.insert("PUBLIC_VALUE".into(), "visible".into());

    config::write_project_config(&config, &path)?;
    let text = fs::read_to_string(&path)?;
    assert!(text.starts_with("Config("));
    assert!(text.contains("framework:"));
    assert!(text.contains("deployment:"));
    assert_eq!(text.matches("web_root:").count(), 1);
    assert_eq!(text.matches("permissions:").count(), 1);
    assert_eq!(text.matches("\"node_version\":").count(), 1);

    fs::write(dir.path().join(".env"), "")?;
    let loaded = config::load(&path)?;
    assert_eq!(loaded.project_name, "atlas");
    assert_eq!(loaded.runtime.template, "custom");
    assert_eq!(loaded.runtime.node_version, "22.3.0");
    assert_eq!(loaded.runtime.backend, RuntimeBackend::Docker);
    assert_eq!(loaded.runtime.compose_port, Some(8080));
    assert_eq!(loaded.build.env.get("PUBLIC_VALUE").map(String::as_str), Some("visible"));
    Ok(())
}

#[test]
fn serialized_configuration_omits_machine_local_secrets() -> Result<()> {
    let mut config = Bones::for_site("atlas");
    config.host = "deploy.example.com".into();
    config.domain = "app.example.com".into();
    config.email = "ops@example.com".into();
    config.backup.passphrase = "secret-passphrase".into();

    let text = config::to_ron(&config)?;
    for secret in ["deploy.example.com", "app.example.com", "ops@example.com", "secret-passphrase"] {
        assert!(!text.contains(secret), "config.ron leaked {secret}");
    }
    Ok(())
}

#[test]
fn malformed_ron_reports_the_configuration_path_and_parse_error() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join(paths::LEGACY_PROJECT_CONFIG_FILE);
    fs::write(&path, "Config(")?;

    let error = config::load(&path).expect_err("malformed RON must be rejected");
    let message = format!("{error:#}");
    assert!(message.contains(&format!("Failed to parse {}", path.display())));
    Ok(())
}

#[test]
fn config_requires_an_explicit_framework_definition() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join(paths::LEGACY_PROJECT_CONFIG_FILE);
    fs::write(&path, r#"Config(schema: 1, deployment: (app: (project_name: "atlas",)))"#)?;

    let error = config::load(&path).expect_err("framework definition must not be implicit");
    assert!(format!("{error:#}").contains("framework"), "{error:#}");
    Ok(())
}

#[test]
fn previous_configuration_files_are_rejected_with_replacement_guidance() -> Result<()> {
    for (previous_file, replacement) in [
        (paths::LEGACY_PROJECT_CONFIG_JSON, paths::CONFIG_FILE),
        (paths::LEGACY_BUILD_ENV_FILE, "deployment.build.env"),
        (paths::LOCAL_INFRA_FRAMEWORK_DEFINITION, "framework field"),
    ] {
        let dir = tempdir()?;
        let config_path = dir.path().join(paths::LEGACY_PROJECT_CONFIG_FILE);
        config::write_project_config(&Bones::for_site("atlas"), &config_path)?;
        fs::write(dir.path().join(".env"), "")?;
        let previous_path = dir.path().join(previous_file);
        fs::create_dir_all(previous_path.parent().expect("previous file has a parent"))?;
        fs::write(&previous_path, "previous format")?;

        let error = config::load(&config_path).expect_err("previous project inputs must be rejected");
        let message = format!("{error:#}");
        assert!(message.contains(previous_file), "{message}");
        assert!(message.contains(replacement), "{message}");
    }
    Ok(())
}
