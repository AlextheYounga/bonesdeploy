use crate::release::state::{DeploymentPhase, DeploymentRecord};

/// Public release status projected from release directories and the persisted
/// deployment record. This is the small, server-side vocabulary documented for
/// operators; the deployment phase remains available as detail.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReleaseStatus {
    Active,
    Building,
    Preparing,
    Interrupted,
    Previous,
}

impl ReleaseStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Building => "building",
            Self::Preparing => "preparing",
            Self::Interrupted => "interrupted",
            Self::Previous => "previous",
        }
    }
}

/// A switched-but-uncommitted record must not be reported as active even when
/// `current` already points at it: the cutover is incomplete and every mutation
/// still refuses. The phase detail tells the operator which step was reached.
#[expect(
    clippy::too_many_arguments,
    reason = "release directory, current link, active record, staged pointer, and liveness meet at the projection boundary"
)]
pub fn status_for(
    name: &str,
    current: Option<&str>,
    active: Option<&DeploymentRecord>,
    staged: Option<&str>,
    running: bool,
) -> ReleaseStatus {
    let is_current = current == Some(name);
    if let Some(active) = active.filter(|active| active.release() == name) {
        if active.phase().is_committed() {
            return if is_current { ReleaseStatus::Active } else { ReleaseStatus::Previous };
        }
        if !running {
            return ReleaseStatus::Interrupted;
        }
        return in_flight_status(active.phase());
    }

    if is_current {
        return ReleaseStatus::Active;
    }
    if staged == Some(name) {
        return ReleaseStatus::Interrupted;
    }
    ReleaseStatus::Previous
}

fn in_flight_status(phase: &DeploymentPhase) -> ReleaseStatus {
    match phase {
        DeploymentPhase::Created | DeploymentPhase::Received | DeploymentPhase::Materialized => ReleaseStatus::Building,
        DeploymentPhase::Failed => ReleaseStatus::Interrupted,
        DeploymentPhase::Promoted
        | DeploymentPhase::Prepared
        | DeploymentPhase::Sealed
        | DeploymentPhase::Activated => ReleaseStatus::Preparing,
        DeploymentPhase::Verified | DeploymentPhase::Completed | DeploymentPhase::CleanupPending => {
            ReleaseStatus::Active
        }
    }
}
