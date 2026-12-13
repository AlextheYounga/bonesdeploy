use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use anyhow::Result;
use bonesdeploy_core::config;

const DATABASE_CONNECTION: &str = "DB_CONNECTION";
const DATABASE_PATH: &str = "DB_DATABASE";
const SQLITE_CONNECTION: &str = "sqlite";

pub(super) fn prepare(
    local_env_path: Option<&Path>,
    framework_content: &str,
    local: &config::LoadedLocal,
    shared_root: &str,
) -> Result<String> {
    let framework = config::parse_dotenv(framework_content)?;
    if let Some(path) = local_env_path {
        merge_application_keys(path, &framework.applications)?;
    }
    let database_path_is_shared = database_path_is_shared(&framework.applications, &local.applications);

    let mut production = framework_content.to_string();
    if !database_path_is_shared {
        remove_env_value(&mut production, DATABASE_PATH);
    }

    for (key, value) in &local.applications {
        let framework_owns_shared_path = framework.applications.get(key).is_some_and(|default| {
            is_under_shared(default, shared_root) && (key != DATABASE_PATH || database_path_is_shared)
        });
        if framework_owns_shared_path {
            continue;
        }
        set_env_value(&mut production, key, value);
    }
    set_env_value(&mut production, "APP_KEY", "");
    config::validate_dotenv(&production)?;
    Ok(production)
}

fn merge_application_keys(path: &Path, keys: &BTreeMap<String, String>) -> Result<()> {
    let content = fs::read_to_string(path)?;
    let parsed = config::parse_dotenv(&content)?;
    let missing = keys.iter().filter(|(key, _)| !parsed.applications.contains_key(*key)).collect::<Vec<_>>();
    if missing.is_empty() {
        return Ok(());
    }
    let marker = "# >>> BonesDeploy managed configuration >>>";
    let insertion = content.find(marker).unwrap_or(content.len());
    let mut output = content[..insertion].to_string();
    if !output.ends_with('\n') {
        output.push('\n');
    }
    for (key, value) in missing {
        output.push_str(&format!("{key}={value}\n"));
    }
    output.push_str(&content[insertion..]);
    fs::write(path, output)?;
    Ok(())
}

fn database_path_is_shared(framework: &BTreeMap<String, String>, local: &BTreeMap<String, String>) -> bool {
    local
        .get(DATABASE_CONNECTION)
        .filter(|connection| !connection.trim().is_empty())
        .or_else(|| framework.get(DATABASE_CONNECTION))
        .is_none_or(|connection| connection.eq_ignore_ascii_case(SQLITE_CONNECTION))
}

fn is_under_shared(value: &str, shared_root: &str) -> bool {
    let value = Path::new(value.trim());
    value.is_absolute() && value.starts_with(Path::new(shared_root))
}

fn set_env_value(content: &mut String, key: &str, value: &str) {
    let replacement = format!("{key}={value}");
    let mut found = false;
    let mut output = String::new();
    for line in content.lines() {
        if line.split_once('=').is_some_and(|(name, _)| name.trim() == key) {
            output.push_str(&replacement);
            found = true;
        } else {
            output.push_str(line);
        }
        output.push('\n');
    }
    if !found {
        output.push_str(&replacement);
        output.push('\n');
    }
    *content = output;
}

fn remove_env_value(content: &mut String, key: &str) {
    let mut output = String::new();
    for line in content.lines() {
        if line.split_once('=').is_some_and(|(name, _)| name.trim() == key) {
            continue;
        }
        output.push_str(line);
        output.push('\n');
    }
    *content = output;
}
