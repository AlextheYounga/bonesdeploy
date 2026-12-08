use std::fs;
use std::path::Path;

use anyhow::{Context, Result};
use bonesdeploy_core::framework::{Framework, FrameworkValue};
use bonesdeploy_core::paths;

use super::FrameworkSelection;
use crate::assets::kit;
use crate::config;

pub(super) fn materialize_project(cfg: &mut config::Bones, framework: FrameworkSelection) -> Result<()> {
    let backend = cfg.runtime.backend;
    cfg.runtime = serde_json::from_value(serde_json::Value::Object(framework.config))?;
    cfg.runtime.backend = backend;
    let infra_dir = Path::new(paths::LOCAL_INFRA_DIR);
    fs::create_dir_all(infra_dir)?;

    if let Some(selected) = &framework.framework {
        selected.configure(cfg)?;
        let mut definition = selected.package().definition.clone();
        for (key, value) in &definition.build_env {
            cfg.build.env.entry(key.clone()).or_insert_with(|| value.clone());
        }
        definition.build_env.clear();
        definition.settings = cfg
            .runtime
            .extra
            .iter()
            .filter_map(|(key, value)| {
                let value = match value {
                    serde_json::Value::String(value) => FrameworkValue::String(value.clone()),
                    serde_json::Value::Bool(value) => FrameworkValue::Bool(*value),
                    serde_json::Value::Number(value) => FrameworkValue::Integer(value.as_i64()?),
                    _ => return None,
                };
                Some((key.clone(), value))
            })
            .collect();
        cfg.framework = Some(definition);
        selected.package().materialize(Path::new("."))?;
        println!("Framework template: {selected}");
    } else {
        cfg.framework = Some(Framework::custom());
        cfg.runtime.template = "custom".to_owned();
        cfg.runtime.web_root = "public".to_owned();
        kit::scaffold_deployment_functions(infra_dir)?;
        println!("Framework template: custom");
    }
    bonesinfra::materialize_project_artifacts(Path::new("."), &cfg.runtime)?;
    fs::create_dir_all(paths::LOCAL_INFRA_SECRETS_DIR)
        .with_context(|| format!("Failed to create {}", paths::LOCAL_INFRA_SECRETS_DIR))?;
    Ok(())
}

pub(super) fn update_gitignore() -> Result<()> {
    let gitignore = Path::new(paths::GITIGNORE_FILE);
    let entries = [paths::DOT_ENV, paths::LOCAL_INFRA_ENV_SECRET];

    if gitignore.exists() {
        let content = fs::read_to_string(gitignore)?;
        let missing = entries
            .iter()
            .filter(|entry| !content.lines().any(|line| line.trim() == **entry))
            .copied()
            .collect::<Vec<_>>();
        if missing.is_empty() {
            return Ok(());
        }
        let separator = if content.ends_with('\n') { "" } else { "\n" };
        fs::write(gitignore, format!("{content}{separator}{}\n", missing.join("\n")))?;
    } else {
        fs::write(gitignore, format!("{}\n", entries.join("\n")))?;
    }

    Ok(())
}
