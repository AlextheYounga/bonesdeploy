use anyhow::{Context, Result, anyhow};
use bonesdeploy_core::config::Runtime;
use bonesdeploy_core::{mise, names};
use serde_json::Value;
use std::process::Command;
use std::str;

use super::{Args, FrameworkSelection};
use crate::assets::frameworks::framework_names;
use crate::frameworks;
use crate::ui::prompts;

pub fn collect_framework_config(args: &Args) -> Result<FrameworkSelection> {
    let template = resolve_template(args)?;

    let Some(template_name) = template else {
        let vars = serde_json::to_value(Runtime::default())?
            .as_object()
            .cloned()
            .context("Failed to serialize base framework defaults")?;
        return Ok(FrameworkSelection { framework: None, config: vars });
    };

    let framework = frameworks::Framework::parse(&template_name)?;
    let defaults = framework
        .runtime_defaults()
        .with_context(|| format!("Failed to load defaults for template {template_name}"))?;
    let map = if args.non_interactive {
        collect_non_interactive_answers(&framework, args, &defaults)?
    } else {
        let mut defaults = defaults;
        let version = local_node_version();
        let chosen = match version {
            Some(version) => {
                println!("Using local Node.js version {version}.");
                version
            }
            None => prompts::prompt_node_version()?,
        };
        defaults.insert(names::NODE_VERSION.to_owned(), Value::String(chosen));
        collect_interactive_answers(&framework, &defaults)?
    };
    Ok(FrameworkSelection { framework: Some(framework), config: map })
}

fn resolve_template(args: &Args) -> Result<Option<String>> {
    let cli_template = args.template.as_ref().map(|s| s.trim()).filter(|s| !s.is_empty());
    if let Some(raw) = cli_template {
        return Ok(if raw.eq_ignore_ascii_case("none") { None } else { Some(raw.to_string()) });
    }
    if args.non_interactive {
        return Ok(None);
    }
    let available = framework_names();
    prompts::choose_template(&available)
}

fn collect_non_interactive_answers(
    framework: &frameworks::Framework,
    args: &Args,
    defaults: &serde_json::Map<String, Value>,
) -> Result<serde_json::Map<String, Value>> {
    let mut user_vars: serde_json::Map<String, Value> = serde_json::Map::new();
    for raw in &args.framework_vars {
        let parsed = parse_framework_var(raw)?;
        user_vars.insert(parsed.0, parsed.1);
    }
    if let Some(value) = user_vars.remove(names::NODE_VERSION) {
        let version = value.as_str().context("node_version must be a string")?;
        mise::validate_node_version(version)?;
        user_vars.insert(names::NODE_VERSION.to_owned(), value);
    }
    let node_version = user_vars.remove(names::NODE_VERSION);
    framework
        .validate_answers(&user_vars)
        .with_context(|| format!("Invalid --framework-var answers for {framework}"))?;
    if let Some(version) = node_version {
        user_vars.insert(names::NODE_VERSION.to_owned(), version);
    }
    let mut merged = defaults.clone();
    for (key, value) in user_vars {
        merged.insert(key, value);
    }
    Ok(merged)
}

fn local_node_version() -> Option<String> {
    let output = Command::new("node").arg("--version").output().ok()?;
    if !output.status.success() {
        return None;
    }
    let output = str::from_utf8(&output.stdout).ok()?.trim();
    let version = output.strip_prefix('v').unwrap_or(output);
    mise::validate_node_version(version).ok()?;
    Some(version.to_owned())
}

fn collect_interactive_answers(
    framework: &frameworks::Framework,
    defaults: &serde_json::Map<String, Value>,
) -> Result<serde_json::Map<String, Value>> {
    let answers = prompts::prompt_framework_questions(framework.questions(), defaults)?;
    let question_answers = framework
        .questions()
        .iter()
        .filter_map(|question| answers.get(&question.key).cloned().map(|value| (question.key.clone(), value)))
        .collect();
    framework.validate_answers(&question_answers)?;
    Ok(answers)
}

pub fn parse_framework_var(raw: &str) -> Result<(String, Value)> {
    let (key, value) = raw.split_once('=').ok_or_else(|| anyhow!("--framework-var must be KEY=VALUE, got: {raw}"))?;
    let key = key.trim();
    if key.is_empty() {
        return Err(anyhow!("--framework-var key is empty in: {raw}"));
    }
    let value = parse_framework_value(value.trim());
    Ok((key.to_string(), value))
}

fn parse_framework_value(raw: &str) -> Value {
    if raw.eq_ignore_ascii_case("true") {
        Value::Bool(true)
    } else if raw.eq_ignore_ascii_case("false") {
        Value::Bool(false)
    } else {
        Value::String(raw.to_string())
    }
}
