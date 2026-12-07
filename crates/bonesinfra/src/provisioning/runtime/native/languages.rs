use std::path::Path;

use bonesdeploy_core::mise;
use rustinfra::operations::apt::{Packages, PackagesInput};
use rustinfra::operations::server::{Script, ScriptInput};
use rustinfra::operations::{DeployError, DeployHost, OperationId};

use crate::ProvisioningContext;
use crate::frameworks::RuntimeInstaller;
use crate::provisioning::operations::{escaped, named};

pub(super) fn add(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    installers: &[RuntimeInstaller],
    script: Option<&Path>,
) -> Result<(), DeployError> {
    if installers.iter().any(|installer| installer.managed_runtime().is_some()) {
        let mut packages = PackagesInput::new(["ca-certificates", "curl", "util-linux"]);
        packages.update = true;
        host.add_stateful(Packages, packages, named("Install managed runtime libraries"))?;
    }
    if installers.iter().any(|installer| match installer {
        RuntimeInstaller::Node { version } => {
            let major = version.split('.').next().unwrap_or_default().trim_start_matches('0');
            major.len() > 2 || major.parse::<u8>().is_ok_and(|major| major >= 25)
        }
        _ => false,
    }) {
        let mut packages = PackagesInput::new(["libatomic1"]);
        packages.update = true;
        host.add_stateful(Packages, packages, named("Install Node runtime library"))?;
    }
    for installer in installers {
        if let RuntimeInstaller::Apt { packages } = installer {
            let mut input = PackagesInput::new(packages.clone());
            input.update = true;
            host.add_stateful(Packages, input, named("Install framework apt packages"))?;
        }
    }
    for installer in installers {
        if let Some((tool, version)) = installer.managed_runtime() {
            let script = script
                .ok_or_else(|| DeployError::InconsistentOperation { id: OperationId::new("missing-mise-installer") })?;
            host.add_stateful(
                Script,
                ScriptInput {
                    source: script.to_path_buf(),
                    arguments: [
                        tool,
                        version,
                        &mise::site_runtime(&context.paths.project_root, tool),
                        mise::VERSION,
                        mise::BINARY_URL,
                        mise::BINARY_SHA256,
                        mise::ROOT,
                    ]
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                },
                named(&format!("Install managed {tool} {version}")),
            )?;
            super::run_as_runtime(
                host,
                context,
                &format!("Validate managed {tool} as runtime user"),
                &format!("{} --version", escaped(&mise::site_binary(&context.paths.project_root, tool))?),
            )?;
        }
    }
    Ok(())
}
