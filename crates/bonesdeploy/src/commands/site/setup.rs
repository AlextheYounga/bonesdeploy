use std::path::Path;

use anyhow::{Context, Result};
use bonesdeploy_core::paths;
use bonesinfra::provisioning::apply_site_setup;

use crate::config;
use crate::ui::output;
use crate::ui::prompts;

pub async fn run(yes: bool) -> Result<()> {
    if !yes && !prompts::confirm_site_setup()? {
        println!("Skipped.");
        return Ok(());
    }

    // Site-scoped gate: this command concerns only this site, so it checks the
    // site-scoped remote doctor (which includes the host baseline) instead of
    // auditing other sites on the server.
    super::doctor::run_after_setup(false).await.context(
        "This site's remote baseline is not ready. Resolve the reported doctor findings, then rerun `bonesdeploy site setup --yes`.",
    )?;
    println!("Provisioning site base...");
    let cfg = config::load(Path::new(paths::CONFIG_FILE))?;
    apply_site_setup(&cfg, Path::new(".")).await?;
    super::runtime::apply().await?;

    super::doctor::run_after_setup(false).await.context("Site setup failed while checking site")?;
    println!();
    println!("{} Site setup complete.", output::success_marker());
    let cfg = config::load(Path::new(paths::CONFIG_FILE))?;
    print_next_step(&cfg).await;
    Ok(())
}

async fn print_next_step(cfg: &config::Bones) {
    if cfg.domain.is_empty() {
        println!("{}", output::next_step("bonesdeploy deploy"));
        println!("Optional public preview: run `bonesdeploy site tunnel start` to create an ephemeral Cloudflare URL.");
    } else {
        println!("{}", output::next_step_with_detail("bonesdeploy site ssl", "to configure HTTPS"));
    }
}
