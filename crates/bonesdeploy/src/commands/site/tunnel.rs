use std::path::Path;

use anyhow::Result;
use bonesdeploy_core::paths;
use bonesinfra::provisioning::{apply_tunnel_start, apply_tunnel_stop};

use crate::config;
use crate::ui::{output, prompts};

pub async fn start(yes: bool) -> Result<()> {
    super::readiness::ensure_project_ready()?;
    if !yes && !prompts::confirm_site_tunnel_start()? {
        println!("Skipped Quick Tunnel startup.");
        return Ok(());
    }

    println!("Starting Quick Tunnel...");
    let cfg = config::load(Path::new(paths::BONESDEPLOY_CONFIG_FILE))?;
    apply_tunnel_start(&cfg, Path::new(".")).await?;
    print_status(&cfg).await;
    Ok(())
}

pub async fn stop(yes: bool) -> Result<()> {
    super::readiness::ensure_project_ready()?;
    if !yes && !prompts::confirm_site_tunnel_stop()? {
        println!("Kept Quick Tunnel running.");
        return Ok(());
    }

    println!("Stopping Quick Tunnel...");
    let cfg = config::load(Path::new(paths::BONESDEPLOY_CONFIG_FILE))?;
    apply_tunnel_stop(&cfg, Path::new(".")).await?;
    println!("{} Quick Tunnel stopped and removed.", output::success_marker());
    Ok(())
}

pub async fn status() -> Result<()> {
    super::readiness::ensure_project_ready()?;
    let cfg = config::load(Path::new(paths::BONESDEPLOY_CONFIG_FILE))?;
    print_status(&cfg).await;
    Ok(())
}

async fn print_status(cfg: &config::Bones) {
    match super::status::remote_status(cfg).await {
        Ok(report) => match report.preview {
            Some(preview) if preview.active => match preview.url {
                Some(url) => println!("Quick Tunnel: {url}"),
                None => println!(
                    "{} Quick Tunnel is starting; run `bonesdeploy site tunnel status` again for its URL.",
                    output::pending_marker()
                ),
            },
            _ => println!("Quick Tunnel: stopped"),
        },
        Err(error) => println!("{} Quick Tunnel status unavailable: {error:#}", output::pending_marker()),
    }
}
