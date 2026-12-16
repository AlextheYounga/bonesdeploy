//! `init` installs the selected framework package's templates, deployment
//! scripts, and build environment, and rejects unsafe packages.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use crate::common::TestEnv;
use anyhow::Result;
use bonesdeploy_core::paths;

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
    let infra = env.repo().join(paths::LOCAL_INFRA_DIR);
    assert!(
        ["deployment/functions.sh"].iter().all(|path| infra.join(path).is_file()),
        "{framework} package is incomplete"
    );
    assert!(fs::read_to_string(env.repo().join(paths::CONFIG_FILE))?.contains("id: \"laravel\""));
    let dotenv = fs::read_to_string(env.repo().join(paths::DOT_ENV))?;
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
        [
            Path::new(paths::LOCAL_INFRA_DEPLOYMENT_DIR).join("build/02_run_build.sh"),
            Path::new(paths::LOCAL_INFRA_TEMPLATES_DIR).join(paths::TEMPLATE_NGINX_STATIC_SITE),
        ]
        .iter()
        .all(|path| repo.join(path).is_file())
    );
    let config = fs::read_to_string(repo.join(paths::CONFIG_FILE))?;
    assert!(config.contains("id: \"angular\"") && config.contains("web_root: \"dist/browser\""));
    let environment = fs::read_to_string(repo.join(paths::DOT_ENV))?;
    assert!(environment.contains("NODE_ENV=production\n"));
    Ok(())
}

// doc: docs/specs/feature/extensible-framework-packages.md#installs-a-custom-framework-package
#[test]
fn creates_project_from_custom_framework_package() -> Result<()> {
    let env = TestEnv::new()?;
    let package = env.home().join("acme-framework");
    fs::create_dir_all(package.join(paths::LOCAL_INFRA_FRAMEWORK_TEMPLATES_DIR))?;
    fs::create_dir_all(package.join(paths::LOCAL_INFRA_DEPLOYMENT_DIR).join("build"))?;
    fs::write(
        package.join(paths::LOCAL_INFRA_FRAMEWORK_DEFINITION),
        r#"Framework(
    schema: 1,
    id: "acme",
    name: "Acme",
    build_env: {"PUBLIC_ACME": "yes"},
    variants: [(web_root: "public", web: Static)],
)"#,
    )?;
    fs::write(package.join(paths::LOCAL_INFRA_FRAMEWORK_TEMPLATES_DIR).join("acme.j2"), "acme")?;
    fs::write(package.join(paths::LOCAL_INFRA_FRAMEWORK_ENV_EXAMPLE), "APP_NAME={project_name}\n")?;
    fs::write(package.join(paths::LOCAL_INFRA_DEPLOYMENT_DIR).join("build/01_build.sh"), "#!/bin/sh\n")?;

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
        [
            Path::new(paths::LOCAL_INFRA_FRAMEWORK_TEMPLATES_DIR).join("acme.j2"),
            Path::new(paths::LOCAL_INFRA_DEPLOYMENT_DIR).join("build/01_build.sh"),
        ]
        .iter()
        .all(|path| env.repo().join(path).is_file())
            && fs::metadata(env.repo().join(paths::LOCAL_INFRA_DEPLOYMENT_DIR).join("build/01_build.sh"))?
                .permissions()
                .mode()
                & 0o111
                != 0
    );
    let config = fs::read_to_string(env.repo().join(paths::CONFIG_FILE))?;
    assert!(config.contains("id: \"acme\""));
    assert!(!config.contains("build_env:"));
    assert!(
        fs::read_to_string(env.repo().join(paths::DOT_ENV))?.contains("APP_NAME=atlas")
            && config.contains("\"PUBLIC_ACME\": \"yes\"")
    );
    Ok(())
}

// doc: docs/specs/feature/extensible-framework-packages.md#rejects-an-unsafe-framework-package
#[test]
fn rejects_unsafe_framework_package_before_installing_assets() -> Result<()> {
    let env = TestEnv::new()?;
    let package = env.home().join("unsafe-framework");
    fs::create_dir_all(package.join(paths::LOCAL_INFRA_FRAMEWORK_DIR))?;
    fs::write(
        package.join(paths::LOCAL_INFRA_FRAMEWORK_DEFINITION),
        r#"Framework(
    schema: 1,
    id: "unsafe",
    name: "Unsafe",
    variants: [(web_root: "public", web: Static)],
)"#,
    )?;
    let outside = env.home().join("outside-template.j2");
    fs::write(&outside, "must not be installed")?;
    symlink(&outside, package.join(paths::LOCAL_INFRA_FRAMEWORK_DIR).join("escaped-template.j2"))?;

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
    assert!(!env.repo().join(paths::LOCAL_INFRA_FRAMEWORK_DIR).exists());
    Ok(())
}
