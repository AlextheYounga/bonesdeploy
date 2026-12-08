use std::path::Path;

use anyhow::{Context, Result, bail};
use bonesdeploy_core::paths;
use bonesinfra::provisioning::{apply_maintenance_disable, apply_maintenance_enable};

use crate::config;
use crate::infra;
use crate::ui::{output, prompts};

pub async fn on(yes: bool) -> Result<()> {
    super::readiness::ensure_project_ready()?;
    let cfg = config::load(Path::new(paths::CONFIG_FILE))?;
    let probe = infra::maintenance_probe(&cfg).await.context("Unable to read the site's maintenance state")?;
    if !probe.managed_ingress {
        bail!("Site maintenance mode requires Docker Compose managed nginx ingress (compose_port).");
    }
    if probe.enabled {
        println!("{} Maintenance mode is already on.", output::success_marker());
        return Ok(());
    }
    if !probe.supported {
        bail!(
            "This site's nginx configuration predates maintenance mode.\n\nNext: run `bonesdeploy update`, then `bonesdeploy site runtime`, then retry."
        );
    }
    if !yes && !prompts::confirm_site_maintenance_on(&cfg.project_name)? {
        println!("Skipped maintenance mode.");
        return Ok(());
    }

    println!("Enabling maintenance mode...");
    apply_maintenance_enable(&cfg, Path::new(".")).await?;
    let probe = infra::maintenance_probe(&cfg).await.context("Unable to confirm the site's maintenance state")?;
    if !probe.enabled {
        bail!("Maintenance mode did not take effect; retry `bonesdeploy site maintenance on`.");
    }

    println!();
    println!("{} Maintenance mode is on. Visitors now see the maintenance page.", output::success_marker());
    println!("{}", output::next_step("bonesdeploy site maintenance off"));
    Ok(())
}

pub async fn off() -> Result<()> {
    super::readiness::ensure_project_ready()?;
    let cfg = config::load(Path::new(paths::CONFIG_FILE))?;
    let probe = infra::maintenance_probe(&cfg).await.context("Unable to read the site's maintenance state")?;
    if !probe.enabled {
        println!("{} Maintenance mode is already off.", output::success_marker());
        return Ok(());
    }

    println!("Disabling maintenance mode...");
    apply_maintenance_disable(&cfg, Path::new(".")).await?;
    let probe = infra::maintenance_probe(&cfg).await.context("Unable to confirm the site's maintenance state")?;
    if probe.enabled {
        bail!("Maintenance mode did not clear; retry `bonesdeploy site maintenance off`.");
    }

    println!("{} Maintenance mode is off. Visitors are served by the site again.", output::success_marker());
    Ok(())
}

pub async fn status() -> Result<()> {
    super::readiness::ensure_project_ready()?;
    let cfg = config::load(Path::new(paths::CONFIG_FILE))?;
    let probe = infra::maintenance_probe(&cfg).await.context("Unable to read the site's maintenance state")?;
    if probe.enabled {
        println!("Maintenance mode: on");
    } else {
        println!("Maintenance mode: off");
    }
    if !probe.managed_ingress {
        println!(
            "{} This site's stack owns its ingress, so BonesDeploy cannot serve a maintenance page for it.",
            output::pending_marker()
        );
    } else if !probe.supported {
        println!(
            "{} This site's nginx configuration predates maintenance mode; run `bonesdeploy update` and `bonesdeploy site runtime` before enabling it.",
            output::pending_marker()
        );
    }
    Ok(())
}
