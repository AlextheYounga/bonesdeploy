mod common;

use std::fs;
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

fn assert_project_infra(repo: &Path) -> Result<()> {
    let infra = repo.join("infra");
    assert!(!fs::read_dir(&infra)?.any(|entry| {
        entry.ok().is_some_and(|entry| entry.path().extension().is_some_and(|extension| extension == "whl"))
    }));
    assert!(infra.join("templates/shared/nginx/index.html.j2").is_file());
    assert!(infra.join("templates/frameworks/custom/app.service.j2").is_file());
    assert_only_framework_templates(&infra, Some("custom"));
    assert!(!infra.join(".framework").exists());
    assert!(!infra.join("custom").exists());
    assert!(infra.join("secrets").is_dir());
    let deploy_dir = infra.join("deployment");
    assert!(deploy_dir.is_dir());
    assert!(deploy_dir.read_dir()?.next().is_some(), "deployment directory should have scripts");
    Ok(())
}

fn assert_only_framework_templates(infra: &Path, selected: Option<&str>) {
    for framework in ["angular", "custom", "django", "laravel", "next", "nuxt", "rails", "sveltekit", "vue"] {
        assert_eq!(
            infra.join("templates/frameworks").join(framework).is_dir(),
            selected == Some(framework),
            "unexpected framework templates for {framework}"
        );
    }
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

    let env_build = repo.join(".env.build");
    assert!(env_build.is_file(), ".env.build should be created");
    let env_build_content = fs::read_to_string(&env_build)?;
    assert!(env_build_content.contains("Do not place passwords"));

    let gitignore = fs::read_to_string(repo.join(".gitignore"))?;
    assert!(gitignore.lines().any(|line| line.trim() == "!.env.build"));

    let gitignore = fs::read_to_string(repo.join(".gitignore"))?;
    assert!(gitignore.lines().any(|line| line.trim() == ".env"));
    assert!(gitignore.lines().any(|line| line.trim() == "infra/secrets/.env.gpg"));
    assert!(!atlas_config_root(&env).exists());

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
    assert!(fs::read_to_string(env.repo().join("bonesdeploy.toml"))?.contains("backend = \"docker\""));
    assert_only_framework_templates(&env.repo().join("infra"), None);

    Ok(())
}

#[test]
fn named_framework_materializes_project_template_snapshot() -> Result<()> {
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
        infra.join("templates/frameworks/laravel/queue-worker.service.j2").is_file(),
        "{framework} is missing framework templates"
    );
    assert!(!infra.join("custom").exists(), "new projects must not receive custom provisioning");
    assert!(infra.join("deployment/functions.sh").is_file(), "{framework} is missing kit deployment functions");
    assert!(infra.join("templates/frameworks/laravel").is_dir(), "{framework} is missing infra templates");
    assert_only_framework_templates(&infra, Some("laravel"));
    let dotenv = fs::read_to_string(env.repo().join(".env"))?;
    assert!(dotenv.contains("APP_URL=\n"));
    assert!(dotenv.contains("DB_CONNECTION=sqlite\n"));
    assert!(!env.repo().join(".bones").exists());
    Ok(())
}

#[test]
fn angular_init_scaffolds_the_static_browser_artifact_contract() -> Result<()> {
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
    assert!(repo.join("infra/deployment/build/02_run_build.sh").is_file());
    assert!(repo.join("infra/templates/frameworks/angular/nginx/static-site-nginx.conf.j2").is_file());
    assert_only_framework_templates(&repo.join("infra"), Some("angular"));
    let config = fs::read_to_string(repo.join("bonesdeploy.toml"))?;
    assert!(config.contains("template = \"angular\""));
    assert!(config.contains("web_root = \"dist/browser\""));
    let environment = fs::read_to_string(repo.join(".env"))?;
    assert!(environment.contains("NODE_ENV=production\n"));
    Ok(())
}

#[test]
fn init_merges_framework_defaults_without_replacing_existing_environment_values() -> Result<()> {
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
    assert!(dotenv.contains("DB_CONNECTION=sqlite\n"));
    Ok(())
}

#[test]
fn rerun_preserves_existing_bones_assets() -> Result<()> {
    let env = TestEnv::new()?;
    let sentinel = env.repo().join("infra/templates/shared/nginx/index.html.j2");

    init_success(&env)?;
    let original = fs::read_to_string(&sentinel)?;

    init_success(&env)?;
    assert!(sentinel.is_file());
    assert_eq!(fs::read_to_string(&sentinel)?, original);

    Ok(())
}

#[test]
fn init_preserves_existing_env_build() -> Result<()> {
    let env = TestEnv::new()?;
    let env_build = env.repo().join(".env.build");
    fs::write(&env_build, "CUSTOM_VAR=custom_value\n")?;

    init_success(&env)?;
    assert_eq!(fs::read_to_string(&env_build)?, "CUSTOM_VAR=custom_value\n");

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

    let config_path = env.repo().join("bonesdeploy.toml");
    let config = fs::read_to_string(&config_path)?
        .replace("schedule = \"0 0 * * *\"", "schedule = \"30 3 * * 0\"")
        .replace("retention_days = 30", "retention_days = 14");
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
    assert!(config.contains("retention_days = 14"), "{config}");
    assert!(config.contains("schedule = \"30 3 * * 0\""), "{config}");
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
