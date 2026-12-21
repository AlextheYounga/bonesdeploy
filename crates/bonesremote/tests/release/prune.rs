use std::env;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Result, bail, ensure};
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::paths;

use bonesremote::release::SiteMutation;
use bonesremote::release::prune::{self, prune_old_releases};
use bonesremote::release::state::{self as release_state, DeploymentLock};

use super::{create_releases, deploy_release, rollback_to_previous, set_current, temp_root, verify_current};

const A: &str = "20260101_000000";
const B: &str = "20260102_000000";
const C: &str = "20260103_000000";
const D: &str = "20260104_000000";

fn temp_dir(prefix: &str) -> Result<PathBuf> {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0_u128, |duration| duration.as_nanos());
    let path = env::temp_dir().join(format!("{prefix}_{}_{}", process::id(), nanos));
    fs::create_dir_all(&path)?;
    Ok(path)
}

fn project_root_for(temp_root: &Path) -> String {
    temp_root.join("project_root").to_string_lossy().to_string()
}

fn make_release(root: &Path, name: &str) -> Result<()> {
    fs::create_dir_all(root.join("project_root").join(paths::RELEASES_DIR).join(name))?;
    Ok(())
}

fn set_current_release(root: &Path, name: &str) -> Result<()> {
    let project_root = root.join("project_root");
    let releases = project_root.join(paths::RELEASES_DIR);
    fs::create_dir_all(&releases)?;
    let target = releases.join(name);
    symlink(&target, project_root.join(paths::CURRENT_LINK))?;
    Ok(())
}

// Verifies that pruning three releases with a keep limit of two removes only the oldest inactive release and reports
// it. The returned lineage and filesystem assertions protect recent rollback targets and the active release from
// over-aggressive cleanup.
#[test]
fn prune_old_releases_removes_oldest_inactive_releases_up_to_keep_limit() -> Result<()> {
    let root = temp_dir("bonesremote_post_deploy_prune")?;
    let project_root = project_root_for(&root);

    make_release(&root, A)?;
    make_release(&root, B)?;
    make_release(&root, C)?;
    set_current_release(&root, C)?;

    let pruned = prune_old_releases(&project_root, 2)?;

    assert_eq!(pruned, vec![A]);
    assert!(!root.join("project_root").join(paths::RELEASES_DIR).join(A).exists());
    assert!(root.join("project_root").join(paths::RELEASES_DIR).join(B).exists());
    assert!(root.join("project_root").join(paths::RELEASES_DIR).join(C).exists());

    fs::remove_dir_all(root).ok();
    Ok(())
}

// Verifies that pruning is a no-op when the release count already satisfies the keep limit, including when the active
// release is oldest. The empty result and surviving directories protect valid rollback history from unnecessary
// deletion.
#[test]
fn prune_old_releases_keeps_active_release_when_within_keep_limit() -> Result<()> {
    let root = temp_dir("bonesremote_post_deploy_prune_active")?;
    let project_root = project_root_for(&root);

    make_release(&root, A)?;
    make_release(&root, B)?;
    set_current_release(&root, A)?;

    let pruned = prune_old_releases(&project_root, 2)?;

    assert!(pruned.is_empty());
    assert!(root.join("project_root").join(paths::RELEASES_DIR).join(A).exists());
    assert!(root.join("project_root").join(paths::RELEASES_DIR).join(B).exists());

    fs::remove_dir_all(root).ok();
    Ok(())
}

// Verifies that pruning continues past an active oldest release to remove the oldest inactive release instead of
// stopping or deleting the active target. The exact pruned list and remaining directories protect both termination
// and active-site availability at the keep limit.
#[test]
fn prune_old_releases_terminates_when_active_is_the_oldest_release() -> Result<()> {
    let root = temp_dir("bonesremote_post_deploy_prune_active_oldest")?;
    let project_root = project_root_for(&root);

    make_release(&root, A)?;
    make_release(&root, B)?;
    make_release(&root, C)?;
    set_current_release(&root, A)?;

    let pruned = prune_old_releases(&project_root, 2)?;
    let releases = root.join("project_root").join(paths::RELEASES_DIR);

    assert_eq!(pruned, vec![B]);
    assert!(releases.join(A).exists());
    assert!(!releases.join(B).exists());
    assert!(releases.join(C).exists());

    fs::remove_dir_all(root).ok();
    Ok(())
}

// Builds a rollback lineage whose durable origin differs from the sorted predecessor, then prunes that origin through
// the locked production mutation path. The retained origin metadata, refusal naming the missing release, absence of
// fallback or restart, and unchanged current symlink establish that rollback cannot silently switch releases after
// cleanup.
#[test]
fn pruning_retains_a_releases_origin_so_rollback_refuses_the_pruned_target() -> Result<()> {
    let (_guard, root) = temp_root("prune_origin")?;
    let project_root = root.join("project").to_string_lossy().into_owned();
    create_releases(&project_root, &[A, B, C, D])?;
    set_current(&project_root, A)?;

    // Establish D's durable origin as B while leaving C as the newer sorted
    // predecessor: A -> B -> C -> rollback B -> deploy D.
    deploy_release("unitapp", &project_root, B, A)?;
    deploy_release("unitapp", &project_root, C, B)?;
    let target = rollback_to_previous("unitapp", &project_root, || verify_current(&project_root, B))?;
    assert_eq!(target, B);
    deploy_release("unitapp", &project_root, D, B)?;

    let mut config = Bones::for_site("unitapp");
    config.project_root = project_root.clone();
    {
        let lock = DeploymentLock::acquire("unitapp")?;
        let mutation = SiteMutation::adopt("unitapp", config, lock)?;
        prune::run_locked(&mutation, 2)?;
    }

    assert!(!release_state::release_dir(&project_root, A).exists());
    assert!(!release_state::release_dir(&project_root, B).exists(), "D's origin B was pruned");
    assert!(release_state::release_dir(&project_root, C).exists(), "C remains as the sorted predecessor");
    assert!(release_state::release_dir(&project_root, D).exists());

    let state = release_state::read_site_state("unitapp")?;
    assert!(state.previous_release(B).is_none(), "pruned release lineage is dropped");
    assert_eq!(state.previous_release(D), Some(B), "retained release keeps its durable origin");

    let mut restarted = false;
    let Err(error) = rollback_to_previous("unitapp", &project_root, || {
        restarted = true;
        verify_current(&project_root, C)
    }) else {
        bail!("rollback must refuse when its recorded origin has been pruned");
    };

    let message = format!("{error:#}");
    ensure!(message.contains("no longer available"), "{message}");
    ensure!(message.contains(B), "refusal names the pruned target {B}: {message}");
    ensure!(!message.contains(C), "refusal must not fall back to sorted predecessor {C}: {message}");
    assert!(!restarted, "rollback must not switch current after refusing the pruned origin");
    verify_current(&project_root, D)?;

    fs::remove_dir_all(root).ok();
    Ok(())
}
