//! `init` scaffolds the project repository layout, refuses old layouts, and
//! converges on rerun.

use std::fs;

use crate::common::TestEnv;
use crate::support::{INIT_ARGS, assert_project_infra, atlas_config_root, init_success};
use anyhow::Result;
use bonesdeploy_core::paths;

// After scaffolding, `init` must give operators distinct next steps for a fresh host and an
// already prepared host. Combining `bonesdeploy setup` with `bonesdeploy site setup` would risk
// provisioning at the wrong scope or repeating work, so the guidance must name both commands and
// their scopes. The test inspects successful init output for the fresh-host project wording, the
// prepared-host label, and both command forms.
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

// A legacy repository-root `config.ron` must be moved deliberately rather than silently ignored
// or overwritten by `init`. Failing with a clear unsupported-layout diagnostic protects existing
// configuration from loss and prevents two competing configuration sources. The test seeds that
// old file, then verifies a nonzero exit, the root-config error, and that no new
// `infra/config.ron` was created.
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

// A default `init` must materialize the current project-owned infrastructure layout: deployment
// scripts, the Nginx index template, and a secrets directory under `infra`, without wheel artifacts
// or framework and custom leftovers. Keeping legacy `.bones`, `bones.toml`, and global atlas config
// absent prevents split-brain setup, while ignoring `.env` and the encrypted production secret
// keeps sensitive values out of Git. The test checks those paths directly, along with a `Config(...)`
// document containing deployment settings and both required `.gitignore` entries.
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

// When an obsolete `bonesdeploy.json` is present, `init` must stop with an explicit
// unsupported-format error instead of treating the project as fresh. Silently scaffolding alongside
// that file could leave operators with conflicting configuration and no indication that migration
// is required. The assertions check the failed exit and the diagnostic naming `bonesdeploy.json`
// as an old, unsupported config format.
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

// Applying framework defaults during `init` must not overwrite an explicit runtime backend
// selected by the operator. Resetting `--runtime-backend docker` to a template default could
// provision the wrong isolation model, so the chosen backend must survive scaffolding even for
// the `none` template. The test reads the resulting config for `backend: docker` and confirms
// that no framework package directory was installed.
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

// A second `init` must be safe for an already scaffolded project and must not overwrite existing
// infrastructure assets with fresh templates. Preserving the Nginx index matters because operators
// may have customized it, and an idempotent rerun should not destroy those edits. The test captures
// the file after the first run, runs `init` again, and compares the complete contents while
// confirming the file still exists.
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

// `init` must not recreate the legacy standalone `.env.build` file as a side effect of
// scaffolding. Build settings need a single managed source so a second environment file cannot
// diverge from the build contract and confuse operators about which values deployments use. After
// a successful initialization, the test checks the repository for that legacy path and requires
// it to be absent.
#[test]
fn init_does_not_create_a_separate_build_environment_file() -> Result<()> {
    let env = TestEnv::new()?;

    init_success(&env)?;
    assert!(!env.repo().join(paths::LEGACY_BUILD_ENV_FILE).exists());

    Ok(())
}

// Validation failures before initialization completes must not leave the legacy or global markers
// of an initialized project behind. Omitting `--host` should therefore produce a clear
// required-argument error without creating `.bones` assets or an atlas entry under the user's
// BonesDeploy config, which could make a failed attempt look initialized. The test checks the exit
// status, diagnostic, and both filesystem locations after the failed command.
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

// An old `.bones` directory must block `init` with instructions for deliberate removal rather
// than an automatic migration or deletion. This protects potentially valuable legacy data and
// prevents the wrong recovery command from being suggested. The test checks the failed exit, the
// archive/remove warning and `bonesdeploy init` guidance, and explicitly rejects any
// recommendation to run `bonesdeploy update`.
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
