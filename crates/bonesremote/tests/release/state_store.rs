use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use bonesdeploy_core::paths;

use bonesremote::release::state::record::{DeploymentPhase, DeploymentRecord};
use bonesremote::release::state::store::{read_state, state_path};
use bonesremote::release::state::{
    ProcessIdentity, ScopedSitesRoot, clear_active_deployment, durable_previous_release, override_sites_root,
    retain_release_origins, write_active_deployment,
};

fn temp_root(test_name: &str) -> Result<(ScopedSitesRoot, PathBuf)> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0_u128, |duration| duration.as_nanos());
    let path = env::temp_dir().join(format!("bonesremote_store_{}_{}_{}", process::id(), nanos, test_name));
    fs::create_dir_all(&path)?;
    Ok((override_sites_root(path.clone()), path))
}

#[test]
fn pruning_keeps_origins_for_retained_releases_even_when_the_origin_was_removed() -> Result<()> {
    let (_guard, root) = temp_root("retain_origins")?;
    let mut old = DeploymentRecord::new(
        String::from("20260803_190321"),
        String::from("old"),
        DeploymentPhase::Verified,
        ProcessIdentity::new(1234, 42, String::from("2026-08-03T19:03:21Z")),
    );
    old.set_previous_release(Some(String::from("20260802_190321")));
    write_active_deployment("unitapp", &old)?;
    clear_active_deployment("unitapp")?;

    let mut current = DeploymentRecord::new(
        String::from("20260804_190321"),
        String::from("current"),
        DeploymentPhase::Verified,
        ProcessIdentity::new(1234, 42, String::from("2026-08-04T19:03:21Z")),
    );
    current.set_previous_release(Some(String::from("20260803_190321")));
    write_active_deployment("unitapp", &current)?;
    clear_active_deployment("unitapp")?;

    retain_release_origins("unitapp", &[String::from("20260804_190321")])?;

    let state = read_state("unitapp")?;
    assert!(state.previous_release("20260803_190321").is_none(), "pruned release lineage is dropped");
    assert_eq!(
        state.previous_release("20260804_190321"),
        Some("20260803_190321"),
        "retained release keeps its origin so rollback can refuse a pruned target instead of sorting"
    );
    fs::remove_dir_all(root).ok();
    Ok(())
}

#[test]
fn older_state_without_release_origins_still_parses() -> Result<()> {
    let (_guard, root) = temp_root("older_state")?;
    let state_path = state_path("unitapp");
    if let Some(parent) = state_path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(
        &state_path,
        r#"{"schema_version":1,"active":{"release":"20260804_190321","source_revision":"revision","phase":"verified","pid":1234,"process_start_ticks":42,"started_at":"2026-08-04T19:03:21Z","previous_release":"20260803_190321"}}"#,
    )?;

    let state = read_state("unitapp")?;
    assert!(state.previous_release("20260804_190321").is_none(), "older state has no archived origins");
    assert_eq!(
        durable_previous_release("unitapp", "20260804_190321")?,
        Some(String::from("20260803_190321")),
        "a still-present committed record remains a compatibility source"
    );
    fs::remove_dir_all(root).ok();
    Ok(())
}

#[test]
fn previous_active_and_staged_are_migrated_into_the_store() -> Result<()> {
    let (_guard, root) = temp_root("migrate")?;
    let site_root = root.join("unitapp");
    fs::create_dir_all(&site_root)?;
    fs::write(
        site_root.join(paths::ACTIVE_DEPLOYMENT_FILE),
        r#"{"release":"20260101_000000","pid":1234,"phase":"building","started_at":"2026-08-04T19:03:21Z"}"#,
    )?;
    fs::write(site_root.join(paths::STAGED_RELEASE_FILE), "20260101_000000\n")?;

    let state = read_state("unitapp")?;

    let active = state.active().ok_or_else(|| anyhow::anyhow!("previous active deployment must be migrated"))?;
    assert_eq!(active.phase(), &DeploymentPhase::Created);
    assert_eq!(state.staged_release(), Some("20260101_000000"));
    assert!(state_path("unitapp").exists(), "migration must persist the store");
    assert!(!site_root.join(paths::ACTIVE_DEPLOYMENT_FILE).exists(), "previous active file must be removed");
    assert!(!site_root.join(paths::STAGED_RELEASE_FILE).exists(), "previous staged file must be removed");
    fs::remove_dir_all(root).ok();
    Ok(())
}
