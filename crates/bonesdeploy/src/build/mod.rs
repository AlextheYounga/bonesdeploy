use std::path::{Path, PathBuf};

use anyhow::{Result, bail};
use bonesdeploy_core::config::{Bones, RuntimeBackend};

pub mod artifact;
pub(crate) mod command;
pub mod compose;
pub mod docker;
mod local_lock;
pub mod native;
pub mod source;

pub use artifact::PackagedArtifact;
pub use local_lock::LocalBuildLock;

/// Names a temporary build environment file with the project and source
/// revision, keeping the random suffix that distinguishes concurrent builds.
pub(crate) fn environment_file_prefix(backend: &str, config: &Bones, revision: &str) -> String {
    format!("bonesdeploy-{backend}-env-{}-{revision}-", config.project_name)
}

/// Produces the configured committed revision's uploadable build artifact.
pub fn package(config: &Bones) -> Result<PackagedArtifact> {
    let _lock = LocalBuildLock::acquire(&config.project_name)?;
    let context = source::export(config)?;
    match config.runtime.backend {
        RuntimeBackend::Native => {
            if native_build_scripts(config, context.path())?.is_none() {
                return artifact::package(&config.project_name, &context);
            }
            let docker = docker::DockerClient::new()?;
            native::build(config, &context, &docker)?;
            artifact::package(&config.project_name, &context)
        }
        RuntimeBackend::Docker => {
            let docker = docker::DockerClient::new()?;
            let images = compose::build(config, &context, &docker)?;
            artifact::package_compose(&config.project_name, &context, images)
        }
    }
}

fn native_build_scripts(config: &Bones, source: &Path) -> Result<Option<(PathBuf, Vec<PathBuf>)>> {
    let scripts = native::build_scripts(source)?;
    if scripts.is_none() && !config.runtime.template.is_empty() && config.runtime.template != "custom" {
        bail!(
            "Committed deploy branch '{}' has no native build scripts for the '{}' framework. Run `bonesdeploy update`, commit infra/deployment, and merge it into the deploy branch.",
            config.branch,
            config.runtime.template
        );
    }
    Ok(scripts)
}

#[cfg(test)]
mod tests {
    use bonesdeploy_core::config::Bones;

    use super::environment_file_prefix;

    #[test]
    fn environment_file_prefix_identifies_project_and_source_revision() {
        let config = Bones::for_site("atlas");

        assert_eq!(
            environment_file_prefix("build", &config, "0123456789abcdef"),
            "bonesdeploy-build-env-atlas-0123456789abcdef-"
        );
    }
}
