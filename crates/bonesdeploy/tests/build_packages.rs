use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};
use bonesdeploy::assets::frameworks::FrameworkPackage;
use bonesdeploy_core::build_contract;
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::framework::Framework;
use bonesdeploy_core::paths;

#[test]
fn project_declared_build_packages_replace_framework_defaults() -> Result<()> {
    for framework in ["django", "rails", "laravel"] {
        for package in ["libpq-dev", "default-libmysqlclient-dev"] {
            let project = tempfile::tempdir()?;
            FrameworkPackage::built_in(framework)?.materialize(project.path())?;
            let mut definition = FrameworkPackage::built_in(framework)?.definition;
            definition.build_packages = vec![package.to_owned()];
            let environment = build_environment(definition, project.path())?;
            assert_eq!(declared(&environment, "BONES_BUILD_APT_PACKAGES")?, package);
            let log = run_builder_bootstrap(project.path(), package)?;
            assert_eq!(
                fs::read_to_string(log)?,
                format!("update\ninstall -y --no-install-recommends {package}\n"),
                "{framework} did not install exactly its declared packages"
            );
        }
    }
    Ok(())
}

#[test]
fn laravel_build_installs_only_declared_php_extensions() -> Result<()> {
    for database in ["sqlite3", "mysql", "pgsql"] {
        let project = tempfile::tempdir()?;
        FrameworkPackage::built_in("laravel")?.materialize(project.path())?;
        let mut definition = FrameworkPackage::built_in("laravel")?.definition;
        definition.build_php_extensions = vec![database.to_owned()];
        let environment = build_environment(definition, project.path())?;
        let bin = project.path().join("bin");
        fs::create_dir_all(&bin)?;
        let apt = bin.join("apt-get");
        fs::write(&apt, "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$APT_LOG\"\n")?;
        fs::set_permissions(&apt, fs::Permissions::from_mode(0o755))?;
        let script = project.path().join(paths::LOCAL_INFRA_DEPLOYMENT_DIR).join("build/02_install_php_deps.sh");
        let source = fs::read_to_string(&script)?
            .replace("source /workspace/deployment/functions.sh", "source \"$FUNCTIONS_FILE\"")
            .replace(
                "main \"$@\"",
                "prevent_service_starts() { :; }\n_add_sury_repo() { :; }\ninstall_composer() { :; }\ninstall_composer_dependencies() { :; }\nmain \"$@\"",
            );
        fs::write(&script, source)?;
        fs::write(project.path().join("artisan"), "")?;
        let log = project.path().join("apt.log");
        let output = Command::new("bash")
            .arg(&script)
            .current_dir(project.path())
            .envs(environment.iter().map(|(key, value)| (key, value)))
            .env(
                "FUNCTIONS_FILE",
                project.path().join(paths::LOCAL_INFRA_DEPLOYMENT_DIR).join(paths::DEPLOYMENT_FUNCTIONS_FILE),
            )
            .env("PROJECT_ROOT", project.path())
            .env("PHP_VERSION", "8.5")
            .env("APT_LOG", &log)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .output()?;
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        let commands = fs::read_to_string(&log)?;
        let install = commands.lines().find(|line| line.starts_with("install ")).context("apt install missing")?;
        let packages = declared(&environment, "BONES_BUILD_APT_PACKAGES")?;
        let extensions = declared(&environment, "BONES_BUILD_PHP_EXTENSIONS")?;
        let expected = extensions.split_whitespace().map(|ext| format!("php8.5-{ext}")).collect::<Vec<_>>().join(" ");
        assert_eq!(install, format!("install -y --no-install-recommends {packages} php8.5-cli {expected}"));
        for other in ["sqlite3", "mysql", "pgsql"] {
            assert_eq!(install.contains(&format!("php8.5-{other}")), other == database);
        }
    }
    Ok(())
}

#[test]
fn node_build_can_skip_corepack_or_install_it_when_enabled() -> Result<()> {
    for enabled in [false, true] {
        let project = tempfile::tempdir()?;
        FrameworkPackage::built_in("vue")?.materialize(project.path())?;
        let mut definition = FrameworkPackage::built_in("vue")?.definition;
        definition.build_corepack = enabled;
        let environment = build_environment(definition, project.path())?;
        let node = project.path().join("node");
        let bin = node.join("bin");
        fs::create_dir_all(&bin)?;
        for (name, script) in [
            ("node", "#!/bin/sh\necho v24.19.0\n"),
            ("npm", "#!/bin/sh\nprintf '%s\\n' \"${MISE_SKIP_RESHIM:-unset} $*\" >> \"$NPM_LOG\"\n"),
            ("corepack", "#!/bin/sh\n[ \"$1\" != --version ] || echo 0.0.0\n"),
        ] {
            let path = bin.join(name);
            fs::write(&path, script)?;
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
        }
        let log = project.path().join("npm.log");
        let output = Command::new("bash")
            .arg("-c")
            .arg("source \"$FUNCTIONS_FILE\"; NODE_DIR=\"$NODE_PATH\"; node_ensure_corepack")
            .current_dir(project.path())
            .envs(environment.iter().map(|(key, value)| (key, value)))
            .env(
                "FUNCTIONS_FILE",
                project.path().join(paths::LOCAL_INFRA_DEPLOYMENT_DIR).join(paths::DEPLOYMENT_FUNCTIONS_FILE),
            )
            .env("BUILD_CACHE_DIR", project.path().join("cache"))
            .env("NODE_PATH", &node)
            .env("NPM_LOG", &log)
            .env("PATH", "/usr/bin:/bin")
            .output()?;
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(log.exists(), enabled, "Corepack installation did not respect the project setting");
        if enabled {
            assert!(fs::read_to_string(&log)?.starts_with("1 install --global "), "Corepack install must skip reshim");
        }
    }
    Ok(())
}

#[test]
fn builder_bootstrap_requests_only_the_frameworks_declared_packages() -> Result<()> {
    for (framework, expected) in [
        ("angular", None),
        ("django", None),
        ("hono", Some("build-essential python3")),
        ("laravel", Some("unzip")),
        ("next", None),
        ("nuxt", None),
        ("rails", Some("build-essential")),
        ("sveltekit", None),
        ("vue", None),
    ] {
        let project = tempfile::tempdir()?;
        FrameworkPackage::built_in(framework)?.materialize(project.path())?;
        let definition = FrameworkPackage::built_in(framework)?.definition;
        let environment = build_environment(definition, project.path())?;
        let packages = declared(&environment, "BONES_BUILD_APT_PACKAGES")?;
        assert_eq!(expected, (!packages.is_empty()).then_some(packages), "{framework} default build packages changed");
        let log = run_builder_bootstrap(project.path(), packages)?;
        match expected {
            None => assert!(!log.exists(), "{framework} ran apt despite declaring no build packages"),
            Some(packages) => assert_eq!(
                fs::read_to_string(log)?,
                format!("update\ninstall -y --no-install-recommends {packages}\n"),
                "{framework}: unexpected apt commands"
            ),
        }
    }
    Ok(())
}

fn build_environment(framework: Framework, project: &Path) -> Result<Vec<(String, String)>> {
    let mut config = Bones::for_site("atlas");
    config.runtime.template = framework.id.clone();
    config.build.env = framework.build_env.clone();
    config.framework = Some(framework);
    build_contract::environment(&config, project)
}

fn declared<'a>(environment: &'a [(String, String)], key: &str) -> Result<&'a str> {
    environment
        .iter()
        .find(|(name, _)| name == key)
        .map(|(_, value)| value.as_str())
        .with_context(|| format!("missing {key} environment"))
}

/// Runs the builder bootstrap with a recording `apt-get` and returns the log
/// path, which does not exist when the bootstrap installed nothing.
fn run_builder_bootstrap(project: &Path, packages: &str) -> Result<PathBuf> {
    let bin = project.join("bin");
    fs::create_dir_all(&bin)?;
    let apt = bin.join("apt-get");
    fs::write(&apt, "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$APT_LOG\"\n")?;
    fs::set_permissions(&apt, fs::Permissions::from_mode(0o755))?;
    let log = project.join("apt.log");
    let output = Command::new("bash")
        .arg("-c")
        .arg(include_str!("../src/build/bootstrap.sh"))
        .current_dir(project)
        .env("BONES_BUILD_APT_PACKAGES", packages)
        .env("APT_LOG", &log)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .output()?;
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    Ok(log)
}
