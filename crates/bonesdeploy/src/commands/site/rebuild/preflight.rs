use std::process::Command;

use anyhow::Result;
use bonesdeploy_core::config::Bones;

use crate::commands::site::readiness;
use crate::infra;
use crate::ui::output;

pub(super) fn check_local_project() -> Result<()> {
    readiness::ensure_project_ready()
}

/// Warns when the working tree has uncommitted changes.
///
/// The rebuild renders `infra/` templates from the working tree rather than
/// from a committed release, so uncommitted edits change what is applied. This
/// is a warning only; rebuild must stay usable while iterating on templates.
pub(super) fn warn_about_uncommitted_changes() {
    let Ok(result) = Command::new("git").args(["status", "--porcelain"]).output() else {
        return;
    };
    if result.status.success() && !result.stdout.is_empty() {
        println!(
            "{} Site rebuild renders `infra/` from this working tree; uncommitted changes are included.",
            output::pending_marker()
        );
    }
}

/// Warns when the installed remote BonesRemote looks older than this CLI.
///
/// The probe is best-effort: an unreachable or older host never blocks the
/// rebuild because server readiness is checked separately.
pub(super) async fn warn_about_remote_version(config: &Bones) {
    let Some(remote) = infra::remote_version(config).await else {
        return;
    };
    let local = env!("CARGO_PKG_VERSION");
    if infra::version_is_older(&remote, local) {
        println!(
            "{} Remote bonesremote {remote} looks older than bonesdeploy {local}; run `bonesdeploy update` before rebuilding.",
            output::pending_marker()
        );
    }
}
