mod common;

use std::process::Command;

use anyhow::{Context, Result, ensure};
use bonesdeploy_core::paths;
use common::{TestEnv, set_ssh_user, ssh::SshFixture};

// Invokes the compiled CLI's --version path and compares stdout with the package version embedded at compile time.
// Exact output and successful status keep scripts and users from receiving a stale or malformed version after release
// metadata changes.
#[test]
fn version_flag_prints_the_package_version() -> Result<()> {
    let env = TestEnv::new()?;
    let output = env.run(&["--version"])?;

    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), concat!("bonesdeploy ", env!("CARGO_PKG_VERSION")));
    Ok(())
}

// Checks root, combined setup, server setup, and site setup help for their distinct host-versus-project scopes. Those
// four successful help surfaces must continue to explain when setup is once per host versus once per project,
// preventing users from repeating or skipping the wrong initialization path.
#[test]
fn setup_help_distinguishes_fresh_host_and_project_scopes() -> Result<()> {
    let env = TestEnv::new()?;

    let root = env.run(&["--help"])?;
    assert!(root.status.success());
    assert!(String::from_utf8_lossy(&root.stdout).contains("Set up a fresh host and this project"));

    let combined = env.run(&["setup", "--help"])?;
    assert!(combined.status.success());
    assert!(String::from_utf8_lossy(&combined.stdout).contains("additional project on a prepared host"));

    let server = env.run(&["server", "setup", "--help"])?;
    assert!(server.status.success());
    assert!(String::from_utf8_lossy(&server.stdout).contains("once per host"));

    let site = env.run(&["site", "setup", "--help"])?;
    assert!(site.status.success());
    assert!(String::from_utf8_lossy(&site.stdout).contains("once per project"));

    Ok(())
}

// Uses an SSH fixture whose remote doctor emits a marker to compare default and --verbose server doctor output. Default
// success hides the remote detail behind the concise baseline message, while verbose mode prints that detail instead;
// this protects quiet routine checks and access to full diagnostics without changing remote execution.
#[test]
fn server_doctor_verbose_shows_the_full_remote_report_while_default_is_brief() -> Result<()> {
    let env = TestEnv::new()?;
    let ssh = SshFixture::start(
        "#!/bin/sh\ncase \"$SSH_ORIGINAL_COMMAND\" in *'bonesremote doctor'*) printf 'remote baseline detail\\n';; esac\nexit 0\n",
    )?;
    let init = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--host",
        "127.0.0.1",
        "--port",
        &ssh.port.to_string(),
    ])?;
    ensure!(init.status.success(), "init failed: {}", String::from_utf8_lossy(&init.stderr));
    set_ssh_user(&env.repo().join(paths::CONFIG_FILE), &current_username()?)?;

    let output = ssh.run(&env, &["server", "doctor"])?;
    ensure!(output.status.success(), "doctor failed: {}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Server baseline checks passed."), "{stdout}");
    assert!(
        !stdout.contains("remote baseline detail"),
        "default doctor should hide successful remote checks: {stdout}"
    );

    let verbose = ssh.run(&env, &["server", "doctor", "--verbose"])?;
    ensure!(verbose.status.success(), "verbose doctor failed: {}", String::from_utf8_lossy(&verbose.stderr));
    let stdout = String::from_utf8_lossy(&verbose.stdout);
    assert!(stdout.contains("remote baseline detail"), "verbose doctor should print the remote report: {stdout}");
    assert!(!stdout.contains("Server baseline checks passed."), "{stdout}");
    Ok(())
}

// Exercises site manifest --format json before initialization and against an initialized project reached through the SSH
// fixture. The missing-config error, parseable JSON, native/custom/static strategy fields, and nonempty entries establish
// that automation gets a useful project report only when required local inputs exist, rather than silent or malformed output.
#[test]
fn site_manifest_format_json_reports_an_initialized_project_and_rejects_missing_config() -> Result<()> {
    let missing = TestEnv::new()?;
    let output = missing.run(&["site", "manifest", "--format", "json"])?;
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("config.ron, root .env, and infra/ are required"), "unexpected stderr: {stderr}");

    let env = TestEnv::new()?;
    let ssh = SshFixture::start("#!/bin/sh\nexit 0\n")?;
    let init = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--host",
        "127.0.0.1",
        "--port",
        &ssh.port.to_string(),
    ])?;
    ensure!(init.status.success(), "init failed: {}", String::from_utf8_lossy(&init.stderr));
    set_ssh_user(&env.repo().join(paths::CONFIG_FILE), &current_username()?)?;
    ssh.install_identity(&env)?;

    let output = ssh.run(&env, &["site", "manifest", "--format", "json"])?;
    ensure!(
        output.status.success(),
        "manifest failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value =
        serde_json::from_str(String::from_utf8(output.stdout)?.trim()).context("manifest output was not valid JSON")?;
    assert_eq!(report["strategy"]["backend"], "native");
    assert_eq!(report["strategy"]["framework"], "custom");
    assert_eq!(report["strategy"]["mode"], "static");
    assert!(report["entries"].as_array().is_some_and(|entries| !entries.is_empty()), "{report}");
    Ok(())
}

// Passes the removed --service postgres option to init and requires argument parsing to fail. The specific
// unexpected-argument diagnostic prevents retired service selection from being silently ignored and giving users a false
// impression that PostgreSQL was configured.
#[test]
fn init_rejects_removed_service_selection() -> Result<()> {
    let env = TestEnv::new()?;
    let output = env.run(&["init", "--service", "postgres"])?;

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("unexpected argument '--service'"));
    Ok(())
}

// Runs non-interactive init with an invalid underscore-containing project name and inspects both the error and filesystem.
// Requiring an Invalid project name failure with no .env or infra/ directory ensures validation happens before project
// mutation, so a rejected invocation cannot leave partial configuration behind.
#[test]
fn init_rejects_invalid_config_before_writing_project_files() -> Result<()> {
    let env = TestEnv::new()?;
    let output = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "shop_admin",
        "--host",
        "deploy.example.com",
        "--template",
        "none",
    ])?;

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Invalid project name"));
    assert!(!env.repo().join(paths::DOT_ENV).exists());
    assert!(!env.repo().join(paths::LOCAL_INFRA_DIR).exists());
    Ok(())
}

fn current_username() -> Result<String> {
    let output = Command::new("id").arg("-un").output()?;
    ensure!(output.status.success(), "id -un failed");
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}
