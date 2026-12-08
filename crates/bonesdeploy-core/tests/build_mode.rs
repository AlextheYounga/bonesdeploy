use anyhow::Result;
use bonesdeploy_core::config;
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::paths;

#[test]
fn build_timeout_is_local_configuration_without_a_mode() -> Result<()> {
    let config: Bones = serde_json::from_str(r#"{"build":{"timeout_seconds":120}}"#)?;
    assert_eq!(config.build.timeout_seconds, 120);
    let json = serde_json::to_string(&config.build)?;
    assert_eq!(json, r#"{"timeout_seconds":120}"#);
    Ok(())
}

#[test]
fn dotenv_rejects_removed_build_mode() {
    let error = config::validate_dotenv("BONES_BUILD_MODE=local\n").expect_err("public config must fail");
    assert!(error.to_string().contains(paths::CONFIG_FILE));
}
