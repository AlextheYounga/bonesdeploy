use bonesdeploy::infra::{artifact_deploy_command, remove_site_command, sync_control_plane_command, version_is_older};
use bonesdeploy::infra::{git, ssh};

#[test]
fn artifact_deploy_command_uses_the_current_remote_cli_form() {
    assert_eq!(artifact_deploy_command("demo"), "sudo -n bonesremote deploy --site 'demo'");
}

#[test]
fn sync_command_is_the_other_sudoed_deploy_command() {
    assert_eq!(sync_control_plane_command("demo"), "sudo -n bonesremote config sync --site 'demo'");
}

#[test]
fn remove_site_command_runs_a_sudoed_remote_cleanup() {
    assert_eq!(remove_site_command("demo"), "sudo -n bonesremote remove-site --site 'demo'");
}

#[test]
fn branch_validation_uses_git_reference_rules() {
    assert!(git::validate_branch("release/production").is_ok());
    assert!(git::validate_branch("release..production").is_err());
    assert!(git::validate_branch("-production").is_err());
}

#[test]
fn shell_quote_preserves_single_quotes() {
    assert_eq!(ssh::shell_quote("site's"), "'site'\\''s'");
}

#[test]
fn an_older_remote_version_is_detected_against_the_local_cli() {
    assert!(version_is_older("2.0.6", "2.0.7"));
    assert!(version_is_older("1.9.9", "2.0.0"));
    assert!(!version_is_older("2.0.7", "2.0.7"));
    assert!(!version_is_older("2.0.8", "2.0.7"));
    assert!(!version_is_older("2.0.7-rc.1", "2.0.7"));
    assert!(!version_is_older("unknown", "2.0.7"));
    assert!(!version_is_older("2.0", "2.0.7"));
}
