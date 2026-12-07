use anyhow::Result;
use bonesdeploy_core::config;
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::config::RemoteDeploymentConfig;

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
    assert!(error.to_string().contains("bonesdeploy.json"));
}

#[test]
fn remote_config_omits_local_build_settings() -> Result<()> {
    let mut bones = Bones::for_site("atlas");
    bones.build.timeout_seconds = 90;

    let remote = RemoteDeploymentConfig::from_bones(&bones);
    let remote_json = serde_json::to_string(&remote)?;
    assert!(!remote_json.contains("\"branch\""));
    assert!(!remote_json.contains("\"build\""));
    Ok(())
}
