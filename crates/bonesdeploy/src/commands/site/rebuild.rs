use std::path::Path;

use anyhow::{Context, Result};
use bonesdeploy_core::paths;
use bonesinfra::manifest::{ManifestReport, inspect, inspect_obsolete};
use bonesinfra::provisioning::{apply_obsolete_cleanup, apply_runtime, apply_site_setup};

use crate::commands::server;
use crate::config;
use crate::ui::output;
use crate::ui::prompts;

mod lock;
mod preflight;

/// Rebuilds the site runtime in place from the current project configuration.
///
/// The order is deliberate: everything that can fail without downtime runs
/// first, the deployment lock is held only across the switch and its
/// verification, and obsolete artifacts are removed after the new runtime is
/// proven healthy. Rerunning the command converges forward from any phase.
pub async fn run(yes: bool) -> Result<()> {
    preflight::check_local_project()?;
    server::doctor(false).await.context("Server baseline is not ready.\n\nNext: bonesdeploy server setup --yes")?;
    let config = config::load(Path::new(paths::CONFIG_FILE))?;
    preflight::warn_about_uncommitted_changes();
    preflight::warn_about_remote_version(&config).await;
    let before = inspect(&config, Path::new(".")).await.context("Unable to inspect the site before rebuilding")?;

    if !yes && !prompts::confirm_site_rebuild(&config.project_name)? {
        println!("Skipped.");
        println!();
        println!("{}", output::next_step("bonesdeploy site rebuild"));
        return Ok(());
    }

    println!("Provisioning site base...");
    apply_site_setup(&config, Path::new(".")).await.context(
        "Site rebuild failed before the maintenance window; the site keeps serving the current release. Rerun `bonesdeploy site rebuild` after fixing the cause.",
    )?;

    let lock = lock::SiteDeploymentLock::acquire(&config).await?;

    println!("Applying runtime...");
    if let Err(error) = apply_runtime(&config, Path::new(".")).await {
        drop(lock);
        return Err(error).context(
            "Site rebuild stopped during the runtime switch. The previous generation is not restored automatically; rerun `bonesdeploy site rebuild` to converge.",
        );
    }

    println!("Verifying site...");
    if let Err(error) = verify(&config, &before).await {
        drop(lock);
        return Err(error);
    }

    if let Err(error) = remove_obsolete(&config).await {
        drop(lock);
        return Err(error).context(
            "The runtime switch succeeded, but obsolete artifact cleanup failed. The site is serving the new runtime; rerun `bonesdeploy site rebuild` to finish cleanup.",
        );
    }

    lock.release().await?;

    println!();
    println!("{} Site rebuild complete.", output::success_marker());
    println!("{}", output::next_step("bonesdeploy deploy"));
    Ok(())
}

async fn verify(config: &config::Bones, before: &ManifestReport) -> Result<()> {
    super::doctor::run_after_setup(false).await.context(
        "Site rebuild failed while checking the site after the switch. The previous generation is not restored automatically; rerun `bonesdeploy site rebuild` to converge.",
    )?;
    let after = inspect(config, Path::new(".")).await.context(
        "Site rebuild could not re-inspect the site after the switch; rerun `bonesdeploy site rebuild` to converge.",
    )?;
    preflight::verify_manifest_not_regressed(before, &after)
}

async fn remove_obsolete(config: &config::Bones) -> Result<()> {
    let plan = inspect_obsolete(config, Path::new(".")).await.context("Unable to inspect obsolete site artifacts")?;
    if plan.artifacts.is_empty() && plan.services.is_empty() {
        println!("No obsolete site artifacts found.");
        return Ok(());
    }
    println!();
    println!("Obsolete site artifacts:");
    for artifact in &plan.artifacts {
        println!("  {}", artifact.path);
    }
    println!("Removing obsolete site artifacts...");
    apply_obsolete_cleanup(config, Path::new("."), &plan.to_json()?).await?;
    Ok(())
}
