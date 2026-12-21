//! `init` installs the selected framework package's templates, deployment
//! scripts, and build environment, and rejects unsafe packages.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::Path;

use crate::common::TestEnv;
use anyhow::Result;
use bonesdeploy_core::config;
use bonesdeploy_core::framework::Installer;
use bonesdeploy_core::paths;

// doc: docs/specs/feature/extensible-framework-packages.md#preserves-representative-built-in-behavior
// Selecting the built-in Laravel package must install its deployment helper, record the
// `laravel` identifier, and provide Laravel's blank `APP_URL` and SQLite environment defaults.
// This protects built-in behavior as framework loading becomes extensible, catching missing
// assets or leaked custom and legacy layout files. The assertions inspect the generated
// infrastructure, config, and `.env`, and require neither `custom` nor `.bones` to appear.
// Common PHP extensions must be available in both build and runtime environments so Composer
// dependencies and deployed applications do not lose capabilities provided by earlier defaults.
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
    let config = config::load(&env.repo().join(paths::CONFIG_FILE))?;
    let definition = config.framework.expect("Laravel framework configuration");
    let runtime_extensions = definition
        .variants
        .iter()
        .flat_map(|variant| &variant.install)
        .find_map(|installer| if let Installer::Php { extensions, .. } = installer { Some(extensions) } else { None })
        .expect("Laravel PHP runtime");
    for extension in ["bcmath", "curl", "gd", "intl", "mbstring", "mysql", "sqlite3", "xml", "zip"] {
        assert!(definition.build_php_extensions.iter().any(|value| value == extension), "build missing {extension}");
        assert!(runtime_extensions.iter().any(|value| value == extension), "runtime missing {extension}");
    }
    let dotenv = fs::read_to_string(env.repo().join(paths::DOT_ENV))?;
    assert!(dotenv.contains("APP_URL=\n") && dotenv.contains("DB_CONNECTION=sqlite\n"));
    assert!(!infra.join("custom").exists() && !env.repo().join(".bones").exists());
    Ok(())
}

// doc: docs/specs/feature/extensible-framework-packages.md#preserves-representative-built-in-behavior
// The built-in Angular static package must scaffold both its build step and static-site Nginx
// template, while recording `dist/browser` as the web root and production as the Node environment.
// These generated files and settings let a static Angular deployment build and serve the correct
// output without manual repair. The test verifies the actual paths, config values, and `.env`
// entry after a successful non-interactive `init`.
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
// A framework package supplied by path must be materialized into the project rather than merely
// referenced: its template and build script are copied, the script remains executable, and the
// package id is recorded. Template substitution and package build defaults must also reach the
// generated project, with `APP_NAME` rendered from the project name and `PUBLIC_ACME` transferred
// into project config instead of remaining in the embedded definition. These assertions protect
// custom-package installs from missing assets, lost permissions, or unexpanded configuration.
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
// Framework packages are untrusted input, so `init` must reject symlinked scaffold assets before
// copying any package files into the project. This prevents a package from escaping its source
// boundary and installing content from outside the intended destinations. The test supplies a
// symlink to an outside template, then checks both the specific validation error and the absence
// of the project framework directory, proving rejection happens before asset installation.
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
