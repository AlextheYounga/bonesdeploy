use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use bonesdeploy_core::paths;
use bonesremote::commands::deploy::rollback::switch_and_verify;
use bonesremote::release::rollback::select_target;
use bonesremote::release::state::{
    self as release_state, DeploymentPhase, DeploymentRecord, ProcessIdentity, ScopedSitesRoot, override_sites_root,
};

fn temp_root(test_name: &str) -> Result<(ScopedSitesRoot, PathBuf)> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0_u128, |duration| duration.as_nanos());
    let path = env::temp_dir().join(format!("bonesremote_rollback_{}_{}_{}", process::id(), nanos, test_name));
    fs::create_dir_all(&path)?;
    Ok((override_sites_root(path.clone()), path))
}

fn record(release: &str, previous: Option<&str>) -> DeploymentRecord {
    let mut record = DeploymentRecord::new(
        release.to_string(),
        String::from("revision"),
        DeploymentPhase::Verified,
        ProcessIdentity::new(1, 1, String::from("2026-08-04T19:03:21Z")),
    );
    record.set_previous_release(previous.map(str::to_string));
    record
}

fn make_release(project_root: &str, name: &str) -> Result<()> {
    fs::create_dir_all(release_state::release_dir(project_root, name))?;
    Ok(())
}

fn set_current(project_root: &str, name: &str) -> Result<()> {
    let current = PathBuf::from(project_root).join(paths::CURRENT_LINK);
    release_state::point_symlink_atomically(&current, &release_state::release_dir(project_root, name))
}

/// Simulates a committed deployment by writing its record and clearing it, so
/// the committed origin is archived in durable state exactly as completion does.
fn deploy(site: &str, release: &str, previous: &str) -> Result<()> {
    release_state::write_active_deployment(site, &record(release, Some(previous)))?;
    release_state::clear_active_deployment(site)
}

#[test]
fn rollback_after_rollback_restores_the_release_that_was_actually_replaced() -> Result<()> {
    let (_guard, root) = temp_root("c_b_d")?;
    let project_root = root.join("project").to_string_lossy().into_owned();
    for release in ["20260101_000000", "20260102_000000", "20260103_000000", "20260104_000000"] {
        make_release(&project_root, release)?;
    }

    // B replaces A, C replaces B. The operator rolls C back to B.
    deploy("unitapp", "20260102_000000", "20260101_000000")?;
    deploy("unitapp", "20260103_000000", "20260102_000000")?;
    set_current(&project_root, "20260102_000000")?;

    // D is deployed from B and replaces it.
    deploy("unitapp", "20260104_000000", "20260102_000000")?;
    set_current(&project_root, "20260104_000000")?;

    let releases = release_state::list_releases_sorted(&project_root)?;
    let durable = release_state::durable_previous_release("unitapp", "20260104_000000")?;
    let target = select_target("20260104_000000", &releases, durable.as_deref())?;

    assert_eq!(target, "20260102_000000", "rollback must restore B, not the rejected C");

    switch_and_verify(&project_root, "20260104_000000", &target, || Ok(()))?;
    assert_eq!(
        fs::read_link(PathBuf::from(&project_root).join(paths::CURRENT_LINK))?,
        release_state::release_dir(&project_root, "20260102_000000")
    );

    fs::remove_dir_all(root).ok();
    Ok(())
}

#[test]
fn missing_durable_target_is_refused_instead_of_falling_back_to_a_rejected_release() -> Result<()> {
    let (_guard, root) = temp_root("missing_durable")?;
    let project_root = root.join("project").to_string_lossy().into_owned();
    for release in ["20260101_000000", "20260103_000000", "20260104_000000"] {
        make_release(&project_root, release)?;
    }

    let releases = release_state::list_releases_sorted(&project_root)?;
    let Err(error) = select_target("20260104_000000", &releases, Some("20260102_000000")) else {
        anyhow::bail!("a pruned durable target must not silently become the sorted predecessor");
    };

    assert!(format!("{error:#}").contains("no longer available"));
    assert!(!error.to_string().contains("20260103_000000"), "the rejected sorted predecessor is not chosen");

    fs::remove_dir_all(root).ok();
    Ok(())
}

#[test]
fn older_state_without_history_uses_sorted_directory_order() -> Result<()> {
    let (_guard, root) = temp_root("older_state")?;
    let project_root = root.join("project").to_string_lossy().into_owned();
    for release in ["20260101_000000", "20260102_000000", "20260103_000000"] {
        make_release(&project_root, release)?;
    }

    let releases = release_state::list_releases_sorted(&project_root)?;
    let target = select_target("20260103_000000", &releases, None)?;

    assert_eq!(target, "20260102_000000");
    fs::remove_dir_all(root).ok();
    Ok(())
}

#[test]
fn interrupted_record_keeps_the_restoration_target_even_before_it_is_archived() -> Result<()> {
    let (_guard, root) = temp_root("interrupted_record")?;
    let mut switched = record("20260104_000000", Some("20260102_000000"));
    switched.set_phase(DeploymentPhase::Activated);
    release_state::write_active_deployment("unitapp", &switched)?;

    assert_eq!(
        release_state::durable_previous_release("unitapp", "20260104_000000")?,
        Some(String::from("20260102_000000"))
    );

    fs::remove_dir_all(root).ok();
    Ok(())
}
