use std::path::Path;

use anyhow::{Context, Result};
use bonesdeploy_core::paths;
use bonesinfra::ProvisioningContext;
use bonesinfra::frameworks::serves_application;
use bonesinfra::manifest::{ManifestReport, inspect, inspect_obsolete, verify_not_regressed};
use bonesinfra::provisioning::{
    apply_maintenance_disable, apply_maintenance_enable, apply_maintenance_ingress_upgrade, apply_obsolete_cleanup,
    apply_runtime, apply_site_setup,
};

use crate::config;
use crate::infra;
use crate::infra::site_lock::SiteDeploymentLock;
use crate::ui::output;
use crate::ui::prompts;

mod preflight;

/// Rebuilds the site runtime in place from the current project configuration.
///
/// The order is deliberate: everything that can fail without downtime runs
/// first, the deployment lock is held only across the switch and its
/// verification, and obsolete artifacts are removed after the new runtime is
/// proven healthy. Rerunning the command converges forward from any phase.
pub async fn run(yes: bool) -> Result<()> {
    preflight::check_local_project()?;
    // Site-scoped gate: this rebuild concerns only this site, so the check
    // synchronizes this project's snapshot and runs the site-scoped remote
    // doctor (which includes the host baseline) instead of auditing other
    // sites on the server.
    super::doctor::run_after_setup(false).await.context(
        "This site's remote baseline is not ready. Resolve the reported doctor findings, then rerun `bonesdeploy site rebuild`.",
    )?;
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

    let lock = SiteDeploymentLock::acquire(&config).await?;

    let maintenance =
        MaintenanceWindow::open(&config).await.context("Unable to start maintenance mode before the switch")?;

    println!("Applying runtime...");
    if let Err(error) = apply_runtime(&config, Path::new(".")).await {
        drop(lock);
        return Err(error).context(if maintenance.active {
            "Site rebuild stopped during the runtime switch. The previous generation is not restored automatically and the site stays in maintenance mode; fix the cause, rerun `bonesdeploy site rebuild`, then run `bonesdeploy site maintenance off` if it remains on."
        } else {
            "Site rebuild stopped during the runtime switch. The previous generation is not restored automatically; rerun `bonesdeploy site rebuild` to converge."
        });
    }

    if let Err(error) = maintenance.close(&config).await {
        drop(lock);
        return Err(error);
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
    // No snapshot sync here: the rebuild holds the site deployment lock that
    // `config sync` requires, and preflight already published the snapshot this
    // rebuild applies.
    super::doctor::run_after_switch(false).await.context(
        "Site rebuild failed while checking the site after the switch. The previous generation is not restored automatically; rerun `bonesdeploy site rebuild` to converge.",
    )?;
    let after = inspect(config, Path::new(".")).await.context(
        "Site rebuild could not re-inspect the site after the switch; rerun `bonesdeploy site rebuild` to converge.",
    )?;
    verify_not_regressed(before, &after)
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

/// Maintenance mode held across the runtime switch.
///
/// A static site has no application to hide behind a maintenance page, and a
/// site whose stack owns its ingress cannot serve one; both run the switch
/// unguarded. A site whose nginx configuration predates maintenance mode has
/// its ingress upgraded and the page armed before the switch, so the upgrade
/// itself is guarded. A site that is already in maintenance is left in the
/// operator's hands. A failure while applying the runtime intentionally leaves
/// maintenance on, so visitors see the page instead of a gateway error until
/// the rebuild is rerun.
struct MaintenanceWindow {
    active: bool,
}

impl MaintenanceWindow {
    async fn open(config: &config::Bones) -> Result<Self> {
        let context = ProvisioningContext::from_bones(config)?;
        if !serves_application(&context)? {
            return Ok(Self { active: false });
        }
        let probe = infra::maintenance_probe(config).await?;
        if !probe.managed_ingress {
            println!(
                "{} This site's stack owns its ingress; the switch runs without a maintenance page.",
                output::pending_marker()
            );
            return Ok(Self { active: false });
        }
        if !probe.supported {
            println!("Installing the maintenance-capable ingress configuration...");
            if apply_maintenance_ingress_upgrade(config, Path::new(".")).await?.is_none() {
                println!(
                    "{} This site's custom runtime has no managed nginx ingress to upgrade; the switch runs without a maintenance page.",
                    output::pending_marker()
                );
                return Ok(Self { active: false });
            }
            if probe.enabled {
                println!("Maintenance mode is already on; the switch runs inside it.");
                return Ok(Self { active: false });
            }
            return Ok(Self { active: true });
        }
        if probe.enabled {
            println!("Maintenance mode is already on; the switch runs inside it.");
            return Ok(Self { active: false });
        }

        println!("Serving the maintenance page during the switch...");
        apply_maintenance_enable(config, Path::new(".")).await?;
        Ok(Self { active: true })
    }

    async fn close(&self, config: &config::Bones) -> Result<()> {
        if !self.active {
            return Ok(());
        }
        apply_maintenance_disable(config, Path::new("."))
            .await
            .context(
                "The runtime switch succeeded, but maintenance mode is still on. Run `bonesdeploy site maintenance off` to serve the site again.",
            )?;
        Ok(())
    }
}
