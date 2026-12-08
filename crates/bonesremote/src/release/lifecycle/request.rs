use std::io::Read;

use anyhow::{Result, bail};
use bonesdeploy_core::artifact::{ArtifactManifest, read_manifest};

use crate::release::SiteMutation;

/// Locks the site and validates the incoming artifact's identity and runtime.
/// The returned guard must be retained for the deployment. Callers must
/// authorize the deployment before receiving the request.
pub fn receive<R: Read>(site: &str, input: &mut R) -> Result<(SiteMutation, ArtifactManifest)> {
    let mutation = SiteMutation::acquire_for_deploy(site)?;
    mutation.ensure_idle()?;
    let manifest = read_manifest(input)?;
    if manifest.site != site {
        bail!("artifact site does not match deploy site");
    }
    if !manifest.kind.matches_backend(mutation.config().runtime.backend) {
        bail!("artifact kind does not match the configured runtime backend");
    }
    Ok((mutation, manifest))
}
