use anyhow::Result;
use bonesdeploy_core::build_contract;
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::framework::{self, FrameworkValue};
use tempfile::tempdir;

#[test]
fn environment_projection_includes_public_build_values_and_excludes_sensitive_configuration() -> Result<()> {
    let dir = tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.host = "secret.example".into();
    config.build.env.insert("PUBLIC_VALUE".into(), "ok".into());

    let values = build_contract::environment(&config, dir.path())?;
    assert!(values.iter().any(|(key, value)| key == "PUBLIC_VALUE" && value == "ok"));
    assert!(!values.iter().any(|(key, _)| key == "BONES_APP_HOST"));
    assert!(values.iter().all(|(_, value)| value != "secret.example"));
    Ok(())
}

#[test]
fn build_environment_rejects_reserved_and_framework_selected_overrides() -> Result<()> {
    let dir = tempdir()?;
    for (key, expected) in [
        ("PROJECT_NAME", "reserved for the build container contract"),
        ("BONES_BUILD_APT_PACKAGES", "reserved for the build container contract"),
        ("NODE_VERSION", "selected by the framework"),
        ("PHP_VERSION", "selected by the framework"),
        ("PYTHON_VERSION", "selected by the framework"),
        ("RUBY_VERSION", "selected by the framework"),
        ("MISE_DATA_DIR", "reserved for the managed runtime installer"),
    ] {
        let mut config = Bones::for_site("atlas");
        config.build.env.insert(key.into(), "override".into());

        let error = build_contract::environment(&config, dir.path())
            .expect_err("project build environment must not override a reserved or framework-selected variable");
        assert!(error.to_string().contains(expected), "{key}: {error}");
    }
    Ok(())
}

#[test]
fn environment_projects_configured_runtime_versions_and_framework_defaults() -> Result<()> {
    let dir = tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.runtime.extra.insert("python_version".to_owned(), serde_json::json!("3.14.0"));
    config.runtime.extra.insert("ruby_version".to_owned(), serde_json::json!("3.4.8"));

    let values = build_contract::environment(&config, dir.path())?;
    for (name, version) in [("NODE_VERSION", "24.19.0"), ("PYTHON_VERSION", "3.14.0"), ("RUBY_VERSION", "3.4.8")] {
        assert!(values.iter().any(|(key, value)| key == name && value == version), "missing {name}");
    }
    assert!(values.iter().any(|(key, value)| key == "BONES_MISE_VERSION" && value == "2026.10.0"));
    Ok(())
}

#[test]
fn environment_uses_and_validates_the_embedded_framework_build_inputs() -> Result<()> {
    let dir = tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.runtime.template = "django".into();
    let mut framework = framework::built_in::definition("django")?;
    framework.build_packages = vec!["build-essential".into(), "libpq-dev".into()];
    config.framework = Some(framework);
    let values = build_contract::environment(&config, dir.path())?;
    assert!(
        values.iter().any(|(key, value)| key == "BONES_BUILD_APT_PACKAGES" && value == "build-essential libpq-dev")
    );

    config.framework.as_mut().expect("framework").build_packages = vec!["libpq-dev;touch".into()];
    assert!(format!("{:#}", build_contract::environment(&config, dir.path()).unwrap_err()).contains("invalid package"));
    Ok(())
}

#[test]
fn environment_rejects_runtime_versions_that_are_not_exact_patch_releases() -> Result<()> {
    let dir = tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.runtime.node_version = "22".to_owned();

    let error = build_contract::environment(&config, dir.path()).expect_err("floating Node version must fail");
    assert!(error.to_string().contains("exact X.Y.Z version"));
    Ok(())
}

#[test]
fn environment_supplies_the_django_python_default_from_its_framework() -> Result<()> {
    let dir = tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.runtime.template = "django".to_owned();

    let values = build_contract::environment(&config, dir.path())?;
    assert!(
        values.iter().any(|(key, value)| key == "PYTHON_VERSION" && value == "3.14.0"),
        "Django builds must select the framework-declared Python default"
    );
    Ok(())
}

#[test]
fn environment_uses_the_embedded_framework_setting_over_its_default() -> Result<()> {
    let dir = tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.runtime.template = "django".to_owned();
    let mut framework = framework::built_in::definition("django")?;
    framework.settings.insert("python_version".into(), FrameworkValue::String("3.13.1".into()));
    config.runtime.extra.insert("python_version".into(), serde_json::json!("3.13.1"));
    config.framework = Some(framework);

    let values = build_contract::environment(&config, dir.path())?;
    assert!(
        values.iter().any(|(key, value)| key == "PYTHON_VERSION" && value == "3.13.1"),
        "the project framework setting must be authoritative over its default"
    );
    Ok(())
}

#[test]
fn environment_omits_runtime_versions_no_framework_declares() -> Result<()> {
    let dir = tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.runtime.template = "next".to_owned();

    let values = build_contract::environment(&config, dir.path())?;
    assert!(!values.iter().any(|(key, _)| key == "PYTHON_VERSION"));
    assert!(!values.iter().any(|(key, _)| key == "RUBY_VERSION"));
    Ok(())
}

#[test]
fn environment_projection_excludes_the_entire_backup_section() -> Result<()> {
    let dir = tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.backup.schedule = "0 3 * * *".into();
    config.backup.retention_days = 14;
    config.backup.passphrase = "secret-backup-passphrase".into();

    let derived = build_contract::derived_environment(&config)?;
    assert!(derived.iter().all(|(key, _)| !key.starts_with("BONES_BACKUP")));
    assert!(derived.iter().all(|(_, value)| value != "secret-backup-passphrase"));

    let merged = build_contract::environment(&config, dir.path())?;
    assert!(merged.iter().all(|(key, _)| !key.starts_with("BONES_BACKUP")));
    assert!(merged.iter().all(|(_, value)| value != "secret-backup-passphrase"));
    Ok(())
}
