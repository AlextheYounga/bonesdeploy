use anyhow::{Context, Result, anyhow};
use bonesdeploy_core::config::Runtime;
use serde_json::Value;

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
    framework
        .validate_answers(&user_vars)
        .with_context(|| format!("Invalid --framework-var answers for {framework}"))?;
    let mut merged = defaults.clone();
    for (key, value) in user_vars {
        merged.insert(key, value);
    }
    Ok(merged)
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
