//! Shared fixtures for the `bonesdeploy init` integration tests.

use std::fs;
use std::path::{Path, PathBuf};

use crate::common::TestEnv;
use anyhow::Result;
use bonesdeploy_core::paths;

pub const INIT_ARGS: &[&str] =
    &["init", "--non-interactive", "--project-name", "atlas", "--host", "deploy.example.com"];

pub fn init_success(env: &TestEnv) -> Result<()> {
    let output = env.run(INIT_ARGS)?;
    assert!(output.status.success(), "init failed: {}", String::from_utf8_lossy(&output.stderr));
    Ok(())
}

pub fn assert_project_infra(repo: &Path) -> Result<()> {
    let infra = repo.join(paths::LOCAL_INFRA_DIR);
    assert!(!fs::read_dir(&infra)?.any(|entry| {
        entry.ok().is_some_and(|entry| entry.path().extension().is_some_and(|extension| extension == "whl"))
    }));
    assert!(repo.join(paths::LOCAL_INFRA_TEMPLATES_DIR).join(paths::TEMPLATE_NGINX_INDEX).is_file());
    assert!(!repo.join(paths::LOCAL_INFRA_FRAMEWORK_DIR).exists());
    assert!(!infra.join(".framework").exists());
    assert!(!infra.join("custom").exists());
    assert!(infra.join("secrets").is_dir());
    let deploy_dir = infra.join(paths::DEPLOYMENT_DIR);
    assert!(deploy_dir.is_dir());
    assert!(deploy_dir.read_dir()?.next().is_some(), "deployment directory should have scripts");
    Ok(())
}

pub fn atlas_config_root(env: &TestEnv) -> PathBuf {
    env.home().join(".config/bonesdeploy/projects").join("atlas.bones")
}

/// Reads one managed `BONES_*` value from the project `.env`.
pub fn managed_value(dotenv: &Path, key: &str) -> Result<String> {
    fs::read_to_string(dotenv)?
        .lines()
        .find_map(|line| line.strip_prefix(key).and_then(|rest| rest.strip_prefix('=')))
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("{key} should be present in {}", dotenv.display()))
}
