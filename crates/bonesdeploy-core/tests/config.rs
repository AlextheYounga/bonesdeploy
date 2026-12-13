//! Public configuration parsing, persistence, and defaults.

use std::collections::BTreeMap;
use std::fs;

use anyhow::Result;
use bonesdeploy_core::config::BUILD_TIMEOUT_SECONDS_DEFAULT;
use bonesdeploy_core::config::{
    self, App, Bones, Build, Runtime, RuntimeBackend, build_timeout_seconds, default_deploy_user, parse_port,
    production_application_keys, validate_host, validate_runtime,
};
use bonesdeploy_core::framework::{self, FrameworkValue};
use bonesdeploy_core::paths;
use tempfile::tempdir;

#[test]
fn omitted_nested_sections_keep_app_defaults() -> Result<()> {
    let app: App = serde_json::from_str("{}")?;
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
    let runtime =
        Runtime { extra: BTreeMap::from([(String::from("shared"), serde_json::json!({}))]), ..Runtime::default() };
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
    let config = Bones { build: Build { timeout_seconds: 0, ..Build::default() }, ..Bones::default() };
    assert_eq!(build_timeout_seconds(&config), None);
}

#[test]
fn build_timeout_parses_from_ron() -> Result<()> {
    let config: Bones = serde_json::from_str(r#"{"build":{"timeout_seconds":120}}"#)?;
    assert_eq!(build_timeout_seconds(&config), Some(120));
    Ok(())
}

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

#[test]
fn dotenv_rejects_public_bonesdeploy_configuration() {
    let error = config::validate_dotenv("BONES_BRANCH=main\n").expect_err("public config must be rejected");
    assert!(error.to_string().contains(paths::CONFIG_FILE));
}

#[test]
fn local_dotenv_accepts_operator_keys_that_application_environments_reject() -> Result<()> {
    let local = "BONES_HOST=deploy.example.com\nBONES_BORG_PASSPHRASE=secret\nAPP_KEY=base64:abc123\n";
    let parsed = config::parse_dotenv(local)?;
    assert_eq!(parsed.managed.get("HOST").map(String::as_str), Some("deploy.example.com"));
    assert_eq!(parsed.managed.get("BORG_PASSPHRASE").map(String::as_str), Some("secret"));

    for key in ["HOST", "DOMAIN", "EMAIL", "BORG_PASSPHRASE"] {
        let error = config::validate_dotenv(&format!("BONES_{key}=value\n"))
            .expect_err("operator-only keys must be rejected from application environments");
        assert!(error.to_string().contains(&format!("BONES_{key}")), "{error:#}");
    }
    Ok(())
}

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

#[test]
fn load_requires_the_sibling_environment_file() -> Result<()> {
    let dir = tempdir()?;
    let config_path = dir.path().join(paths::LEGACY_PROJECT_CONFIG_FILE);
    config::write_project_config(&Bones::for_site("atlas"), &config_path)?;
    assert!(config::load(&config_path).is_err());
    Ok(())
}

#[test]
fn compose_owns_ingress_only_for_docker_without_a_published_port() {
    assert!(!Runtime::default().compose_owns_ingress());

    let native_with_port = Runtime { compose_port: Some(8080), ..Runtime::default() };
    assert!(!native_with_port.compose_owns_ingress());

    let docker_without_port = Runtime { backend: RuntimeBackend::Docker, ..Runtime::default() };
    assert!(docker_without_port.compose_owns_ingress());

    let docker_with_port = Runtime { backend: RuntimeBackend::Docker, compose_port: Some(8080), ..Runtime::default() };
    assert!(!docker_with_port.compose_owns_ingress());
}
