use anyhow::Result;
use bonesdeploy_core::config::{self, Bones};
use bonesremote::control_plane;
use bonesremote::release::state::{self, DeploymentLock, DeploymentPhase, DeploymentRecord, ProcessIdentity};

fn config_ron(releases_keep: usize) -> Result<String> {
    let mut bones = Bones::for_site("atlas");
    bones.releases_keep = releases_keep;
    config::to_ron(&bones)
}

// Configuration synchronization must not overwrite a site's active snapshot while a deployment lock is held, because a concurrent sync could change the configuration under a running release. The test holds the lock, verifies the replacement is rejected and the original `releases_keep` value remains loadable, then releases the lock and confirms the same replacement succeeds. This protects snapshot integrity during deployment and the ability to sync once the site is idle.
#[test]
fn sync_cannot_replace_a_snapshot_while_the_site_is_locked() -> Result<()> {
    let root = tempfile::tempdir()?;
    let _sites = state::override_sites_root(root.path().join("sites"));
    let _conf = control_plane::override_control_plane_root(root.path().join("conf"));
    let original = config_ron(5)?;
    control_plane::sync("atlas", &original)?;
    let lock = DeploymentLock::acquire("atlas")?;
    let replacement = config_ron(9)?;

    assert!(control_plane::sync("atlas", &replacement).is_err());
    assert_eq!(control_plane::load("atlas")?.releases_keep, 5);
    drop(lock);
    control_plane::sync("atlas", &replacement)?;
    assert_eq!(control_plane::load("atlas")?.releases_keep, 9);
    Ok(())
}

// A site with an active deployment record in the `Activated` phase represents an interrupted activation whose snapshot must remain available for recovery. Calling `control_plane::sync` with a new retention setting must fail and leave the original value unchanged; the assertion on `load` proves the rejected write did not partially replace state. This guards against recovery and rollback being undermined by configuration synchronization after an interrupted release.
#[test]
fn sync_preserves_the_snapshot_of_an_interrupted_activation() -> Result<()> {
    let root = tempfile::tempdir()?;
    let _sites = state::override_sites_root(root.path().join("sites"));
    let _conf = control_plane::override_control_plane_root(root.path().join("conf"));
    control_plane::sync("atlas", &config_ron(5)?)?;
    let record = DeploymentRecord::new(
        "candidate".into(),
        "revision".into(),
        DeploymentPhase::Activated,
        ProcessIdentity::new(0, 0, "interrupted".into()),
    );
    state::write_active_deployment("atlas", &record)?;

    assert!(control_plane::sync("atlas", &config_ron(9)?).is_err());
    assert_eq!(control_plane::load("atlas")?.releases_keep, 5);
    Ok(())
}
