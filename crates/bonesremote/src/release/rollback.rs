use anyhow::{Result, bail};

/// Selects the release a rollback should restore.
///
/// Durable deployment history wins when it is available: it names the release
/// that was serving when the current release was deployed. If that target has
/// since been pruned, rollback refuses instead of silently falling back to
/// sorted-directory order, which can select a release that was deliberately
/// rolled back from. Sorted order remains the compatibility fallback only when
/// no durable origin exists (state written by older versions).
pub fn select_target(current: &str, releases: &[String], durable_previous: Option<&str>) -> Result<String> {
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
