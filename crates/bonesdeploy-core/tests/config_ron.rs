//! The single project configuration boundary is config.ron.

use std::fs;

use anyhow::Result;
use bonesdeploy_core::config::{self, Bones, RuntimeBackend};
use bonesdeploy_core::framework::{Framework, FrameworkValue};
use bonesdeploy_core::paths;
use tempfile::tempdir;

// Verifies that writing and reloading `config.ron` preserves the custom framework, runtime backend and
// timing, Node version, and public build environment. Projects rely on this round trip to retain deployment
// behavior without a second configuration source. Comparing loaded values and requiring the framework id and
// node setting to survive catches serialization or load-time loss.
#[test]
fn config_ron_round_trips_framework_and_deployment_configuration() -> Result<()> {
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
    config.runtime.compose_wait_timeout = 240;
    config.build.env.insert("PUBLIC_VALUE".into(), "visible".into());

    config::write_project_config(&config, &path)?;
    fs::write(dir.path().join(".env"), "")?;
    let loaded = config::load(&path)?;

    assert_eq!(loaded.project_name, "atlas");
    assert_eq!(loaded.runtime.template, "custom");
    assert_eq!(loaded.runtime.node_version, "22.3.0");
    assert_eq!(loaded.runtime.backend, RuntimeBackend::Docker);
    assert_eq!(loaded.runtime.compose_port, Some(8080));
    assert_eq!(loaded.runtime.compose_wait_timeout, 240);
    assert_eq!(loaded.build.env.get("PUBLIC_VALUE").map(String::as_str), Some("visible"));
    let framework = loaded.framework.ok_or_else(|| anyhow::anyhow!("framework definition was not preserved"))?;
    assert_eq!(framework.id, "custom");
    assert_eq!(framework.settings.get("node_version"), Some(&FrameworkValue::String("22.3.0".into())));
    Ok(())
}

// Verifies that loading malformed RON fails with an error identifying the exact project configuration path.
// Operators need that context to locate and repair the file instead of debugging an anonymous parser failure.
// The fully formatted error assertion protects both rejection of invalid input and path context through
// `config::load`.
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

// Verifies that an otherwise minimal deployment document cannot omit its framework definition and silently
// acquire implicit framework behavior. Explicit framework selection keeps runtime and build inputs reviewable
// and reproducible. Requiring `config::load` to reject the document with a `framework` diagnostic detects
// accidental optionalization and unclear validation.
#[test]
fn config_requires_an_explicit_framework_definition() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join(paths::LEGACY_PROJECT_CONFIG_FILE);
    fs::write(&path, r#"Config(schema: 1, deployment: (app: (project_name: "atlas",)))"#)?;

    let error = config::load(&path).expect_err("framework definition must not be implicit");
    assert!(format!("{error:#}").contains("framework"), "{error:#}");
    Ok(())
}

// Verifies that `config::load` rejects legacy JSON, build-env, and standalone framework files and points each
// to its replacement in the current layout. Migration guidance prevents stale files from being ignored or
// applied ambiguously after projects move to `config.ron`. For every legacy input, requiring both the old
// filename and replacement location in the error protects detection and actionable diagnostics.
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
