use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use bonesdeploy_core::config::{self, Bones};
use bonesdeploy_core::framework::{FrameworkValue, built_in};
use bonesdeploy_core::paths;
use e2e::{project::SampleProject, session::Session};

#[test]
fn session_commands_use_a_short_isolated_state_home() -> Result<()> {
    let session = Session::create()?;
    let command = session.command("true");
    let state_home = command
        .get_envs()
        .find_map(|(name, value)| (name == "XDG_STATE_HOME").then_some(value).flatten())
        .context("XDG_STATE_HOME was not set")?;
    let state_home = Path::new(state_home);

    assert_eq!(state_home.parent(), Some(Path::new("/tmp")));
    assert!(state_home.file_name().is_some_and(|name| name.to_string_lossy().starts_with("bones-e2e-state-")));
    assert!(state_home.as_os_str().len() < 64);
    Ok(())
}

fn project_with_build_env(content: &str) -> Result<SampleProject> {
    let session = Session::create()?;
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/laravel.md");
    let project = SampleProject::from_fixture(&session, &fixture)?;
    let mut config = Bones::for_site("laravel");
    config.runtime.template = "laravel".to_owned();
    let mut framework = built_in::definition("laravel")?;
    for line in content.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        if key == "NODE_VERSION" {
            framework.settings.insert(
                "node_version".to_owned(),
                FrameworkValue::String(if value.is_empty() { "24.19.0" } else { value }.to_owned()),
            );
        } else if !key.starts_with('#') {
            config.build.env.insert(key.to_owned(), value.to_owned());
        }
    }
    config.framework = Some(framework);
    fs::write(project.dir().join(paths::DOT_ENV), "")?;
    config::write_project_config(&config, &project.dir().join(paths::CONFIG_FILE))?;
    Ok(project)
}

#[test]
fn pinning_node_version_preserves_other_build_environment_content() -> Result<()> {
    let project = project_with_build_env("BUILD_FLAG=true\nNODE_VERSION=\nOTHER=value\n")?;

    project.pin_node_version("24.19.0")?;

    let config = config::load(&project.dir().join(paths::CONFIG_FILE))?;
    assert_eq!(config.build.env.get("BUILD_FLAG").map(String::as_str), Some("true"));
    assert_eq!(config.build.env.get("OTHER").map(String::as_str), Some("value"));
    assert_eq!(
        config.framework.as_ref().and_then(|framework| framework.settings.get("node_version")),
        Some(&FrameworkValue::String("24.19.0".to_owned()))
    );
    Ok(())
}

#[test]
fn pinning_node_version_replaces_an_existing_version() -> Result<()> {
    let project = project_with_build_env("# generated\nNODE_VERSION=25.9.0\n")?;

    project.pin_node_version("24.19.0")?;

    let config = config::load(&project.dir().join(paths::CONFIG_FILE))?;
    assert_eq!(
        config.framework.as_ref().and_then(|framework| framework.settings.get("node_version")),
        Some(&FrameworkValue::String("24.19.0".to_owned()))
    );
    Ok(())
}

#[test]
fn pinning_node_version_without_an_assignment_leaves_the_file_unchanged() -> Result<()> {
    let original = "# generated\nOTHER=value\n";
    let project = project_with_build_env(original)?;

    assert!(project.pin_node_version("24.19.0").is_err());
    let config = config::load(&project.dir().join(paths::CONFIG_FILE))?;
    assert!(config.framework.as_ref().is_some_and(|framework| !framework.settings.contains_key("node_version")));
    Ok(())
}
