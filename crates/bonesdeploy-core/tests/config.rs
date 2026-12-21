//! Public configuration parsing, persistence, and defaults.

use std::fs;

use anyhow::Result;
use bonesdeploy_core::config::{self, Bones, production_application_keys};
use bonesdeploy_core::framework::{self, FrameworkValue};
use bonesdeploy_core::paths;
use tempfile::tempdir;

// Verifies that persistence separates committed RON from machine-local `.env`: sensitive host, domain, email,
// and backup passphrase values are absent from RON but restored by `config::load` alongside saved settings.
// This prevents secret commits without losing local deployment values or project policy. Raw-file exclusion
// checks plus loaded field, build, backup, and default-Node comparisons detect both secret leakage and dropped
// or altered configuration.
#[test]
fn ron_and_dotenv_round_trip_their_owned_configuration() -> Result<()> {
    let dir = tempdir()?;
    fs::create_dir(dir.path().join("infra"))?;
    let config_path = dir.path().join(paths::CONFIG_FILE);
    let env_path = dir.path().join(".env");
    let mut expected = Bones::for_site("atlas");
    expected.ssh_user = "deploy".into();
    expected.port = "2222".into();
    expected.branch = "stable".into();
    expected.host = "192.0.2.10".into();
    expected.domain = "atlas.example.com".into();
    expected.email = "ops@example.com".into();
    expected.runtime.template = "laravel".into();
    expected.runtime.extra.insert("php_version".into(), serde_json::json!("8.5"));
    let mut framework = framework::built_in::definition("laravel")?;
    framework.settings.insert("php_version".into(), FrameworkValue::String("8.5".into()));
    expected.framework = Some(framework);
    expected.build.timeout_seconds = 120;
    expected.backup.schedule = "30 3 * * 0".into();
    expected.backup.retention_days = 14;
    expected.backup.passphrase = "secret-passphrase".into();

    config::write_project_config(&expected, &config_path)?;
    config::write_local_environment(&expected, &env_path)?;

    let ron = fs::read_to_string(&config_path)?;
    assert!(ron.contains("project_name: \"atlas\""));
    assert!(ron.contains("timeout_seconds: 120"));
    assert!(!ron.contains("192.0.2.10"));
    assert!(!ron.contains("ops@example.com"));
    assert!(!ron.contains("secret-passphrase"));
    let loaded = config::load(&config_path).map_err(|error| anyhow::anyhow!("{error:#}\n{ron}"))?;
    assert_eq!(loaded.project_name, expected.project_name);
    assert_eq!(loaded.ssh_user, expected.ssh_user);
    assert_eq!(loaded.host, expected.host);
    assert_eq!(loaded.domain, expected.domain);
    assert_eq!(loaded.email, expected.email);
    assert_eq!(loaded.runtime.extra.get("php_version"), expected.runtime.extra.get("php_version"));
    assert_eq!(loaded.runtime.node_version, "24.19.0");
    assert_eq!(loaded.build, expected.build);
    assert_eq!(loaded.backup, expected.backup);
    Ok(())
}

// Verifies that rewriting local `.env` preserves application comments and unprefixed `HOST`, `PORT`, and
// `EMAIL` entries while removing obsolete managed-block markers and writing `BONES_HOST`. Application
// configuration must remain untouched when operator settings change, and unprefixed names must not be mistaken
// for BonesDeploy keys. The text, marker, managed-value, and parsed application-map assertions establish both
// preservation and correct key ownership.
#[test]
fn dotenv_preserves_application_text_and_config_like_names() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join(".env");
    fs::write(
        &path,
        "# application\n# >>> BonesDeploy local configuration >>>\nHOST=app-host\nPORT=8080\nEMAIL=user@example.com\n# <<< BonesDeploy local configuration <<<\n",
    )?;
    let mut bones = Bones::default();
    bones.host = "deploy.example.com".into();

    config::write_local_environment(&bones, &path)?;

    let output = fs::read_to_string(&path)?;
    assert!(output.starts_with("# application\nHOST=app-host\nPORT=8080\nEMAIL=user@example.com\n"));
    assert!(output.contains("BONES_HOST=deploy.example.com\n"));
    assert!(!output.contains(">>> BonesDeploy local configuration >>>"));
    assert!(!output.contains("<<< BonesDeploy local configuration <<<"));
    let parsed = config::parse_dotenv(&output)?;
    assert_eq!(parsed.applications.get("HOST").map(String::as_str), Some("app-host"));
    assert_eq!(production_application_keys(&parsed)?, parsed.applications);
    Ok(())
}

// Verifies that loading RON rejects an unknown application field instead of ignoring a likely configuration
// typo. Silent acceptance could leave a deployment running with unintended defaults and make the mistake hard
// to diagnose. Replacing `project_name` with `typo` must produce the unexpected-field diagnostic through
// `config::load`, which the assertion checks specifically.
#[test]
fn ron_rejects_unknown_fields() -> Result<()> {
    let dir = tempdir()?;
    let config_path = dir.path().join(paths::LEGACY_PROJECT_CONFIG_FILE);
    config::write_project_config(&Bones::for_site("atlas"), &config_path)?;
    let source = fs::read_to_string(&config_path)?.replace("project_name: \"atlas\"", "typo: \"atlas\"");
    fs::write(&config_path, source)?;
    fs::write(dir.path().join(".env"), "")?;
    let error = config::load(&config_path).expect_err("unknown app fields must be rejected");
    assert!(format!("{error:#}").contains("Unexpected field named `typo`"), "{error:#}");
    Ok(())
}

// Verifies that `config::load` requires the sibling `.env` even when the project RON file is valid. This
// two-file contract ensures local sensitive values are loaded explicitly rather than silently defaulted or left
// stale. With only RON present, requiring loading to fail protects against treating the local environment as
// optional.
#[test]
fn load_requires_the_sibling_environment_file() -> Result<()> {
    let dir = tempdir()?;
    let config_path = dir.path().join(paths::LEGACY_PROJECT_CONFIG_FILE);
    config::write_project_config(&Bones::for_site("atlas"), &config_path)?;
    assert!(config::load(&config_path).is_err());
    Ok(())
}
