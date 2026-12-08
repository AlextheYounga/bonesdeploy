use anyhow::{Result, anyhow};
use bonesdeploy_core::config::{RuntimeBackend, parse_port, validate_host, validate_project_name};
use bonesdeploy_core::paths;
use std::path::Path;

use crate::config;
use crate::infra::git;
use crate::ui::{output, prompts};

pub fn collect_fresh_config(args: &super::Args) -> Result<config::Bones> {
    let project_name = config::repo_directory_name()?;
    let existing = existing_config()?;

    if args.non_interactive {
        return collect_non_interactive(&project_name, existing.as_ref(), args);
    }

    collect_from_existing(&project_name, existing.as_ref(), args)
}

fn existing_config() -> Result<Option<config::Bones>> {
    let config_path = Path::new(paths::CONFIG_FILE);
    if config_path.is_file() {
        return config::load(config_path).map(Some);
    }
    if Path::new("bonesdeploy.json").is_file() {
        anyhow::bail!(
            "bonesdeploy.json is an old config format and is unsupported. Create a root config.ron with `bonesdeploy init`; automatic migration is not available."
        );
    }
    Ok(None)
}

fn collect_from_existing(
    project_name_hint: &str,
    existing_config: Option<&config::Bones>,
    args: &super::Args,
) -> Result<config::Bones> {
    let project_name = cli_or_prompt(
        args.project_name.as_ref(),
        existing_config.and_then(|cfg| non_empty(&cfg.project_name)),
        || prompts::prompt_project_name(project_name_hint, existing_config),
    )?;
    let branch = cli_or_prompt(args.branch.as_ref(), None, || prompts::prompt_branch(existing_config))?;
    let host = cli_or_prompt(args.host.as_ref(), None, || prompts::prompt_host(existing_config))?;
    let port = cli_or_prompt(args.port.as_ref(), None, || prompts::prompt_port(existing_config))?;
    let project_root = existing_path_override(
        existing_config,
        |cfg| &cfg.project_root,
        &project_name,
        config::default_project_root_for,
    );

    let mut cfg = config::Bones::default();
    cfg.project_name = project_name;
    cfg.host = host;
    cfg.port = port;
    cfg.branch = branch;
    cfg.project_root = project_root;
    cfg.runtime.backend = match (args.runtime_backend.as_deref(), existing_config) {
        (Some(value), _) => parse_runtime_backend(value)?,
        (None, Some(existing)) => existing.runtime.backend,
        (None, None) => parse_runtime_backend(&prompts::prompt_runtime_backend(None)?)?,
    };
    apply_existing_fields(&mut cfg, existing_config);
    validate_init_config(&cfg)?;
    Ok(cfg)
}

fn cli_or_prompt(
    cli_value: Option<&String>,
    existing_value: Option<String>,
    prompt: impl FnOnce() -> Result<String>,
) -> Result<String> {
    match cli_value.and_then(|value| non_empty(value)) {
        Some(value) => Ok(value),
        None => existing_value.map_or_else(prompt, Ok),
    }
}

pub fn collect_non_interactive(
    project_name_hint: &str,
    existing_config: Option<&config::Bones>,
    args: &super::Args,
) -> Result<config::Bones> {
    let project_name = resolve_project_name(args, existing_config, project_name_hint)?;
    let host = resolve_host(args, existing_config)?;
    let branch = resolve_branch(args, existing_config);
    let port = resolve_port(args, existing_config);
    let project_root = existing_path_override(
        existing_config,
        |cfg| &cfg.project_root,
        &project_name,
        config::default_project_root_for,
    );

    let mut cfg = config::Bones::default();
    cfg.project_name = project_name;
    cfg.host = host;
    cfg.port = port;
    cfg.branch = branch;
    cfg.project_root = project_root;
    cfg.runtime.backend = resolve_runtime_backend(args, existing_config)?;
    apply_existing_fields(&mut cfg, existing_config);
    validate_init_config(&cfg)?;
    Ok(cfg)
}

fn validate_init_config(cfg: &config::Bones) -> Result<()> {
    validate_project_name(&cfg.project_name)?;
    validate_host(&cfg.host)?;
    parse_port(&cfg.port)?;
    git::validate_branch(&cfg.branch)?;
    Ok(())
}

fn resolve_project_name(
    args: &super::Args,
    existing_config: Option<&config::Bones>,
    project_name_hint: &str,
) -> Result<String> {
    args.project_name
        .as_deref()
        .and_then(non_empty)
        .or_else(|| existing_config.and_then(|cfg| non_empty(&cfg.project_name)))
        .or_else(|| non_empty(project_name_hint))
        .ok_or_else(|| {
            anyhow!(
                "{} --project-name is required in non-interactive mode.\n\
                 Usage: {}",
                console::style("Error:").red().bold(),
                output::green_command("bonesdeploy init --non-interactive --project-name <name> --host <host>")
            )
        })
}

fn resolve_host(args: &super::Args, existing_config: Option<&config::Bones>) -> Result<String> {
    args.host
        .as_deref()
        .and_then(non_empty)
        .or_else(|| existing_config.and_then(|cfg| non_empty(&cfg.host)))
        .ok_or_else(|| {
            anyhow!(
                "{} --host is required in non-interactive mode.\n\
                 Usage: {}",
                console::style("Error:").red().bold(),
                output::green_command("bonesdeploy init --non-interactive --project-name <name> --host <host>")
            )
        })
}

fn resolve_branch(args: &super::Args, existing_config: Option<&config::Bones>) -> String {
    args.branch
        .as_deref()
        .and_then(non_empty)
        .or_else(|| existing_config.and_then(|cfg| non_empty(&cfg.branch)))
        .unwrap_or_else(|| String::from("main"))
}

fn resolve_port(args: &super::Args, existing_config: Option<&config::Bones>) -> String {
    args.port
        .as_deref()
        .and_then(non_empty)
        .or_else(|| existing_config.and_then(|cfg| non_empty(&cfg.port)))
        .unwrap_or_else(|| String::from("22"))
}

fn resolve_runtime_backend(args: &super::Args, existing_config: Option<&config::Bones>) -> Result<RuntimeBackend> {
    let value = args
        .runtime_backend
        .as_deref()
        .or_else(|| {
            existing_config.map(|cfg| match cfg.runtime.backend {
                RuntimeBackend::Native => "native",
                RuntimeBackend::Docker => "docker",
            })
        })
        .unwrap_or("native");

    parse_runtime_backend(value)
}

fn parse_runtime_backend(value: &str) -> Result<RuntimeBackend> {
    match value.trim().to_ascii_lowercase().as_str() {
        "native" => Ok(RuntimeBackend::Native),
        "docker" => Ok(RuntimeBackend::Docker),
        _ => anyhow::bail!("unsupported runtime backend: {value}"),
    }
}

pub fn non_empty(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_string())
}

pub fn existing_path_override(
    existing_config: Option<&config::Bones>,
    field: impl Fn(&config::Bones) -> &String,
    current_project_name: &str,
    default_for: fn(&str) -> String,
) -> String {
    let Some(cfg) = existing_config else { return String::new() };
    let value = field(cfg);
    if value.is_empty() {
        return String::new();
    }
    let resolved = value.replace("<project_name>", current_project_name);
    if resolved == default_for(current_project_name) { String::new() } else { resolved }
}

fn apply_existing_fields(config: &mut config::Bones, existing_config: Option<&config::Bones>) {
    let Some(existing) = existing_config else {
        return;
    };
    let backend = config.runtime.backend;
    config.ssh_user.clone_from(&existing.ssh_user);
    config.releases_keep = existing.releases_keep.max(1);
    config.domain.clone_from(&existing.domain);
    config.email.clone_from(&existing.email);
    config.runtime.clone_from(&existing.runtime);
    config.runtime.backend = backend;
    config.build.clone_from(&existing.build);
    config.backup.clone_from(&existing.backup);
}
