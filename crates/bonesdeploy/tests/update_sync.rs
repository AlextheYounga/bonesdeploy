mod common;

use std::collections::BTreeMap;
use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use anyhow::{Context, Result, ensure};
use bonesdeploy::infra::ssh::shell_quote;
use bonesdeploy_core::paths;
use common::{TestEnv, binary};

struct UpdateFixture {
    tools: PathBuf,
    checkout: PathBuf,
}

impl UpdateFixture {
    fn prepare(env: &TestEnv) -> Result<Self> {
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(2)
            .context("workspace root is above the bonesdeploy crate")?;
        let checkout = env.home().join("release-checkout");
        export_tracked_working_tree(workspace, &checkout)?;
        let tools = env.home().join("update-tools");
        fs::create_dir_all(&tools)?;
        write_executable(
            &tools.join("curl"),
            &format!("#!/bin/sh\nprintf '%s\\n' '{{\"tag_name\":\"v{}\"}}'\n", env!("CARGO_PKG_VERSION")),
        )?;
        write_executable(
            &tools.join("git"),
            &format!(
                "#!/bin/sh\nset -eu\nif [ \"$1\" = clone ]; then\n  for last do :; done\n  mkdir -p \"$last\"\n  /usr/bin/cp -a {checkout}/. \"$last\"/\n  exit 0\nfi\nexec /usr/bin/git \"$@\"\n",
                checkout = shell_quote(&checkout.display().to_string()),
            ),
        )?;
        Ok(Self { tools, checkout })
    }

    fn run(&self, env: &TestEnv, args: &[&str]) -> Result<Output> {
        let path = format!("{}:{}", self.tools.display(), env::var("PATH")?);
        Ok(Command::new(binary())
            .args(args)
            .current_dir(env.repo())
            .env("HOME", env.home())
            .env("XDG_CONFIG_HOME", env.home().join(".config"))
            .env("XDG_DATA_HOME", env.home().join(".local/share"))
            .env("XDG_CACHE_HOME", env.home().join(".cache"))
            .env("XDG_STATE_HOME", env.home().join(".local/state"))
            .env("PATH", path)
            .output()?)
    }
}

// Update must refuse projects with custom provisioning because automatic synchronization cannot safely merge operator-owned logic. With `--skip-remote`, the unsupported error and byte-for-byte snapshots of `.env` and the entire infra tree establish that rejection occurs before any project mutation, protecting custom deployment behavior and local configuration from destructive updates.
#[test]
fn update_rejects_existing_custom_provisioning_without_mutating_project_files() -> Result<()> {
    let env = TestEnv::new()?;
    let fixture = UpdateFixture::prepare(&env)?;
    let init = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--host",
        "127.0.0.1",
        "--port",
        "1",
        "--template",
        "laravel",
    ])?;
    ensure!(init.status.success(), "init failed: {}", String::from_utf8_lossy(&init.stderr));
    let infra = env.repo().join(paths::LOCAL_INFRA_DIR);
    let custom = infra.join("custom/runtime.py");
    write(&custom, "def deploy(ctx):\n    custom(ctx)\n")?;
    let dotenv = env.repo().join(paths::DOT_ENV);
    let dotenv_before = fs::read(&dotenv)?;
    let infra_before = snapshot_tree(&infra)?;

    let output = fixture.run(&env, &["update", "--skip-remote"])?;

    assert!(!output.status.success(), "existing custom provisioning must stop update");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("temporarily unsupported"), "unexpected error: {stderr}");
    assert_eq!(fs::read(&dotenv)?, dotenv_before);
    assert_eq!(snapshot_tree(&infra)?, infra_before);
    Ok(())
}

// A successful update must refresh managed files without overwriting project-owned deployment scripts, framework templates, local environment additions, or configuration. Exact content comparisons after `--skip-remote` establish that user customizations survive the release sync, preventing updates from silently changing local behavior or discarding operator settings.
#[test]
fn update_preserves_project_owned_deployment_scripts_and_local_environment() -> Result<()> {
    let env = TestEnv::new()?;
    let fixture = UpdateFixture::prepare(&env)?;
    let init = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--host",
        "127.0.0.1",
        "--port",
        "1",
        "--template",
        "none",
    ])?;
    ensure!(init.status.success(), "init failed: {}", String::from_utf8_lossy(&init.stderr));
    let deployment_script = env.repo().join(paths::LOCAL_INFRA_DEPLOYMENT_DIR).join("build/01_build.sh");
    let framework_template = env.repo().join(paths::LOCAL_INFRA_FRAMEWORK_TEMPLATES_DIR).join("project-owned.txt");
    write(&deployment_script, "locally preserved")?;
    write(&framework_template, "project template")?;
    let dotenv = env.repo().join(paths::DOT_ENV);
    let dotenv_content = format!("{}LOCAL_ONLY_VALUE=preserved\n", fs::read_to_string(&dotenv)?);
    fs::write(&dotenv, &dotenv_content)?;
    let config = env.repo().join(paths::CONFIG_FILE);
    let config_before = fs::read(&config)?;

    let output = fixture.run(&env, &["update", "--skip-remote"])?;

    ensure!(output.status.success(), "update failed: {}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(fs::read_to_string(&deployment_script)?, "locally preserved");
    assert_eq!(fs::read_to_string(&framework_template)?, "project template");
    assert_eq!(fs::read_to_string(&dotenv)?, dotenv_content);
    assert_eq!(fs::read(&config)?, config_before);
    Ok(())
}

// Update must replace stale managed framework and kit scripts with the corresponding release-checkout versions and preserve executability. Byte comparisons for the Laravel build script, deployment functions, and mise helper—plus executable-bit checks—verify that synchronized installations actually receive current runnable automation rather than merely reporting success.
#[test]
fn update_refreshes_managed_builtin_and_kit_scripts_from_release_checkout() -> Result<()> {
    let env = TestEnv::new()?;
    let fixture = UpdateFixture::prepare(&env)?;
    let init = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--host",
        "127.0.0.1",
        "--port",
        "1",
        "--template",
        "laravel",
    ])?;
    ensure!(init.status.success(), "init failed: {}", String::from_utf8_lossy(&init.stderr));
    let deployment = env.repo().join(paths::LOCAL_INFRA_DEPLOYMENT_DIR);
    let build_script = deployment.join("build/01_install_node_deps.sh");
    let functions = deployment.join(paths::DEPLOYMENT_FUNCTIONS_FILE);
    let mise = deployment.join(paths::DEPLOYMENT_MISE_FILE);
    write(&build_script, "old Laravel build")?;
    write(&functions, "old functions")?;
    write(&mise, "old mise helper")?;

    let output = fixture.run(&env, &["update", "--skip-remote"])?;

    ensure!(output.status.success(), "update failed: {}", String::from_utf8_lossy(&output.stderr));
    let checkout = &fixture.checkout;
    let expected_build =
        checkout.join("crates/bonesdeploy-core/frameworks/laravel/infra/deployment/build/01_install_node_deps.sh");
    let expected_functions = checkout.join("crates/bonesdeploy/assets/kit/deployment/functions.sh");
    let expected_mise = checkout.join("crates/bonesdeploy/assets/kit/deployment/mise.sh");
    assert_eq!(fs::read(&build_script)?, fs::read(&expected_build)?);
    assert_eq!(fs::read(&functions)?, fs::read(&expected_functions)?);
    assert_eq!(fs::read(&mise)?, fs::read(&expected_mise)?);
    for script in [&build_script, &functions, &mise] {
        assert_ne!(fs::metadata(script)?.permissions().mode() & 0o111, 0, "{} must be executable", script.display());
    }
    Ok(())
}

fn export_tracked_working_tree(repository: &Path, destination: &Path) -> Result<()> {
    fs::create_dir_all(destination)?;
    let output = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["ls-files", "-z"])
        .output()
        .context("failed to list tracked repository paths")?;
    ensure!(
        output.status.success(),
        "git ls-files failed with status {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr)
    );
    for entry in output.stdout.split(|byte| *byte == 0).filter(|entry| !entry.is_empty()) {
        let relative = Path::new(OsStr::from_bytes(entry));
        let source = repository.join(relative);
        let metadata = match fs::symlink_metadata(&source) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(error).with_context(|| format!("failed to inspect tracked path {}", relative.display()));
            }
        };
        let target = destination.join(relative);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        if metadata.file_type().is_symlink() {
            symlink(fs::read_link(&source)?, &target)
                .with_context(|| format!("failed to recreate tracked symlink {}", relative.display()))?;
            continue;
        }
        if !metadata.file_type().is_file() {
            continue;
        }
        fs::copy(&source, &target).with_context(|| format!("failed to copy tracked path {}", relative.display()))?;
        fs::set_permissions(&target, fs::Permissions::from_mode(metadata.permissions().mode() & 0o777))?;
    }
    Ok(())
}

fn snapshot_tree(root: &Path) -> Result<BTreeMap<PathBuf, Vec<u8>>> {
    let mut snapshot = BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_dir() {
                pending.push(entry.path());
            } else if file_type.is_file() {
                snapshot.insert(entry.path().strip_prefix(root)?.to_path_buf(), fs::read(entry.path())?);
            }
        }
    }
    Ok(snapshot)
}

fn write(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)?;
    Ok(())
}

fn write_executable(path: &Path, content: &str) -> Result<()> {
    fs::write(path, content)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    Ok(())
}
