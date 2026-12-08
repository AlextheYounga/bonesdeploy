use std::process::Command;

use bonesdeploy_core::docker_env::{DOCKER_CERT_PATH, DOCKER_CONTEXT, DOCKER_HOST, DOCKER_TLS, DOCKER_TLS_VERIFY};
use bonesdeploy_core::paths;

mod archive;
mod artifact_images;
pub mod command;
pub mod service;

pub(crate) fn daemon_command() -> Command {
    let mut command = Command::new("docker");
    command.env(DOCKER_HOST, paths::DEFAULT_DOCKER_HOST);
    for variable in [DOCKER_CERT_PATH, DOCKER_CONTEXT, DOCKER_TLS, DOCKER_TLS_VERIFY] {
        command.env_remove(variable);
    }
    command
}
