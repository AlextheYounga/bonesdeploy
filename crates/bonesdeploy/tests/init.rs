mod common;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};

use anyhow::Result;
use common::TestEnv;

const INIT_ARGS: &[&str] = &["init", "--non-interactive", "--project-name", "atlas", "--host", "deploy.example.com"];

fn init_success(env: &TestEnv) -> Result<()> {
    let output = env.run(INIT_ARGS)?;
    assert!(output.status.success(), "init failed: {}", String::from_utf8_lossy(&output.stderr));
    Ok(())
}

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
    fs::write(env.repo().join("config.ron"), "Config()")?;

    let output = env.run(INIT_ARGS)?;

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Repository-root config.ron is no longer supported"));
    assert!(!env.repo().join("infra/config.ron").exists());
    Ok(())
}

fn assert_project_infra(repo: &Path) -> Result<()> {
    let infra = repo.join("infra");
    assert!(!fs::read_dir(&infra)?.any(|entry| {
        entry.ok().is_some_and(|entry| entry.path().extension().is_some_and(|extension| extension == "whl"))
    }));
    assert!(infra.join("templates/nginx/index.html.j2").is_file());
    assert!(!infra.join("framework").exists());
    assert!(!infra.join(".framework").exists());
    assert!(!infra.join("custom").exists());
    assert!(infra.join("secrets").is_dir());
    let deploy_dir = infra.join("deployment");
    assert!(deploy_dir.is_dir());
    assert!(deploy_dir.read_dir()?.next().is_some(), "deployment directory should have scripts");
    Ok(())
}

fn atlas_config_root(env: &TestEnv) -> PathBuf {
    env.home().join(".config/bonesdeploy/projects").join("atlas.bones")
}

#[test]
fn materializes_base_bones_assets() -> Result<()> {
    let env = TestEnv::new()?;
    let repo = env.repo();
    init_success(&env)?;

    assert_project_infra(&repo)?;
    assert!(!repo.join(".bones").exists());
    assert!(!repo.join("bones.toml").exists());

    let config = fs::read_to_string(repo.join("infra/config.ron"))?;
    assert!(config.starts_with("Config("));
    assert!(config.contains("deployment:"));

    let gitignore = fs::read_to_string(repo.join(".gitignore"))?;
    assert!(gitignore.lines().any(|line| line.trim() == ".env"));
    assert!(gitignore.lines().any(|line| line.trim() == "infra/secrets/.env.gpg"));
    assert!(!atlas_config_root(&env).exists());

    Ok(())
}

#[test]
fn init_rejects_old_bonesdeploy_json_with_a_clear_message() -> Result<()> {
    let env = TestEnv::new()?;
    fs::write(env.repo().join("bonesdeploy.json"), "{}")?;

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
    assert!(fs::read_to_string(env.repo().join("infra/config.ron"))?.contains("backend: docker"));
    assert!(!env.repo().join("infra/framework").exists());

    Ok(())
}

// doc: docs/specs/feature/extensible-framework-packages.md#preserves-representative-built-in-behavior
#[test]
fn initializes_laravel_framework_package() -> Result<()> {
    let framework = "laravel";
    let env = TestEnv::new()?;
    let output = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--host",
        "deploy.example.com",
        "--template",
        framework,
    ])?;
    assert!(output.status.success(), "{framework} init failed: {}", String::from_utf8_lossy(&output.stderr));
    let infra = env.repo().join("infra");
    assert!(
        ["deployment/functions.sh"].iter().all(|path| infra.join(path).is_file()),
        "{framework} package is incomplete"
    );
    assert!(fs::read_to_string(env.repo().join("infra/config.ron"))?.contains("id: \"laravel\""));
    let dotenv = fs::read_to_string(env.repo().join(".env"))?;
    assert!(dotenv.contains("APP_URL=\n") && dotenv.contains("DB_CONNECTION=sqlite\n"));
    assert!(!infra.join("custom").exists() && !env.repo().join(".bones").exists());
    Ok(())
}

// doc: docs/specs/feature/extensible-framework-packages.md#preserves-representative-built-in-behavior
#[test]
fn initializes_angular_static_framework_package() -> Result<()> {
    let env = TestEnv::new()?;
    let output = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--host",
        "deploy.example.com",
        "--template",
        "angular",
    ])?;

    assert!(output.status.success(), "Angular init failed: {}", String::from_utf8_lossy(&output.stderr));
    let repo = env.repo();
    assert!(
        ["infra/deployment/build/02_run_build.sh", "infra/templates/nginx/static-site-nginx.conf.j2",]
            .iter()
            .all(|path| repo.join(path).is_file())
    );
    let config = fs::read_to_string(repo.join("infra/config.ron"))?;
    assert!(config.contains("id: \"angular\"") && config.contains("web_root: \"dist/browser\""));
    let environment = fs::read_to_string(repo.join(".env"))?;
    assert!(environment.contains("NODE_ENV=production\n"));
    Ok(())
}

// doc: docs/specs/feature/extensible-framework-packages.md#installs-a-custom-framework-package
#[test]
fn creates_project_from_custom_framework_package() -> Result<()> {
    let env = TestEnv::new()?;
    let package = env.home().join("acme-framework");
    fs::create_dir_all(package.join("infra/framework/templates"))?;
    fs::create_dir_all(package.join("infra/deployment/build"))?;
    fs::write(
        package.join("infra/framework/framework.ron"),
        r#"Framework(
    schema: 1,
    id: "acme",
    name: "Acme",
    build_env: {"PUBLIC_ACME": "yes"},
    variants: [(web_root: "public", web: Static)],
)"#,
    )?;
    fs::write(package.join("infra/framework/templates/acme.j2"), "acme")?;
    fs::write(package.join("infra/framework/.env.example"), "APP_NAME={project_name}\n")?;
    fs::write(package.join("infra/deployment/build/01_build.sh"), "#!/bin/sh\n")?;

    let package = package.to_string_lossy();
    let output = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--host",
        "deploy.example.com",
        "--template",
        &package,
    ])?;
    assert!(output.status.success(), "init failed: {}", String::from_utf8_lossy(&output.stderr));
    assert!(
        ["infra/framework/templates/acme.j2", "infra/deployment/build/01_build.sh"]
            .iter()
            .all(|path| env.repo().join(path).is_file())
            && fs::metadata(env.repo().join("infra/deployment/build/01_build.sh"))?.permissions().mode() & 0o111 != 0
    );
    let config = fs::read_to_string(env.repo().join("infra/config.ron"))?;
    assert!(config.contains("id: \"acme\""));
    assert!(!config.contains("build_env:"));
    assert!(
        fs::read_to_string(env.repo().join(".env"))?.contains("APP_NAME=atlas")
            && config.contains("\"PUBLIC_ACME\": \"yes\"")
    );
    Ok(())
}

// doc: docs/specs/feature/extensible-framework-packages.md#rejects-an-unsafe-framework-package
#[test]
fn rejects_unsafe_framework_package_before_installing_assets() -> Result<()> {
    let env = TestEnv::new()?;
    let package = env.home().join("unsafe-framework");
    fs::create_dir_all(package.join("infra/framework"))?;
    fs::write(
        package.join("infra/framework/framework.ron"),
        r#"Framework(
    schema: 1,
    id: "unsafe",
    name: "Unsafe",
    variants: [(web_root: "public", web: Static)],
)"#,
    )?;
    let outside = env.home().join("outside-template.j2");
    fs::write(&outside, "must not be installed")?;
    symlink(&outside, package.join("infra/framework/escaped-template.j2"))?;

    let package = package.to_string_lossy();
    let output = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--host",
        "deploy.example.com",
        "--template",
        &package,
    ])?;

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("may not contain symlinks"));
    assert!(!env.repo().join("infra/framework").exists());
    Ok(())
}

#[test]
fn init_preserves_existing_application_environment_values() -> Result<()> {
    let env = TestEnv::new()?;
    fs::write(env.repo().join(".env"), "APP_URL=https://local.example.test\nAPP_NAME=Existing application\n")?;

    let output = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--host",
        "deploy.example.com",
        "--template",
        "laravel",
    ])?;
    assert!(output.status.success(), "init failed: {}", String::from_utf8_lossy(&output.stderr));

    let dotenv = fs::read_to_string(env.repo().join(".env"))?;
    assert!(dotenv.contains("APP_URL=https://local.example.test\n"));
    assert!(dotenv.contains("APP_NAME=Existing application\n"));
    assert!(!dotenv.contains("DB_CONNECTION=sqlite\n"));
    Ok(())
}

#[test]
fn rerun_preserves_existing_bones_assets() -> Result<()> {
    let env = TestEnv::new()?;
    let sentinel = env.repo().join("infra/templates/nginx/index.html.j2");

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
    assert!(!env.repo().join(".env.build").exists());

    Ok(())
}

#[test]
fn init_generates_a_borg_passphrase_when_none_exists() -> Result<()> {
    let env = TestEnv::new()?;

    init_success(&env)?;

    let passphrase = managed_value(&env.repo().join(".env"), "BONES_BORG_PASSPHRASE")?;
    assert_eq!(passphrase.len(), 48, "generated passphrases are 24-byte hex strings");
    assert!(passphrase.chars().all(|ch| ch.is_ascii_hexdigit()));
    Ok(())
}

#[test]
fn rerun_preserves_the_existing_backup_configuration() -> Result<()> {
    let env = TestEnv::new()?;
    let passphrase = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    init_success(&env)?;

    let config_path = env.repo().join("infra/config.ron");
    let config = fs::read_to_string(&config_path)?
        .replace("schedule: \"0 0 * * *\"", "schedule: \"30 3 * * 0\"")
        .replace("retention_days: 30", "retention_days: 14");
    fs::write(&config_path, config)?;
    let env_path = env.repo().join(".env");
    let dotenv = fs::read_to_string(&env_path)?;
    let previous = managed_value(&env_path, "BONES_BORG_PASSPHRASE")?;
    fs::write(
        &env_path,
        dotenv.replace(&format!("BONES_BORG_PASSPHRASE={previous}"), &format!("BONES_BORG_PASSPHRASE={passphrase}")),
    )?;

    init_success(&env)?;

    let dotenv = fs::read_to_string(&env_path)?;
    assert!(dotenv.contains(&format!("BONES_BORG_PASSPHRASE={passphrase}\n")), "{dotenv}");
    let config = fs::read_to_string(&config_path)?;
    assert!(config.contains("retention_days: 14"), "{config}");
    assert!(config.contains("schedule: \"30 3 * * 0\""), "{config}");
    Ok(())
}

/// Reads one managed `BONES_*` value from the project `.env`.
fn managed_value(dotenv: &Path, key: &str) -> Result<String> {
    fs::read_to_string(dotenv)?
        .lines()
        .find_map(|line| line.strip_prefix(key).and_then(|rest| rest.strip_prefix('=')))
        .map(str::to_string)
        .ok_or_else(|| anyhow::anyhow!("{key} should be present in {}", dotenv.display()))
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
fn rejects_old_bones_layout() -> Result<()> {
    let env = TestEnv::new()?;
    let repo = env.repo();
    fs::create_dir(&repo.join(".bones"))?;

    let output = env.run(INIT_ARGS)?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("bonesdeploy update"));

    Ok(())
}
