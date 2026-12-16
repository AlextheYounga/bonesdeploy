//! `init` scaffolds the project repository layout, refuses old layouts, and
//! converges on rerun.

use std::fs;

use crate::common::TestEnv;
use crate::support::{INIT_ARGS, assert_project_infra, atlas_config_root, init_success};
use anyhow::Result;
use bonesdeploy_core::paths;

#[test]
fn init_distinguishes_fresh_and_prepared_host_setup_commands() -> Result<()> {
    let env = TestEnv::new()?;
    let output = env.run(INIT_ARGS)?;

    assert!(output.status.success(), "init failed: {}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("bonesdeploy setup"), "missing fresh-host setup guidance: {stdout}");
    assert!(stdout.contains("fresh host and this project"), "missing fresh-host scope: {stdout}");
    assert!(stdout.contains("bonesdeploy site setup"), "missing prepared-host setup guidance: {stdout}");
    assert!(stdout.contains("Prepared host:"), "missing prepared-host scope: {stdout}");

    Ok(())
}

#[test]
fn init_requires_root_config_to_be_moved_into_infra() -> Result<()> {
    let env = TestEnv::new()?;
    fs::write(env.repo().join(paths::LEGACY_PROJECT_CONFIG_FILE), "Config()")?;

    let output = env.run(INIT_ARGS)?;

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Repository-root config.ron is no longer supported"));
    assert!(!env.repo().join(paths::CONFIG_FILE).exists());
    Ok(())
}

#[test]
fn materializes_base_bones_assets() -> Result<()> {
    let env = TestEnv::new()?;
    let repo = env.repo();
    init_success(&env)?;

    assert_project_infra(&repo)?;
    assert!(!repo.join(".bones").exists());
    assert!(!repo.join("bones.toml").exists());

    let config = fs::read_to_string(repo.join(paths::CONFIG_FILE))?;
    assert!(config.starts_with("Config("));
    assert!(config.contains("deployment:"));

    let gitignore = fs::read_to_string(repo.join(".gitignore"))?;
    assert!(gitignore.lines().any(|line| line.trim() == paths::DOT_ENV));
    assert!(gitignore.lines().any(|line| line.trim() == paths::LOCAL_INFRA_ENV_SECRET));
    assert!(!atlas_config_root(&env).exists());

    Ok(())
}

#[test]
fn init_rejects_old_bonesdeploy_json_with_a_clear_message() -> Result<()> {
    let env = TestEnv::new()?;
    fs::write(env.repo().join(paths::LEGACY_PROJECT_CONFIG_JSON), "{}")?;

    let output = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--host",
        "deploy.example.com",
        "--template",
        "none",
    ])?;

    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("bonesdeploy.json is an old config format and is unsupported"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn init_preserves_selected_runtime_backend_when_applying_framework_defaults() -> Result<()> {
    let env = TestEnv::new()?;
    let output = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--host",
        "deploy.example.com",
        "--template",
        "none",
        "--runtime-backend",
        "docker",
    ])?;

    assert!(output.status.success(), "init failed: {}", String::from_utf8_lossy(&output.stderr));
    assert!(fs::read_to_string(env.repo().join(paths::CONFIG_FILE))?.contains("backend: docker"));
    assert!(!env.repo().join(paths::LOCAL_INFRA_FRAMEWORK_DIR).exists());

    Ok(())
}

#[test]
fn rerun_preserves_existing_bones_assets() -> Result<()> {
    let env = TestEnv::new()?;
    let sentinel = env.repo().join(paths::LOCAL_INFRA_TEMPLATES_DIR).join(paths::TEMPLATE_NGINX_INDEX);

    init_success(&env)?;
    let original = fs::read_to_string(&sentinel)?;

    init_success(&env)?;
    assert!(sentinel.is_file());
    assert_eq!(fs::read_to_string(&sentinel)?, original);

    Ok(())
}

#[test]
fn init_does_not_create_a_separate_build_environment_file() -> Result<()> {
    let env = TestEnv::new()?;

    init_success(&env)?;
    assert!(!env.repo().join(paths::LEGACY_BUILD_ENV_FILE).exists());

    Ok(())
}

#[test]
fn failure_before_completed_prompts_leaves_no_bones_assets() -> Result<()> {
    let env = TestEnv::new()?;
    let repo = env.repo();

    let output = env.run(&["init", "--non-interactive", "--project-name", "atlas"])?;

    assert!(!output.status.success(), "init without host should fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("--host is required"));
    assert!(!repo.join(".bones").exists());
    assert!(!atlas_config_root(&env).exists());

    Ok(())
}

#[test]
fn rejects_old_bones_layout_with_deliberate_removal_guidance() -> Result<()> {
    let env = TestEnv::new()?;
    let repo = env.repo();
    fs::create_dir(repo.join(paths::OLD_BONES_DIR))?;

    let output = env.run(INIT_ARGS)?;
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Archive or remove .bones deliberately"), "{stderr}");
    assert!(stderr.contains("bonesdeploy init"), "{stderr}");
    assert!(!stderr.contains("bonesdeploy update"), "{stderr}");

    Ok(())
}
