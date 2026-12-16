//! `bonesdeploy init` contract: scaffolding, framework packages, and local
//! environment preservation.

mod common;

#[path = "init/environment.rs"]
mod environment;
#[path = "init/framework.rs"]
mod framework;
#[path = "init/node_version.rs"]
mod node_version;
#[path = "init/project.rs"]
mod project;
#[path = "init/support.rs"]
mod support;
