use std::path::Path;

use anyhow::{Result, bail};

use crate::release::SiteMutation;
use crate::release::lifecycle::activate::{ActivationFailure, ReleaseActivation};
use crate::release::state as release_state;

/// The releases involved in a completed rollback.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RollbackOutcome {
    pub current: String,
    pub previous: String,
}

/// Rolls a site back from its current release to the release it actually
/// replaced.
///
/// The caller must hold the site mutation guard so rollback is serialized with
/// deploy, cancellation, pruning, and configuration changes. Rollback refuses a
/// site with an in-flight or interrupted deployment, switches `current`, invokes
/// `restart` to verify the restored release, and compensates by restoring and
/// restarting the original release if verification fails.
pub fn run(mutation: &SiteMutation, restart: impl FnMut() -> Result<()>) -> Result<RollbackOutcome> {
    mutation.ensure_idle()?;

    let site = mutation.site();
    let project_root = &mutation.config().project_root;
    let releases = release_state::list_releases_sorted(project_root)?;
    if releases.len() < 2 {
        bail!("Need at least two releases to perform rollback");
    }

    let current = release_state::current_release_name(project_root)?;
    let durable_previous = release_state::durable_previous_release(site, &current)?;
    let previous = select_target(&current, &releases, durable_previous.as_deref())?;

    let previous_dir = release_state::release_dir(project_root, &previous);
    let current_dir = release_state::release_dir(project_root, &current);
    match ReleaseActivation::new(Path::new(project_root), &previous_dir, &current_dir).run(|_| Ok(()), restart) {
        Ok(()) => Ok(RollbackOutcome { current, previous }),
        Err(ActivationFailure::Aborted(error) | ActivationFailure::RecoveryRequired(error)) => {
            Err(error.context(format!("Rollback to '{previous}' failed")))
        }
    }
}

/// Selects the release a rollback should restore.
///
/// Durable deployment history wins when it is available: it names the release
/// that was serving when the current release was deployed. If that target has
/// since been pruned, rollback refuses instead of silently falling back to
/// sorted-directory order, which can select a release that was deliberately
/// rolled back from. Sorted order remains the compatibility fallback only when
/// no durable origin exists (state written by older versions).
fn select_target(current: &str, releases: &[String], durable_previous: Option<&str>) -> Result<String> {
    let current_idx = releases
        .iter()
        .position(|release| release == current)
        .ok_or_else(|| anyhow::anyhow!("Current release '{current}' was not found in releases/"))?;

    if let Some(previous) = durable_previous {
        if previous == current {
            bail!("Deployment history records {current} as its own previous release; refusing to roll back");
        }
        if !releases.iter().any(|release| release == previous) {
            bail!(
                "Release {current} replaced {previous}, but {previous} is no longer available. \
                 Refusing to fall back to sorted release order because it may select a release that was \
                 deliberately rolled back from. Run 'bonesdeploy site releases' to inspect retained releases."
            );
        }
        return Ok(previous.to_string());
    }

    if current_idx == 0 {
        bail!("No older release is available to roll back to");
    }
    Ok(releases[current_idx - 1].clone())
}
