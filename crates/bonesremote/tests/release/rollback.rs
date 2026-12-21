use std::fs;
use std::path::Path;

use anyhow::{Result, bail, ensure};
use bonesdeploy_core::paths;

use bonesremote::commands::release::recover::recover_site;
use bonesremote::release::state::{
    self as release_state, DeploymentPhase, read_active_deployment, write_active_deployment,
};

use super::{
    create_releases, deploy_release, deployment_record, rollback_to_previous, set_current, temp_root, verify_current,
};

const A: &str = "20260101_000000";
const B: &str = "20260102_000000";
const C: &str = "20260103_000000";
const D: &str = "20260104_000000";

fn project_root(root: &Path) -> String {
    root.join("project").to_string_lossy().into_owned()
}

// Verifies rollback lineage across A to B to C, a rollback to B, and a subsequent D deployment so the next rollback
// restores B rather than rejected C. The target and current-release assertions protect recovery from following
// timestamp order instead of the release actually replaced.
#[test]
fn rollback_after_rollback_restores_the_release_that_was_actually_replaced() -> Result<()> {
    let (_guard, root) = temp_root("c_b_d")?;
    let project_root = project_root(&root);
    create_releases(&project_root, &[A, B, C, D])?;
    set_current(&project_root, A)?;

    // B replaces A, C replaces B. The operator rolls C back to B.
    deploy_release("unitapp", &project_root, B, A)?;
    deploy_release("unitapp", &project_root, C, B)?;
    let target = rollback_to_previous("unitapp", &project_root, || verify_current(&project_root, B))?;
    assert_eq!(target, B);
    verify_current(&project_root, B)?;

    // D is deployed from B and replaces it.
    deploy_release("unitapp", &project_root, D, B)?;
    verify_current(&project_root, D)?;

    let target = rollback_to_previous("unitapp", &project_root, || verify_current(&project_root, B))?;
    assert_eq!(target, B, "rollback must restore B, not the rejected C");
    verify_current(&project_root, B)?;

    fs::remove_dir_all(root).ok();
    Ok(())
}

// Verifies that a failed restart of rollback target A triggers compensation back to original release B and returns
// the verification error. The restart sequence, current symlink, and cleared active-deployment record protect the
// running site from an unverified target or stale deployment state.
#[test]
fn rollback_restores_and_verifies_the_original_release_when_target_restart_fails() -> Result<()> {
    let (_guard, root) = temp_root("restart_failure")?;
    let project_root = project_root(&root);
    create_releases(&project_root, &[A, B])?;
    set_current(&project_root, A)?;
    deploy_release("unitapp", &project_root, B, A)?;

    let mut restarts = Vec::new();
    let result = rollback_to_previous("unitapp", &project_root, || {
        let current = release_state::current_release_name(&project_root)?;
        restarts.push(current);
        if restarts.len() == 1 {
            bail!("target service failed verification");
        }
        Ok(())
    });

    let Err(error) = result else {
        bail!("a rollback whose target fails verification must fail");
    };
    ensure!(format!("{error:#}").contains("target service failed verification"), "{error:#}");
    assert_eq!(restarts, vec![A.to_string(), B.to_string()], "original release must be restarted after compensation");
    verify_current(&project_root, B)?;
    ensure!(read_active_deployment("unitapp")?.is_none(), "rollback failure leaves no active record");

    fs::remove_dir_all(root).ok();
    Ok(())
}

// Verifies that legacy site state with no recorded deployment origin falls back to the sorted predecessor B. The
// successful target switch protects rollback availability for installations created before durable origin tracking.
#[test]
fn older_state_without_recorded_origin_rolls_back_to_the_sorted_predecessor() -> Result<()> {
    let (_guard, root) = temp_root("older_state")?;
    let project_root = project_root(&root);
    create_releases(&project_root, &[A, B, C])?;
    set_current(&project_root, C)?;

    // Releases from older versions have no durable origin state at all.
    let target = rollback_to_previous("unitapp", &project_root, || verify_current(&project_root, B))?;

    assert_eq!(target, B);
    verify_current(&project_root, B)?;
    fs::remove_dir_all(root).ok();
    Ok(())
}

// Verifies that recovery preserves a compatible older committed record and that its recorded previous release B remains
// the rollback target instead of sorted predecessor C. The recovered phase, origin, and final current release protect
// rollback correctness across state-schema upgrades without quarantining usable state.
#[test]
fn older_state_committed_record_supplies_the_rollback_target_after_recovery() -> Result<()> {
    let (_guard, root) = temp_root("older_committed")?;
    let project_root = project_root(&root);
    create_releases(&project_root, &[B, C, D])?;
    set_current(&project_root, D)?;
    let site_root = root.join("unitapp");
    fs::create_dir_all(&site_root)?;
    fs::write(
        site_root.join(paths::DEPLOYMENT_STATE_FILE),
        r#"{"schema_version":1,"active":{"release":"20260104_000000","source_revision":"revision","phase":"verified","pid":1234,"process_start_ticks":42,"started_at":"2026-08-04T19:03:21Z","previous_release":"20260102_000000"}}"#,
    )?;

    recover_site("unitapp")?;
    ensure!(!site_root.join(paths::RECOVERY_DIR).exists(), "older compatible state must not be quarantined");
    let active = read_active_deployment("unitapp")?
        .ok_or_else(|| anyhow::anyhow!("older committed record must remain readable after recovery"))?;
    assert_eq!(active.phase(), &DeploymentPhase::Verified);
    assert_eq!(active.previous_release(), Some(B));

    let target = rollback_to_previous("unitapp", &project_root, || verify_current(&project_root, B))?;
    assert_eq!(target, B, "the still-present committed record remains the compatibility source, not sorted C");
    verify_current(&project_root, B)?;

    fs::remove_dir_all(root).ok();
    Ok(())
}

// Verifies that an interrupted activation record blocks rollback before any restart or symlink change. The retained
// phase, previous release, and durable origin assertions protect both the running release and the information needed
// to recover the interrupted deployment safely.
#[test]
fn interrupted_record_blocks_rollback_and_preserves_its_restoration_target() -> Result<()> {
    let (_guard, root) = temp_root("interrupted_record")?;
    let project_root = project_root(&root);
    create_releases(&project_root, &[B, C, D])?;
    set_current(&project_root, D)?;
    write_active_deployment("unitapp", &deployment_record(D, Some(B), DeploymentPhase::Activated))?;

    let mut restarted = false;
    let Err(error) = rollback_to_previous("unitapp", &project_root, || {
        restarted = true;
        verify_current(&project_root, B)
    }) else {
        bail!("an interrupted activation must block rollback");
    };

    ensure!(error.to_string().contains("still active or interrupted"), "{error:#}");
    assert!(!restarted, "rollback must not repoint current while an activation is interrupted");
    verify_current(&project_root, D)?;
    let active =
        read_active_deployment("unitapp")?.ok_or_else(|| anyhow::anyhow!("interrupted record must be retained"))?;
    assert_eq!(active.phase(), &DeploymentPhase::Activated);
    assert_eq!(active.previous_release(), Some(B));
    assert_eq!(
        release_state::durable_previous_release("unitapp", D)?,
        Some(B.to_string()),
        "the restoration target remains recorded before completion archives it"
    );

    fs::remove_dir_all(root).ok();
    Ok(())
}
