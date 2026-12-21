use anyhow::Result;

use bonesdeploy_core::config::{self, Bones};
use bonesremote::control_plane;
use bonesremote::release::state::{
    self, DeploymentPhase, DeploymentRecord, ProcessIdentity, read_active_deployment, read_site_state,
    write_active_deployment, write_staged_release,
};

const SITE: &str = "atlas";
const CANDIDATE: &str = "candidate";

fn snapshot(releases_keep: usize) -> Result<String> {
    let mut bones = Bones::for_site(SITE);
    bones.releases_keep = releases_keep;
    config::to_ron(&bones)
}

fn record(phase: DeploymentPhase) -> DeploymentRecord {
    DeploymentRecord::new(CANDIDATE.into(), "revision".into(), phase, ProcessIdentity::new(0, 0, "interrupted".into()))
}

// Verifies that every uncommitted deployment phase, and a staged release without an active record, blocks control-plane
// synchronization. The error, unchanged configuration, and preserved deployment or staging assertions protect in-flight
// releases from configuration mutation and state loss.
#[test]
fn active_or_staged_deployment_blocks_site_mutation_without_changing_state() -> Result<()> {
    let uncommitted_phases = [
        DeploymentPhase::Created,
        DeploymentPhase::Received,
        DeploymentPhase::Materialized,
        DeploymentPhase::Promoted,
        DeploymentPhase::Prepared,
        DeploymentPhase::Sealed,
        DeploymentPhase::Activated,
        DeploymentPhase::Failed,
    ];

    for phase in uncommitted_phases {
        let root = tempfile::tempdir()?;
        let _sites = state::override_sites_root(root.path().join("sites"));
        let _conf = control_plane::override_control_plane_root(root.path().join("conf"));
        control_plane::sync(SITE, &snapshot(5)?)?;
        write_active_deployment(SITE, &record(phase.clone()))?;

        let Err(error) = control_plane::sync(SITE, &snapshot(9)?) else {
            anyhow::bail!("active phase {phase:?} must block site mutation");
        };
        assert!(error.to_string().contains("still active or interrupted"), "{phase:?}: {error:#}");
        assert_eq!(control_plane::load(SITE)?.releases_keep, 5, "blocked mutation must leave the snapshot unchanged");
        let active = read_active_deployment(SITE)?
            .ok_or_else(|| anyhow::anyhow!("blocked mutation must preserve the deployment record"))?;
        assert_eq!(active.release(), CANDIDATE);
        assert_eq!(active.phase(), &phase);
    }

    let root = tempfile::tempdir()?;
    let _sites = state::override_sites_root(root.path().join("sites"));
    let _conf = control_plane::override_control_plane_root(root.path().join("conf"));
    control_plane::sync(SITE, &snapshot(5)?)?;
    write_staged_release(SITE, CANDIDATE)?;

    let Err(error) = control_plane::sync(SITE, &snapshot(9)?) else {
        anyhow::bail!("a staged release without a committed deployment must block site mutation");
    };
    assert!(error.to_string().contains("staged without an active deployment"), "{error:#}");
    assert_eq!(control_plane::load(SITE)?.releases_keep, 5);
    let state = read_site_state(SITE)?;
    assert_eq!(state.staged_release(), Some(CANDIDATE));
    assert!(state.active().is_none());

    Ok(())
}

// Verifies that Verified, Completed, and CleanupPending residue does not block the next control-plane synchronization.
// The updated retention setting together with unchanged deployment records protects subsequent mutations without
// discarding recovery and cleanup state.
#[test]
fn committed_deployment_residue_does_not_block_the_next_site_mutation_and_preserves_state() -> Result<()> {
    for phase in [DeploymentPhase::Verified, DeploymentPhase::Completed, DeploymentPhase::CleanupPending] {
        let root = tempfile::tempdir()?;
        let _sites = state::override_sites_root(root.path().join("sites"));
        let _conf = control_plane::override_control_plane_root(root.path().join("conf"));
        control_plane::sync(SITE, &snapshot(5)?)?;
        write_active_deployment(SITE, &record(phase.clone()))?;

        control_plane::sync(SITE, &snapshot(9)?)?;

        assert_eq!(control_plane::load(SITE)?.releases_keep, 9, "{phase:?} must allow the next site mutation");
        let active = read_active_deployment(SITE)?
            .ok_or_else(|| anyhow::anyhow!("{phase:?} record must survive the next mutation"))?;
        assert_eq!(active.release(), CANDIDATE);
        assert_eq!(active.phase(), &phase);
    }
    Ok(())
}
