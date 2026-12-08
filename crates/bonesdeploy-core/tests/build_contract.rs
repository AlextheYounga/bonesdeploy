use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use bonesdeploy_core::build_contract;
use bonesdeploy_core::build_contract::TargetPlatform;
use bonesdeploy_core::config::Bones;
use tempfile::tempdir;

#[test]
fn numbered_scripts_are_discovered_in_lexical_order() -> Result<()> {
    let dir = tempdir()?;
    for name in ["10_second.sh", "02_first.sh", "bad.sh", "100_too-large.sh"] {
        fs::write(dir.path().join(name), "")?;
    }

    let scripts = build_contract::numbered_scripts(dir.path())?;
    let names: Vec<_> = scripts.iter().filter_map(|path| path.file_name()).collect();
    assert_eq!(names, ["02_first.sh", "10_second.sh"]);
    Ok(())
}

#[test]
fn target_platform_has_a_canonical_name_and_json_value() -> Result<()> {
    assert_eq!(TargetPlatform::default().name(), build_contract::TARGET_PLATFORM_NAME);
    assert_eq!(serde_json::to_string(&TargetPlatform::default())?, "\"linux/amd64\"");
    assert!(serde_json::from_str::<TargetPlatform>("\"linux/arm64\"").is_err());
    assert!(serde_json::from_str::<TargetPlatform>("null").is_err());
    Ok(())
}

#[test]
fn cache_path_uses_a_docker_volume_safe_builder_key() {
    let path = build_contract::cache_path(Path::new("/cache"), "atlas");

    assert_eq!(
        path,
        Path::new("/cache/atlas/linux/amd64/sha256-47829a8a72a39ce95fd43d0676572a3e6b7488caa2d6cadae9fe90b0ff77e755")
    );
    assert!(!path.to_string_lossy().contains(':'));
}

#[test]
fn environment_projection_excludes_sensitive_and_controlled_values() -> Result<()> {
    let dir = tempdir()?;
    fs::write(dir.path().join(".env.build"), "PUBLIC_VALUE=ok\nPROJECT_NAME=override\n")?;
    let mut config = Bones::for_site("atlas");
    config.host = "secret.example".into();

    let error = build_contract::environment(&config, dir.path()).expect_err("controlled variable");
    assert!(error.to_string().contains("PROJECT_NAME"));

    fs::write(dir.path().join(".env.build"), "PUBLIC_VALUE=ok\n")?;
    let values = build_contract::environment(&config, dir.path())?;
    assert!(values.iter().any(|(key, value)| key == "PUBLIC_VALUE" && value == "ok"));
    assert!(!values.iter().any(|(key, _)| key == "BONES_APP_HOST"));
    Ok(())
}

#[test]
fn environment_uses_exact_configured_runtime_versions_and_rejects_build_overrides() -> Result<()> {
    let dir = tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.runtime.extra.insert("python_version".to_owned(), serde_json::json!("3.14.0"));
    config.runtime.extra.insert("ruby_version".to_owned(), serde_json::json!("3.4.8"));

    let values = build_contract::environment(&config, dir.path())?;
    for (name, version) in [("NODE_VERSION", "24.19.0"), ("PYTHON_VERSION", "3.14.0"), ("RUBY_VERSION", "3.4.8")] {
        assert!(values.iter().any(|(key, value)| key == name && value == version), "missing {name}");
    }
    assert!(values.iter().any(|(key, value)| key == "BONES_MISE_VERSION" && value == "2026.10.0"));

    fs::write(dir.path().join(".env.build"), "RUBY_VERSION=3.3.8\n")?;
    let error = build_contract::environment(&config, dir.path()).expect_err("runtime override must be rejected");
    assert!(error.to_string().contains("conflicts with runtime.ruby_version"));
    Ok(())
}

#[test]
fn environment_accepts_a_v_prefix_on_a_matching_node_build_override() -> Result<()> {
    let dir = tempdir()?;
    fs::write(dir.path().join(".env.build"), "NODE_VERSION=v20.19.2\n")?;
    let mut config = Bones::for_site("atlas");
    config.runtime.node_version = "20.19.2".to_owned();

    let values = build_contract::environment(&config, dir.path())?;

    assert!(values.iter().any(|(key, value)| key == "NODE_VERSION" && value == "20.19.2"));
    Ok(())
}

#[test]
fn environment_uses_only_packages_declared_in_the_installed_framework() -> Result<()> {
    let dir = tempdir()?;
    let definition = dir.path().join("infra/framework/framework.ron");
    fs::create_dir_all(definition.parent().context("missing framework parent")?)?;
    let mut config = Bones::for_site("atlas");
    config.runtime.template = "django".into();
    for (packages, expected) in [
        (r#""build-essential", "libsqlite3-dev""#, "build-essential libsqlite3-dev"),
        (r#""build-essential", "libpq-dev""#, "build-essential libpq-dev"),
        ("", ""),
    ] {
        fs::write(
            &definition,
            format!(
                r#"Framework(schema: 1, id: "django", name: "Django",
                build_packages: [{packages}], variants: [(web_root: "public", web: Static)])"#
            ),
        )?;
        let values = build_contract::environment(&config, dir.path())?;
        assert!(values.iter().any(|(key, value)| key == "BONES_BUILD_APT_PACKAGES" && value == expected));
    }
    fs::write(dir.path().join(".env.build"), "BONES_BUILD_APT_PACKAGES=untrusted\n")?;
    assert!(build_contract::environment(&config, dir.path()).is_err());
    Ok(())
}

#[test]
fn environment_keeps_definitions_written_before_build_inputs_existed() -> Result<()> {
    let dir = tempdir()?;
    let definition = dir.path().join("infra/framework/framework.ron");
    fs::create_dir_all(definition.parent().context("missing framework parent")?)?;
    let mut config = Bones::for_site("atlas");
    config.runtime.template = "rails".into();

    fs::write(
        &definition,
        r#"Framework(schema: 1, id: "rails", name: "Rails", variants: [(web_root: "public", web: Static)])"#,
    )?;
    let values = build_contract::environment(&config, dir.path())?;
    assert!(
        values.iter().any(|(key, value)| key == "BONES_BUILD_APT_PACKAGES" && value == "build-essential"),
        "a definition without build inputs must inherit the built-in package"
    );

    fs::write(
        &definition,
        r#"Framework(schema: 1, id: "rails", name: "Rails", build_packages: [],
        variants: [(web_root: "public", web: Static)])"#,
    )?;
    let values = build_contract::environment(&config, dir.path())?;
    assert!(
        values.iter().any(|(key, value)| key == "BONES_BUILD_APT_PACKAGES" && value.is_empty()),
        "an explicit empty declaration must not fall back"
    );

    fs::remove_file(&definition)?;
    let values = build_contract::environment(&config, dir.path())?;
    assert!(
        values.iter().any(|(key, value)| key == "BONES_BUILD_APT_PACKAGES" && value == "build-essential"),
        "a missing definition must use the built-in package"
    );
    Ok(())
}

#[test]
fn environment_rejects_unsafe_build_package_names() -> Result<()> {
    let dir = tempdir()?;
    let definition = dir.path().join("infra/framework/framework.ron");
    fs::create_dir_all(definition.parent().context("missing framework parent")?)?;
    fs::write(
        &definition,
        r#"Framework(schema: 1, id: "django", name: "Django",
        build_packages: ["libpq-dev;touch"], variants: [(web_root: "public", web: Static)])"#,
    )?;
    let mut config = Bones::for_site("atlas");
    config.runtime.template = "django".into();
    assert!(format!("{:#}", build_contract::environment(&config, dir.path()).unwrap_err()).contains("invalid package"));
    fs::write(
        &definition,
        r#"Framework(schema: 1, id: "django", name: "Django",
        build_php_extensions: ["curl;touch"], variants: [(web_root: "public", web: Static)])"#,
    )?;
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
fn environment_supplies_the_django_python_default_for_legacy_snapshots() -> Result<()> {
    let dir = tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.runtime.template = "django".to_owned();

    let values = build_contract::environment(&config, dir.path())?;
    assert!(
        values.iter().any(|(key, value)| key == "PYTHON_VERSION" && value == "3.14.0"),
        "legacy Django builds must select the framework-declared Python default"
    );
    Ok(())
}

#[test]
fn environment_prefers_the_installed_framework_default_over_the_builtin() -> Result<()> {
    let dir = tempdir()?;
    let definition = dir.path().join("infra/framework/framework.ron");
    fs::create_dir_all(definition.parent().context("missing framework parent")?)?;
    fs::write(
        &definition,
        r#"Framework(
    schema: 1,
    id: "django",
    name: "Legacy Django",
    questions: [(key: "python_version", label: "Python version", kind: Text(default: "3.13.1"))],
    variants: [(web_root: "public", web: Static)],
)"#,
    )?;
    let mut config = Bones::for_site("atlas");
    config.runtime.template = "django".to_owned();

    let values = build_contract::environment(&config, dir.path())?;
    assert!(
        values.iter().any(|(key, value)| key == "PYTHON_VERSION" && value == "3.13.1"),
        "the installed definition must be authoritative over the built-in default"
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
