use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail};
use bonesdeploy_core::paths;

use bonesremote::commands::release::recover::recover_site;
use bonesremote::release::state::{
    self as release_state, DeploymentPhase, DeploymentRecord, ScopedSitesRoot, override_sites_root,
};

fn temp_root(test_name: &str) -> Result<(ScopedSitesRoot, PathBuf)> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0_u128, |duration| duration.as_nanos());
    let path = env::temp_dir().join(format!("bonesremote_recover_{test_name}_{}_{}", process::id(), nanos));
    fs::create_dir_all(&path)?;
    Ok((override_sites_root(path.clone()), path))
}

// Verifies recovery quarantines an unreadable deployment-state store instead of deleting it or continuing with corrupt state. This preserves evidence for diagnosis while returning the site to a recoverable state; the assertions require a quarantine entry and removal of the malformed active-state file after `recover_site` runs.
#[test]
fn recover_quarantines_malformed_store_state() -> Result<()> {
    let (_guard, root) = temp_root("malformed")?;
    let site_root = root.join("unitapp");
    fs::create_dir_all(&site_root)?;
    fs::write(site_root.join(paths::DEPLOYMENT_STATE_FILE), "{ not valid json")?;

    recover_site("unitapp")?;

    let quarantine = site_root.join(paths::RECOVERY_DIR);
    assert!(fs::read_dir(&quarantine)?.next().is_some(), "malformed state must be quarantined");
    assert!(!site_root.join(paths::DEPLOYMENT_STATE_FILE).exists());

    fs::remove_dir_all(root).ok();
    Ok(())
}

// Ensures recovery leaves a valid activated deployment record untouched and does not create quarantine artifacts. This avoids disrupting healthy sites during routine recovery; comparing the persisted release and phase and checking for no recovery directory establish the no-op guarantee.
#[test]
fn recover_is_noop_when_state_is_valid() -> Result<()> {
    let (_guard, root) = temp_root("valid")?;
    let record = DeploymentRecord::new(
        String::from("20260804_190321-46a0b75c-0000"),
        String::from("46a0b75c"),
        DeploymentPhase::Activated,
        release_state::ProcessIdentity::new(process::id(), 0, String::from("2026-08-04T19:03:21Z")),
    );
    release_state::write_active_deployment("unitapp", &record)?;

    recover_site("unitapp")?;

    let active = release_state::read_active_deployment("unitapp")?
        .ok_or_else(|| anyhow::anyhow!("valid active deployment must be preserved"))?;
    assert_eq!(active.release(), record.release());
    assert_eq!(active.phase(), &DeploymentPhase::Activated);
    assert!(!root.join("unitapp").join(paths::RECOVERY_DIR).exists());

    fs::remove_dir_all(root).ok();
    Ok(())
}

// Verifies recovery migrates legacy active and staged-release files into the current state store, mapping `building` to `Created` and `preparing` to `Prepared` rather than quarantining them. This preserves in-progress deployment information across the state-format upgrade; assertions on the migrated phases, staged release, removed legacy files, and absent quarantine establish the conversion.
#[test]
fn recover_migrates_previous_active_and_staged_state_instead_of_quarantining() -> Result<()> {
    for (legacy_phase, expected_phase) in
        [("building", DeploymentPhase::Created), ("preparing", DeploymentPhase::Prepared)]
    {
        let (_guard, root) = temp_root(&format!("previous_{legacy_phase}"))?;
        let site_root = root.join("unitapp");
        fs::create_dir_all(&site_root)?;
        fs::write(
            site_root.join(paths::ACTIVE_DEPLOYMENT_FILE),
            format!(
                r#"{{"release":"20260101_000000","pid":1234,"phase":"{legacy_phase}","started_at":"2026-08-04T19:03:21Z"}}"#
            ),
        )?;
        fs::write(site_root.join(paths::STAGED_RELEASE_FILE), "20260101_000000\n")?;

        recover_site("unitapp")?;

        assert!(site_root.join(paths::DEPLOYMENT_STATE_FILE).exists(), "previous state must migrate into the store");
        assert!(!site_root.join(paths::ACTIVE_DEPLOYMENT_FILE).exists());
        assert!(!site_root.join(paths::STAGED_RELEASE_FILE).exists());
        let state = release_state::read_site_state("unitapp")?;
        let active = state
            .active()
            .ok_or_else(|| anyhow::anyhow!("migrated active deployment must be present ({legacy_phase})"))?;
        assert_eq!(active.phase(), &expected_phase);
        assert_eq!(state.staged_release(), Some("20260101_000000"));
        assert!(!site_root.join(paths::RECOVERY_DIR).exists());

        fs::remove_dir_all(root).ok();
    }
    Ok(())
}

// Ensures recovery refuses to touch site state while a deployment lock is held, even when that state is malformed. This prevents recovery from racing an active deployment or destroying its diagnostic state; the error, retained malformed file, and absent quarantine directory verify both refusal and non-mutation.
#[test]
fn recover_refuses_while_a_deployment_holds_the_lock_without_moving_malformed_state() -> Result<()> {
    let (_guard, root) = temp_root("locked")?;
    let site_root = root.join("unitapp");
    fs::create_dir_all(&site_root)?;
    let malformed = site_root.join(paths::DEPLOYMENT_STATE_FILE);
    fs::write(&malformed, "{ not valid json")?;
    let _lock = release_state::DeploymentLock::acquire("unitapp")?;

    let Err(error) = recover_site("unitapp") else {
        bail!("recovery must refuse while a deployment holds the lock");
    };
    assert!(format!("{error:#}").contains("while a deployment is running"), "{error:#}");
    assert!(malformed.is_file(), "locked recovery must not move malformed state");
    assert!(!site_root.join(paths::RECOVERY_DIR).exists(), "locked recovery must not create quarantine");

    Ok(())
}
