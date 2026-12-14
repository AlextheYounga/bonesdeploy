use std::fs;
use std::path::Path;

use anyhow::Result;
use bonesdeploy_core::config::apply_derived_defaults;
use console::style;

pub mod config;
pub mod framework;
mod scaffold;

pub struct Args {
    pub non_interactive: bool,
    pub project_name: Option<String>,
    pub branch: Option<String>,
    pub host: Option<String>,
    pub port: Option<String>,
    pub template: Option<String>,
    pub runtime_backend: Option<String>,
    pub framework_vars: Vec<String>,
}

use crate::commands::secrets;
use crate::config as bones_config;
use crate::frameworks::Framework;
use crate::infra::git;
use crate::ui::output;
use bonesdeploy_core::paths;

#[derive(Debug)]
pub struct FrameworkSelection {
    pub framework: Option<Framework>,
    pub config: serde_json::Map<String, serde_json::Value>,
}

pub fn run(args: &Args) -> Result<()> {
    run_with_prefetch(args, || Ok(()))
}

fn run_with_prefetch(args: &Args, prefetch_bonesinfra: impl FnOnce() -> Result<()>) -> Result<()> {
    git::ensure_git_repository()?;

    println!("{} {}", style("Initializing").cyan().bold(), style("bonesdeploy").bold());
    prefetch_bonesinfra()?;

    if fs::symlink_metadata(paths::OLD_BONES_DIR).is_ok() {
        anyhow::bail!(
            "Old .bones layout detected. Archive or remove .bones deliberately, then run `bonesdeploy init` again."
        );
    }

    if Path::new(paths::LEGACY_PROJECT_CONFIG_FILE).exists() {
        anyhow::bail!(
            "Repository-root config.ron is no longer supported. Keep project configuration in infra/config.ron and remove the root config.ron."
        );
    }

    let infra_dir = Path::new(paths::LOCAL_INFRA_DIR);
    let is_fresh = !infra_dir.exists();
    if !is_fresh {
        if !Path::new(paths::CONFIG_FILE).is_file() {
            anyhow::bail!("Existing infra/ has no infra/config.ron. Create it before initializing.");
        }
        println!("Using existing infra/ configuration.");
    }

    let mut cfg = config::collect_fresh_config(args)?;
    let framework_selection = if is_fresh { Some(framework::collect_framework_config(args)?) } else { None };
    let framework_environment = framework_selection
        .as_ref()
        .and_then(|selection| selection.framework.as_ref())
        .map(|framework| {
            framework.environment_example(&cfg.project_name, &bones_config::project_root(&cfg), &cfg.domain)
        })
        .transpose()?
        .flatten();
    if is_fresh {
        if let Some(framework) = framework_selection {
            scaffold::materialize_project(&mut cfg, framework)?;
        }
    }

    scaffold::update_gitignore()?;
    apply_derived_defaults(&mut cfg);
    ensure_backup_configuration(&mut cfg)?;
    if !Path::new(paths::DOT_ENV).exists() {
        if let Some(content) = framework_environment {
            fs::write(paths::DOT_ENV, content)?;
        }
    }
    bones_config::write_local_environment(&cfg, Path::new(paths::DOT_ENV))?;
    bones_config::write_project_config(&cfg, Path::new(paths::CONFIG_FILE))?;
    secrets::initialize_defaults(&cfg)?;

    if is_fresh {
        println!("{} bonesdeploy initialized.", output::success_marker());
    } else {
        println!("{} bonesdeploy config updated.", output::success_marker());
    }

    print_follow_up_hint();
    Ok(())
}

fn print_follow_up_hint() {
    println!();
    println!("{}", output::next_step_with_detail("bonesdeploy setup", "to set up a fresh host and this project"));
    println!("Prepared host: {} for this project instead.", output::run_command("bonesdeploy site setup"));
}

/// Preserves the entire managed backup configuration from existing project configuration
/// and generates the Borg passphrase when absent, so re-initializing a project
/// can neither orphan its provisioned Borg repository nor reset a customized
/// schedule or retention window.
fn ensure_backup_configuration(cfg: &mut bones_config::Bones) -> Result<()> {
    if !cfg.backup.is_configured() {
        cfg.backup.passphrase = generated_passphrase()?;
    }
    Ok(())
}

fn generated_passphrase() -> Result<String> {
    let mut bytes = [0_u8; 24];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("Failed to generate the Borg passphrase: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}
