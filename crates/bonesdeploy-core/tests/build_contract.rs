use anyhow::Result;
use bonesdeploy_core::build_contract;
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::framework::{self, FrameworkValue};
use tempfile::tempdir;

// Verifies that build environment projection forwards public `build.env` values while excluding sensitive
// host configuration. This keeps deployment secrets out of builder processes without dropping intended public
// settings. Checking for `PUBLIC_VALUE` and for the absence of `BONES_APP_HOST` and the secret value
// establishes both sides of that boundary.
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

// Verifies that build environment generation rejects project overrides of container-owned variables,
// framework-selected runtime versions, and managed mise settings. These ownership rules stop project files
// from changing the builder contract or installing incompatible toolchains. Each key must fail with its
// specific ownership diagnostic, so the assertions catch missing validation and misleading errors.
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

// Verifies that native build environment generation combines configured Python and Ruby patch versions
// with the default Node version and pinned mise release. Reproducible runtime installation depends on these
// exact values reaching the build container. Inspecting the final key/value pairs protects against lost
// overrides, incorrect defaults, and installer-version drift.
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

// Verifies that native builds consume the embedded framework's APT package list and reject unsafe package
// names before producing a build environment. Validated inputs preserve framework dependencies while keeping
// malformed package arguments out of build scripts. The serialized package-list assertion and invalid-package
// error check both the successful projection and the validation failure.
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

// Verifies that build environment validation rejects a floating Node version such as `22` and requires an
// exact `X.Y.Z` release. Exact versions keep native builds reproducible instead of silently changing
// toolchains. The error assertion ensures invalid input fails closed with actionable guidance rather than
// reaching the runtime installer.
#[test]
fn environment_rejects_runtime_versions_that_are_not_exact_patch_releases() -> Result<()> {
    let dir = tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.runtime.node_version = "22".to_owned();

    let error = build_contract::environment(&config, dir.path()).expect_err("floating Node version must fail");
    assert!(error.to_string().contains("exact X.Y.Z version"));
    Ok(())
}

// Verifies that selecting built-in Django without an explicit Python override supplies Django's declared
// Python default to native builds. This keeps framework runtime choices consistent between initialization
// and build execution. The `PYTHON_VERSION=3.14.0` assertion catches a missing default lookup or resolution
// from the wrong framework.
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

// Verifies that an explicitly configured project Python version replaces Django's built-in default when the
// embedded framework carries the same setting. Saved project choices must survive later builds rather than
// being silently reset. Matching runtime and framework values must yield `PYTHON_VERSION=3.13.1`, directly
// checking the authoritative value in the generated environment.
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

// Verifies that selecting Next.js does not emit Python or Ruby variables when neither the project nor its
// framework declares those runtimes. Omitting unused toolchains avoids unnecessary installation and keeps
// builds limited to declared dependencies. Checking the complete generated environment for both absent keys
// protects against unconditional version emission.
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

// Verifies that backup schedules, retention, and passphrases stay out of both derived and merged native build
// environments. Backup credentials must never cross into builder processes when other configuration is
// projected. Scanning every key for `BONES_BACKUP` and every value for the secret in both paths protects
// against denylist regressions and credential leakage.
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
