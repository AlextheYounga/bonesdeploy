use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, ensure};
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::paths;
use bonesremote::release::SiteMutation;
use bonesremote::release::lifecycle::activate::{ActivationFailure, ReleaseActivation};
use bonesremote::release::rollback as release_rollback;
use bonesremote::release::state::{
    self as release_state, DeploymentLock, DeploymentPhase, DeploymentRecord, ProcessIdentity, ScopedSitesRoot,
    clear_active_deployment, override_sites_root, write_active_deployment,
};

fn temp_root(test_name: &str) -> Result<(ScopedSitesRoot, PathBuf)> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0_u128, |duration| duration.as_nanos());
    let path = env::temp_dir().join(format!("bonesremote_release_{}_{}_{}", process::id(), nanos, test_name));
    fs::create_dir_all(&path)?;
    Ok((override_sites_root(path.clone()), path))
}

fn create_releases(project_root: &str, releases: &[&str]) -> Result<()> {
    for release in releases {
        fs::create_dir_all(release_state::release_dir(project_root, release))?;
    }
    Ok(())
}

fn current_link(project_root: &str) -> PathBuf {
    PathBuf::from(project_root).join(paths::CURRENT_LINK)
}

fn set_current(project_root: &str, release: &str) -> Result<()> {
    release_state::point_symlink_atomically(
        &current_link(project_root),
        &release_state::release_dir(project_root, release),
    )
}

fn verify_current(project_root: &str, expected: &str) -> Result<()> {
    let actual = fs::read_link(current_link(project_root))?;
    let expected_dir = release_state::release_dir(project_root, expected);
    ensure!(actual == expected_dir, "current points to {}, expected {}", actual.display(), expected_dir.display());
    Ok(())
}

fn deployment_record(release: &str, previous: Option<&str>, phase: DeploymentPhase) -> DeploymentRecord {
    let mut record = DeploymentRecord::new(
        release.to_string(),
        String::from("revision"),
        phase,
        ProcessIdentity::new(1, 1, String::from("2026-08-04T19:03:21Z")),
    );
    record.set_previous_release(previous.map(str::to_string));
    record
}

/// Performs a deployment cut-over through the real activation boundary, persists
/// each phase, and completes by clearing the committed record (archiving its origin).
fn deploy_release(site: &str, project_root: &str, release: &str, previous: &str) -> Result<()> {
    let candidate = release_state::release_dir(project_root, release);
    let previous_dir = release_state::release_dir(project_root, previous);
    let record = deployment_record(release, Some(previous), DeploymentPhase::Prepared);
    write_active_deployment(site, &record)?;

    let mut activation_record = record;
    let outcome = ReleaseActivation::new(Path::new(project_root), &candidate, &previous_dir).run(
        |phase| {
            activation_record.set_phase(phase);
            write_active_deployment(site, &activation_record)
        },
        || verify_current(project_root, release),
    );
    match outcome {
        Ok(()) => {}
        Err(ActivationFailure::Aborted(error) | ActivationFailure::RecoveryRequired(error)) => return Err(error),
    }

    clear_active_deployment(site)?;
    Ok(())
}

fn rollback_to_previous(site: &str, project_root: &str, restart: impl FnMut() -> Result<()>) -> Result<String> {
    let mut config = Bones::for_site(site);
    config.project_root = project_root.to_string();
    let lock = DeploymentLock::acquire(site)?;
    let mutation = SiteMutation::adopt(site, config, lock)?;
    Ok(release_rollback::run(&mutation, restart)?.previous)
}

#[path = "release/prune.rs"]
mod prune;
#[path = "release/rollback.rs"]
mod rollback;
