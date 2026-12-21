mod common;

use std::fs;

use anyhow::Result;
use bonesdeploy_core::paths;
use common::TestEnv;

const INIT_ARGS: &[&str] = &[
    "init",
    "--non-interactive",
    "--project-name",
    "atlas",
    "--host",
    "deploy.example.com",
    "--branch",
    "master",
    "--runtime-backend",
    "docker",
];

// Initializes and commits a Docker project whose deployment build/prepare files use the supported nested layout, then
// runs site doctor --local. A successful All checks passed report establishes that valid nested scripts are discovered
// rather than rejected as missing, preventing false diagnostics on projects the scaffolder itself creates.
#[test]
fn deployment_script_check_accepts_nested_build_and_prepare_layout() -> Result<()> {
    let env = TestEnv::new()?;
    let init = env.run(INIT_ARGS)?;
    assert!(init.status.success(), "init failed: {}", String::from_utf8_lossy(&init.stderr));
    common::commit_initial(env.repo())?;

    let doctor = env.run(&["site", "doctor", "--local"])?;
    assert!(
        doctor.status.success(),
        "doctor should pass on an initialized repo: {}",
        String::from_utf8_lossy(&doctor.stdout)
    );
    let stdout = String::from_utf8_lossy(&doctor.stdout);
    assert!(stdout.contains("All checks passed."), "expected a clean doctor report: {stdout}");
    Ok(())
}

// Creates only the legacy .bones directory and runs local site diagnostics without initializing a replacement project.
// The failure must recommend deliberately archiving/removing .bones and running bonesdeploy init, never bonesdeploy
// update, protecting old installations from an in-place update that could overwrite or strand their previous layout.
#[test]
fn local_doctor_guides_old_bones_layout_to_deliberate_removal_not_update() -> Result<()> {
    let env = TestEnv::new()?;
    fs::create_dir(env.repo().join(paths::OLD_BONES_DIR))?;

    let doctor = env.run(&["site", "doctor", "--local"])?;
    assert!(!doctor.status.success());
    let stdout = String::from_utf8_lossy(&doctor.stdout);
    assert!(stdout.contains("archive or remove .bones deliberately"), "{stdout}");
    assert!(stdout.contains("bonesdeploy init"), "{stdout}");
    assert!(!stdout.contains("bonesdeploy update"), "{stdout}");
    Ok(())
}

// Initializes a project whose configured deploy branch does not exist, commits the initial files, and runs site doctor
// --local. The failed check naming the unresolvable branch and exact-commit requirement catches an undeployable
// configuration before packaging or remote setup, rather than allowing a later ambiguous Git failure.
#[test]
fn local_doctor_rejects_a_configured_branch_that_has_no_commit() -> Result<()> {
    let env = TestEnv::new()?;
    let init = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--host",
        "deploy.example.com",
        "--branch",
        "missing-branch",
        "--runtime-backend",
        "docker",
    ])?;
    assert!(init.status.success(), "init failed: {}", String::from_utf8_lossy(&init.stderr));
    common::commit_initial(env.repo())?;

    let doctor = env.run(&["site", "doctor", "--local"])?;
    assert!(!doctor.status.success());
    let stdout = String::from_utf8_lossy(&doctor.stdout);
    assert!(stdout.contains("Unable to resolve local branch 'missing-branch' to an exact commit"), "{stdout}");
    Ok(())
}

// Runs root doctor in an uninitialized environment where both server and site checks can fail. Requiring Checking
// deployment in stdout plus both Server doctor failed and Site doctor failed in stderr establishes that a server failure
// does not short-circuit site diagnostics and that the final error reports both failed scopes.
#[test]
fn root_doctor_runs_site_diagnostics_after_a_server_failure() -> Result<()> {
    let env = TestEnv::new()?;
    let output = env.run(&["doctor"])?;

    assert!(!output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Checking deployment"), "site doctor did not run: {stdout}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Server doctor failed"), "missing server failure: {stderr}");
    assert!(stderr.contains("Site doctor failed"), "missing site failure: {stderr}");
    Ok(())
}

// Points site setup at an unreachable local SSH port and runs it non-interactively after init. The Site readiness check
// failed error without the usual rerun hint establishes that setup stops at the missing server baseline instead of
// presenting the invocation as retryable when that prerequisite is absent.
#[test]
fn site_setup_stops_at_missing_server_baseline() -> Result<()> {
    let env = TestEnv::new()?;
    let init =
        env.run(&["init", "--non-interactive", "--project-name", "atlas", "--host", "127.0.0.1", "--port", "1"])?;
    assert!(init.status.success(), "init failed: {}", String::from_utf8_lossy(&init.stderr));

    let output = env.run(&["site", "setup", "--yes"])?;
    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Site readiness check failed"), "unexpected stderr: {stderr}");
    assert!(!stderr.contains("rerun `bonesdeploy site setup --yes`"), "unexpected stderr: {stderr}");
    Ok(())
}
