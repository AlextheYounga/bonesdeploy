mod common;

use anyhow::Result;

fn assert_usage_rejected(args: &[&str], expected_fragment: &str) -> Result<()> {
    let output = common::run(args)?;
    assert_eq!(output.status.code(), Some(2), "clap usage errors should exit with code 2: {args:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains(expected_fragment),
        "usage error for {args:?} should mention {expected_fragment:?}: {stderr}"
    );
    Ok(())
}

fn assert_reaches_command_handler(args: &[&str], expected_command: &str) -> Result<()> {
    let output = common::run(args)?;
    assert_eq!(
        output.status.code(),
        Some(1),
        "{args:?} should be accepted and fail in its command handler, not during argument parsing"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    let expected = format!("{expected_command} requires root authority");
    assert!(
        stderr.contains(&expected),
        "{args:?} should reach {expected_command}'s root-authority check; stderr: {stderr}"
    );
    Ok(())
}

#[test]
fn exhaustive_doctor_requires_a_site() -> Result<()> {
    assert_usage_rejected(&["doctor", "--exhaustive"], "--site")
}

#[test]
fn exhaustive_doctor_accepts_a_site() -> Result<()> {
    assert_reaches_command_handler(&["doctor", "--site", "atlas", "--exhaustive"], "bonesremote doctor")
}

#[test]
fn config_sync_rejects_the_removed_config_stdin_option() -> Result<()> {
    assert_usage_rejected(&["config", "sync", "--site", "atlas", "--config-stdin"], "--config-stdin")
}

#[test]
fn config_sync_accepts_a_site_argument() -> Result<()> {
    assert_reaches_command_handler(&["config", "sync", "--site", "atlas"], "bonesremote config sync")
}

#[test]
fn deploy_accepts_the_artifact_only_form() -> Result<()> {
    assert_reaches_command_handler(&["deploy", "--site", "atlas"], "bonesremote artifact deploy")
}

#[test]
fn deploy_rejects_the_removed_config_stdin_option() -> Result<()> {
    assert_usage_rejected(&["deploy", "--site", "atlas", "--config-stdin"], "--config-stdin")
}

#[test]
fn deploy_rejects_the_removed_artifact_stdin_option() -> Result<()> {
    assert_usage_rejected(&["deploy", "--site", "atlas", "--artifact-stdin"], "--artifact-stdin")
}

#[test]
fn deploy_rejects_the_removed_revision_option() -> Result<()> {
    assert_usage_rejected(&["deploy", "--site", "atlas", "--revision", "main"], "--revision")
}

#[test]
fn remove_site_accepts_a_site_argument() -> Result<()> {
    assert_reaches_command_handler(&["remove-site", "--site", "atlas"], "bonesremote remove-site")
}

#[test]
fn shared_commands_accept_a_site_argument() -> Result<()> {
    for (command, handler) in
        [("import", "bonesremote shared import"), ("install-environment", "bonesremote shared install-environment")]
    {
        assert_reaches_command_handler(&["shared", command, "--site", "atlas"], handler)?;
    }
    Ok(())
}

#[test]
fn shared_commands_require_a_site_argument() -> Result<()> {
    for command in ["import", "install-environment"] {
        assert_usage_rejected(&["shared", command], "--site")?;
    }
    Ok(())
}

#[test]
fn shared_commands_reject_extra_path_arguments() -> Result<()> {
    for command in ["import", "install-environment"] {
        assert_usage_rejected(&["shared", command, "--site", "atlas", "/tmp/shared"], "/tmp/shared")?;
    }
    Ok(())
}
