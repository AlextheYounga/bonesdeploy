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

// Verifies the CLI rejects `doctor --exhaustive` during argument parsing when `--site` is omitted, with clap's usage exit code and a diagnostic naming the missing option. This prevents an exhaustive diagnostic from running without a target site; the stderr assertion distinguishes the intended validation failure from a later command error.
#[test]
fn exhaustive_doctor_requires_a_site() -> Result<()> {
    assert_usage_rejected(&["doctor", "--exhaustive"], "--site")
}

// Verifies `doctor --site atlas --exhaustive` passes argument validation and reaches the doctor handler's root-authority check. The exit-code and handler-specific stderr assertions protect the supported exhaustive-doctor invocation from being accidentally rejected or rerouted by CLI changes.
#[test]
fn exhaustive_doctor_accepts_a_site() -> Result<()> {
    assert_reaches_command_handler(&["doctor", "--site", "atlas", "--exhaustive"], "bonesremote doctor")
}

// Ensures `config sync` no longer accepts the removed `--config-stdin` interface, even with a valid site. Rejecting it at parse time with a diagnostic naming the option prevents scripts from silently using an obsolete configuration-input path; the usage exit code establishes that rejection occurs before the handler.
#[test]
fn config_sync_rejects_the_removed_config_stdin_option() -> Result<()> {
    assert_usage_rejected(&["config", "sync", "--site", "atlas", "--config-stdin"], "--config-stdin")
}

// Verifies the supported `config sync --site atlas` form reaches the config-sync handler rather than failing in clap. This protects the site-targeted configuration synchronization entry point from argument-router regressions, as shown by the handler's root-authority error.
#[test]
fn config_sync_accepts_a_site_argument() -> Result<()> {
    assert_reaches_command_handler(&["config", "sync", "--site", "atlas"], "bonesremote config sync")
}

// Verifies `deploy --site atlas` is accepted as the artifact-only deployment form and reaches the artifact deploy handler. This keeps the streamlined deployment interface available without legacy input flags; the root-authority diagnostic confirms parsing succeeded and command dispatch selected the intended handler.
#[test]
fn deploy_accepts_the_artifact_only_form() -> Result<()> {
    assert_reaches_command_handler(&["deploy", "--site", "atlas"], "bonesremote artifact deploy")
}

// Ensures the deploy parser rejects the removed `--config-stdin` option instead of accepting a legacy configuration stream alongside the site argument. This keeps obsolete input modes from reaching deployment logic and ambiguously changing its source of truth; the usage exit code and option-specific diagnostic verify parse-time rejection.
#[test]
fn deploy_rejects_the_removed_config_stdin_option() -> Result<()> {
    assert_usage_rejected(&["deploy", "--site", "atlas", "--config-stdin"], "--config-stdin")
}

// Ensures `deploy` rejects the removed `--artifact-stdin` flag rather than silently accepting an obsolete artifact transport. This protects the artifact-only command contract from reverting to ambiguous input handling; clap's usage exit code and a diagnostic naming the flag establish that the legacy form is refused before dispatch.
#[test]
fn deploy_rejects_the_removed_artifact_stdin_option() -> Result<()> {
    assert_usage_rejected(&["deploy", "--site", "atlas", "--artifact-stdin"], "--artifact-stdin")
}

// Verifies `deploy --revision` is no longer accepted, so callers cannot supply a legacy revision override outside the artifact manifest. This keeps deployment identity tied to the received artifact rather than divergent CLI input; the parse-time exit code and revision-specific error protect that contract.
#[test]
fn deploy_rejects_the_removed_revision_option() -> Result<()> {
    assert_usage_rejected(&["deploy", "--site", "atlas", "--revision", "main"], "--revision")
}

// Verifies `remove-site --site atlas` is parsed as a valid site-targeted decommissioning request and reaches the remove-site handler. This protects the supported removal interface from CLI regressions; the handler-specific root-authority error demonstrates that argument validation and dispatch both succeeded.
#[test]
fn remove_site_accepts_a_site_argument() -> Result<()> {
    assert_reaches_command_handler(&["remove-site", "--site", "atlas"], "bonesremote remove-site")
}

// Verifies both `shared import` and `shared install-environment` accept `--site` and dispatch to their respective command handlers. This protects site-scoped shared-resource operations from routing or argument-definition regressions; each handler's distinct root-authority diagnostic confirms the intended command was reached.
#[test]
fn shared_commands_accept_a_site_argument() -> Result<()> {
    for (command, handler) in
        [("import", "bonesremote shared import"), ("install-environment", "bonesremote shared install-environment")]
    {
        assert_reaches_command_handler(&["shared", command, "--site", "atlas"], handler)?;
    }
    Ok(())
}

// Ensures both shared-resource subcommands reject invocation without `--site` before any handler runs. This prevents imports or environment installation from operating without an explicit site boundary; for each command, the usage exit code and missing-site diagnostic establish the required validation.
#[test]
fn shared_commands_require_a_site_argument() -> Result<()> {
    for command in ["import", "install-environment"] {
        assert_usage_rejected(&["shared", command], "--site")?;
    }
    Ok(())
}

// Verifies `shared import` and `shared install-environment` reject a positional path even when a valid site is supplied. This keeps their interfaces from accepting ambiguous filesystem inputs that the handlers do not support; both commands must produce a usage error identifying the unexpected path.
#[test]
fn shared_commands_reject_extra_path_arguments() -> Result<()> {
    for command in ["import", "install-environment"] {
        assert_usage_rejected(&["shared", command, "--site", "atlas", "/tmp/shared"], "/tmp/shared")?;
    }
    Ok(())
}
