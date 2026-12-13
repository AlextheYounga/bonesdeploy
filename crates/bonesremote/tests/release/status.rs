use bonesremote::release::state::{DeploymentPhase, DeploymentRecord, ProcessIdentity};
use bonesremote::release::status::{ReleaseStatus, status_for};

fn record(release: &str, phase: DeploymentPhase) -> DeploymentRecord {
    DeploymentRecord::new(
        release.to_string(),
        String::from("revision"),
        phase,
        ProcessIdentity::new(1, 1, String::from("2026-08-04T19:03:21Z")),
    )
}

#[test]
fn switched_but_unverified_release_is_interrupted_not_active() {
    let active = record("candidate", DeploymentPhase::Activated);

    assert_eq!(status_for("candidate", Some("candidate"), Some(&active), None, false), ReleaseStatus::Interrupted);
}

#[test]
fn live_in_flight_phases_use_the_documented_public_vocabulary() {
    for (phase, expected) in [
        (DeploymentPhase::Created, ReleaseStatus::Building),
        (DeploymentPhase::Received, ReleaseStatus::Building),
        (DeploymentPhase::Materialized, ReleaseStatus::Building),
        (DeploymentPhase::Promoted, ReleaseStatus::Preparing),
        (DeploymentPhase::Prepared, ReleaseStatus::Preparing),
        (DeploymentPhase::Sealed, ReleaseStatus::Preparing),
        (DeploymentPhase::Activated, ReleaseStatus::Preparing),
    ] {
        let active = record("candidate", phase);
        assert_eq!(status_for("candidate", None, Some(&active), None, true), expected);
    }
}

#[test]
fn failed_release_is_interrupted_rather_than_pending() {
    let active = record("candidate", DeploymentPhase::Failed);

    assert_eq!(status_for("candidate", Some("candidate"), Some(&active), None, false), ReleaseStatus::Interrupted);
}

#[test]
fn cleanup_pending_release_still_counts_as_active() {
    let active = record("current", DeploymentPhase::CleanupPending);

    assert_eq!(status_for("current", Some("current"), Some(&active), None, false), ReleaseStatus::Active);
}

#[test]
fn release_directories_without_a_record_project_active_previous_or_interrupted() {
    assert_eq!(status_for("current", Some("current"), None, None, false), ReleaseStatus::Active);
    assert_eq!(status_for("older", Some("current"), None, None, false), ReleaseStatus::Previous);
    assert_eq!(status_for("staged", Some("current"), None, Some("staged"), false), ReleaseStatus::Interrupted);
}

#[test]
fn public_status_names_are_the_documented_vocabulary() {
    assert_eq!(ReleaseStatus::Active.as_str(), "active");
    assert_eq!(ReleaseStatus::Building.as_str(), "building");
    assert_eq!(ReleaseStatus::Preparing.as_str(), "preparing");
    assert_eq!(ReleaseStatus::Interrupted.as_str(), "interrupted");
    assert_eq!(ReleaseStatus::Previous.as_str(), "previous");
}
