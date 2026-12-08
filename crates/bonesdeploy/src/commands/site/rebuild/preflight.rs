use std::process::Command;

use anyhow::{Result, bail};
use bonesdeploy_core::config::Bones;
use bonesinfra::manifest::{ArtifactState, ManifestReport};

use crate::commands::site::readiness;
use crate::infra;
use crate::ui::output;

pub(super) fn check_local_project() -> Result<()> {
    readiness::ensure_project_ready()
}

/// Warns when the working tree has uncommitted changes.
///
/// The rebuild renders `infra/` templates from the working tree rather than
/// from a committed release, so uncommitted edits change what is applied. This
/// is a warning only; rebuild must stay usable while iterating on templates.
pub(super) fn warn_about_uncommitted_changes() {
    let Ok(result) = Command::new("git").args(["status", "--porcelain"]).output() else {
        return;
    };
    if result.status.success() && !result.stdout.is_empty() {
        println!(
            "{} Site rebuild renders `infra/` from this working tree; uncommitted changes are included.",
            output::pending_marker()
        );
    }
}

/// Warns when the installed remote BonesRemote looks older than this CLI.
///
/// The probe is best-effort: an unreachable or older host never blocks the
/// rebuild because server readiness is checked separately.
pub(super) async fn warn_about_remote_version(config: &Bones) {
    let Some(remote) = infra::remote_version(config).await else {
        return;
    };
    let local = env!("CARGO_PKG_VERSION");
    if version_is_older(&remote, local) {
        println!(
            "{} Remote bonesremote {remote} looks older than bonesdeploy {local}; run `bonesdeploy update` before rebuilding.",
            output::pending_marker()
        );
    }
}

/// Verifies that switching the runtime did not lose an artifact or service
/// that was healthy before the rebuild.
///
/// Missing artifacts before the rebuild are allowed to appear afterwards;
/// present artifacts becoming missing is a regression.
///
/// # Errors
/// Returns an error naming the first artifact or service that regressed, with
/// the rerun guidance that matches the no-rollback contract.
pub(super) fn verify_manifest_not_regressed(before: &ManifestReport, after: &ManifestReport) -> Result<()> {
    for previous in before.entries.iter().filter(|entry| entry.state == ArtifactState::Present) {
        let current = after.entries.iter().find(|entry| entry.path == previous.path);
        if !current.is_some_and(|entry| entry.state == ArtifactState::Present) {
            bail!(
                "Site rebuild lost declared artifact {} ({}).\n\nNext: rerun `bonesdeploy site rebuild` to converge, then inspect with `bonesdeploy site doctor`. The previous generation is not restored automatically.",
                previous.name,
                previous.path
            );
        }
    }
    for previous in before.managed_services.iter().filter(|service| service.running) {
        let current = after.managed_services.iter().find(|service| service.unit == previous.unit);
        if !current.is_some_and(|service| service.running) {
            bail!(
                "Site rebuild left {} ({}) stopped.\n\nNext: rerun `bonesdeploy site rebuild` to converge, then inspect with `bonesdeploy site doctor`. The previous generation is not restored automatically.",
                previous.name,
                previous.unit
            );
        }
    }
    Ok(())
}

fn version_is_older(remote: &str, local: &str) -> bool {
    match (parse_version(remote), parse_version(local)) {
        (Some(remote), Some(local)) => remote < local,
        _ => false,
    }
}

fn parse_version(value: &str) -> Option<(u64, u64, u64)> {
    let core = value.split(['-', '+']).next()?;
    let mut parts = core.split('.');
    let version = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    parts.next().is_none().then_some(version)
}

#[cfg(test)]
mod tests {
    use anyhow::{Result, anyhow};

    use bonesinfra::manifest::{
        ArtifactKind, ArtifactState, ManifestReport, ManifestStrategy, ResolvedArtifact, ResolvedService,
    };

    use super::{verify_manifest_not_regressed, version_is_older};

    fn report(entries: Vec<(&str, ArtifactState)>, services: Vec<(&str, bool)>) -> ManifestReport {
        ManifestReport {
            strategy: ManifestStrategy {
                framework: "static".to_owned(),
                mode: "static".to_owned(),
                backend: "native".to_owned(),
                ssl: false,
            },
            entries: entries
                .into_iter()
                .map(|(path, state)| ResolvedArtifact {
                    name: path.to_owned(),
                    path: path.to_owned(),
                    kind: ArtifactKind::File,
                    owner: "runtime".to_owned(),
                    state,
                    actual_kind: None,
                })
                .collect(),
            managed_services: services
                .into_iter()
                .map(|(unit, running)| ResolvedService {
                    name: unit.to_owned(),
                    unit: unit.to_owned(),
                    owner: "runtime".to_owned(),
                    running,
                    enabled: running,
                })
                .collect(),
            compose: None,
        }
    }

    #[test]
    fn remote_version_older_than_the_cli_is_detected() {
        assert!(version_is_older("2.0.6", "2.0.7"));
        assert!(version_is_older("1.9.9", "2.0.0"));
        assert!(!version_is_older("2.0.7", "2.0.7"));
        assert!(!version_is_older("2.0.8", "2.0.7"));
        assert!(!version_is_older("unknown", "2.0.7"));
        assert!(!version_is_older("2.0", "2.0.7"));
    }

    #[test]
    fn present_artifact_that_disappears_after_rebuild_fails_verification() -> Result<()> {
        let before = report(vec![("/etc/systemd/system/atlas-nginx.service", ArtifactState::Present)], vec![]);
        let after = report(vec![("/etc/systemd/system/atlas-nginx.service", ArtifactState::Missing)], vec![]);

        let error =
            verify_manifest_not_regressed(&before, &after).err().ok_or_else(|| anyhow!("regression must fail"))?;

        let message = format!("{error:#}");
        assert!(message.contains("atlas-nginx.service"), "{message}");
        assert!(message.contains("rerun `bonesdeploy site rebuild`"), "{message}");
        Ok(())
    }

    #[test]
    fn artifact_that_appears_during_rebuild_is_not_a_regression() -> Result<()> {
        let before = report(vec![("/srv/conf/atlas/nginx.conf", ArtifactState::Missing)], vec![]);
        let after = report(vec![("/srv/conf/atlas/nginx.conf", ArtifactState::Present)], vec![]);

        verify_manifest_not_regressed(&before, &after)?;
        Ok(())
    }

    #[test]
    fn service_that_stops_during_rebuild_fails_verification() -> Result<()> {
        let before = report(vec![], vec![("atlas-nginx.service", true)]);
        let after = report(vec![], vec![("atlas-nginx.service", false)]);

        let error =
            verify_manifest_not_regressed(&before, &after).err().ok_or_else(|| anyhow!("stopped service must fail"))?;

        let message = format!("{error:#}");
        assert!(message.contains("atlas-nginx.service"), "{message}");
        assert!(message.contains("not restored automatically"), "{message}");
        Ok(())
    }

    #[test]
    fn services_that_were_already_stopped_or_newly_started_pass_verification() -> Result<()> {
        let before = report(vec![], vec![("atlas-queue.service", false)]);
        let after = report(vec![], vec![("atlas-queue.service", false), ("atlas-nginx.service", true)]);

        verify_manifest_not_regressed(&before, &after)?;
        Ok(())
    }
}
