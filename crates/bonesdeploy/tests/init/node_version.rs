//! `init` records the selected runtime versions and rejects versions that
//! cannot be pinned on the server.

use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use crate::common::{TestEnv, binary};
use anyhow::Result;
use bonesdeploy_core::build_contract;
use bonesdeploy_core::config;
use bonesdeploy_core::paths;

// Interactive `init` must discover the developer's actual Node runtime, including prerelease
// versions, and pin that exact version for reproducible builds. Building with a different Node
// release than the one used locally can produce incompatible Angular artifacts. By putting a
// controlled `node` executable on `PATH`, the test verifies that the reported `26.1.0-rc.1` is
// stored without the leading `v` in project config and exposed as the same build `NODE_VERSION`.
#[test]
fn interactive_init_saves_the_local_node_version_for_builds() -> Result<()> {
    let env = TestEnv::new()?;
    let bin = env.home().join("bin");
    fs::create_dir_all(&bin)?;
    let node = bin.join("node");
    fs::write(&node, "#!/bin/sh\nprintf 'v26.1.0-rc.1\\n'\n")?;
    fs::set_permissions(&node, fs::Permissions::from_mode(0o755))?;
    let path = format!("{}:{}", bin.display(), env::var("PATH")?);
    let output = Command::new(binary())
        .args([
            "init",
            "--project-name",
            "atlas",
            "--host",
            "deploy.example.com",
            "--branch",
            "main",
            "--port",
            "22",
            "--runtime-backend",
            "native",
            "--template",
            "angular",
        ])
        .current_dir(env.repo())
        .env("HOME", env.home())
        .env("XDG_CONFIG_HOME", env.home().join(".config"))
        .env("XDG_DATA_HOME", env.home().join(".local/share"))
        .env("XDG_CACHE_HOME", env.home().join(".cache"))
        .env("XDG_STATE_HOME", env.home().join(".local/state"))
        .env("PATH", path)
        .output()?;
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let config = config::load(&env.repo().join(paths::CONFIG_FILE))?;
    assert_eq!(config.runtime.node_version, "26.1.0-rc.1");
    assert!(
        build_contract::environment(&config, env.repo())?
            .contains(&("NODE_VERSION".to_owned(), "26.1.0-rc.1".to_owned()))
    );
    Ok(())
}

// Non-interactive `init` must honor an explicit exact Node version and reject a non-exact label
// such as `latest` with a useful validation error. A precise pin keeps automated builds reproducible
// and gives scripts a clear failure instead of silently selecting a different runtime. The test
// loads config after `node_version=19.2.3` to confirm the pin, then repeats initialization with
// `latest` and checks both failure and the exact-version diagnostic.
#[test]
fn non_interactive_init_accepts_an_explicit_node_version_and_rejects_invalid_versions() -> Result<()> {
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
        "--framework-var",
        "node_version=19.2.3",
    ])?;
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let config = config::load(&env.repo().join(paths::CONFIG_FILE))?;
    assert_eq!(config.runtime.node_version, "19.2.3");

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
        "--framework-var",
        "node_version=latest",
    ])?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("exact X.Y.Z version"));
    Ok(())
}
