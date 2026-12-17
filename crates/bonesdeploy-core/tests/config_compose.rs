use anyhow::Result;
use bonesdeploy_core::config::{self, Bones};
use bonesdeploy_core::paths;
use std::fs;
use tempfile::tempdir;

#[test]
fn ron_round_trips_compose_runtime_configuration() -> Result<()> {
    let dir = tempdir()?;
    let path = dir.path().join(paths::LEGACY_PROJECT_CONFIG_FILE);
    let env = dir.path().join(".env");
    let mut bones = Bones::for_site("atlas");
    bones.runtime.compose_port = Some(8080);
    bones.runtime.compose_wait_timeout = 240;

    config::write_project_config(&bones, &path)?;
    config::write_local_environment(&bones, &env)?;
    let output = fs::read_to_string(&path)?;
    assert!(output.contains("compose_port: Some(8080)"));
    assert!(output.contains("compose_wait_timeout: 240"));
    let loaded = config::load(&path)?;
    assert_eq!(loaded.runtime.compose_port, Some(8080));
    assert_eq!(loaded.runtime.compose_wait_timeout, 240);
    Ok(())
}
