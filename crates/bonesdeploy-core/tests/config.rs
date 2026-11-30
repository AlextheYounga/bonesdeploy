//! Public configuration parsing, persistence, and defaults.

use std::collections::BTreeMap;
use std::fs;

use anyhow::Result;
use bonesdeploy_core::config::BUILD_TIMEOUT_SECONDS_DEFAULT;
use bonesdeploy_core::config::{
    self, App, Bones, Build, Runtime, build_timeout_seconds, default_deploy_user, parse_port,
    production_application_keys, validate_host, validate_runtime,
};
use tempfile::tempdir;
use toml::de::Error;
use toml::map::Map;

#[test]
fn omitted_nested_sections_keep_app_defaults() -> Result<(), Error> {
    let app: App = toml::from_str("")?;
    assert_eq!(app.ssh_user, "root");
    assert_eq!(app.port, "22");
    assert_eq!(app.branch, "main");
    assert_eq!(app.releases_keep, 5);
    Ok(())
}

#[test]
fn validate_host_accepts_hostnames_and_ips() {
    assert!(validate_host("deploy.example.com").is_ok());
    assert!(validate_host("192.0.2.10").is_ok());
    assert!(validate_host("").is_ok());
}

#[test]
fn validate_host_rejects_shell_metacharacters() {
    assert!(validate_host("deploy.example.com;rm -rf /").is_err());
}

#[test]
fn parse_port_rejects_zero_and_values_outside_tcp_range() {
    assert_eq!(parse_port("22").ok(), Some(22));
    assert!(parse_port("0").is_err());
    assert!(parse_port("65536").is_err());
    assert!(parse_port("not-a-port").is_err());
}

#[test]
fn deploy_user_defaults_to_deploy() {
    assert_eq!(default_deploy_user(), "deploy");
}

#[test]
fn removed_runtime_shared_configuration_is_rejected() {
    let runtime = Runtime {
        extra: BTreeMap::from([(String::from("shared"), toml::Value::Table(Map::new()))]),
        ..Runtime::default()
    };
    assert!(validate_runtime(&runtime).is_err());
}

#[test]
fn build_timeout_defaults_to_five_minutes() {
    let config = Bones::default();
    assert_eq!(config.build.timeout_seconds, BUILD_TIMEOUT_SECONDS_DEFAULT);
    assert_eq!(build_timeout_seconds(&config), Some(BUILD_TIMEOUT_SECONDS_DEFAULT));
}

#[test]
fn build_timeout_of_zero_disables_the_timeout() {
    let config = Bones { build: Build { timeout_seconds: 0 }, ..Bones::default() };
    assert_eq!(build_timeout_seconds(&config), None);
}

#[test]
fn build_timeout_parses_from_toml() -> Result<()> {
    let config: Bones = toml::from_str("[build]\ntimeout_seconds = 120\n")?;
    assert_eq!(build_timeout_seconds(&config), Some(120));
    Ok(())
}

#[test]
fn toml_and_dotenv_round_trip_their_owned_configuration() -> Result<()> {
    let dir = tempdir()?;
    let config_path = dir.path().join("bonesdeploy.toml");
    let env_path = dir.path().join(".env");
    let mut expected = Bones::for_site("atlas");
    expected.ssh_user = "deploy".into();
    expected.port = "2222".into();
    expected.branch = "stable".into();
    expected.host = "192.0.2.10".into();
    expected.domain = "atlas.example.com".into();
    expected.email = "ops@example.com".into();
    expected.runtime.template = "laravel".into();
    expected.runtime.extra.insert("php_version".into(), toml::Value::String("8.5".into()));
    expected.build.timeout_seconds = 120;
    expected.backup.schedule = "30 3 * * 0".into();
    expected.backup.retention_days = 14;
    expected.backup.passphrase = "secret-passphrase".into();

    config::write_project_config(&expected, &config_path)?;
    config::write_local_environment(&expected, &env_path)?;

    let toml = fs::read_to_string(&config_path)?;
    assert!(toml.contains("project_name = \"atlas\""));
    assert!(toml.contains("timeout_seconds = 120"));
    assert!(!toml.contains("192.0.2.10"));
    assert!(!toml.contains("ops@example.com"));
    assert!(!toml.contains("secret-passphrase"));
    let loaded = config::load(&config_path)?;
    assert_eq!(loaded.project_name, expected.project_name);
    assert_eq!(loaded.ssh_user, expected.ssh_user);
    assert_eq!(loaded.host, expected.host);
    assert_eq!(loaded.domain, expected.domain);
    assert_eq!(loaded.email, expected.email);
    assert_eq!(loaded.runtime.extra, expected.runtime.extra);
    assert_eq!(loaded.build, expected.build);
    assert_eq!(loaded.backup, expected.backup);
    Ok(())
}

#[test]
fn dotenv_preserves_application_text_and_config_like_names() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join(".env");
    fs::write(&path, "# application\nHOST=app-host\nPORT=8080\nEMAIL=user@example.com\n")?;
    let mut bones = Bones::default();
    bones.host = "deploy.example.com".into();

    config::write_local_environment(&bones, &path)?;

    let output = fs::read_to_string(&path)?;
    assert!(output.starts_with("# application\nHOST=app-host\nPORT=8080\nEMAIL=user@example.com\n"));
    assert!(output.contains("BONES_HOST=deploy.example.com\n"));
    let parsed = config::parse_dotenv(&output)?;
    assert_eq!(parsed.applications.get("HOST").map(String::as_str), Some("app-host"));
    assert_eq!(production_application_keys(&parsed)?, parsed.applications);
    Ok(())
}

#[test]
fn dotenv_rejects_public_bonesdeploy_configuration() {
    let error = config::validate_dotenv("BONES_BRANCH=main\n").expect_err("public config must be rejected");
    assert!(error.to_string().contains("bonesdeploy.toml"));
}

#[test]
fn toml_rejects_unknown_fields() -> Result<()> {
    let dir = tempdir()?;
    let config_path = dir.path().join("bonesdeploy.toml");
    fs::write(&config_path, "[app]\nproject_name = \"atlas\"\ntypo = true\n")?;
    fs::write(dir.path().join(".env"), "")?;
    let error = config::load(&config_path).expect_err("unknown app fields must be rejected");
    assert!(format!("{error:#}").contains("unknown field `typo`"));
    Ok(())
}

#[test]
fn load_requires_the_sibling_environment_file() -> Result<()> {
    let dir = tempdir()?;
    let config_path = dir.path().join("bonesdeploy.toml");
    config::write_project_config(&Bones::for_site("atlas"), &config_path)?;
    assert!(config::load(&config_path).is_err());
    Ok(())
}
