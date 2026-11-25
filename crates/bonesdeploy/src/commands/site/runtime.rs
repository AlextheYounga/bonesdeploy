use anyhow::Result;
use bonesdeploy_core::paths;
use bonesinfra::provisioning::apply_runtime;
use std::path::Path;

use crate::config;
use crate::ui::output;
use crate::ui::prompts;

pub async fn run(yes: bool) -> Result<()> {
    super::readiness::ensure_project_ready()?;
    if !yes && !prompts::confirm_site_runtime()? {
        println!("Skipped runtime setup.");
        println!();
        println!("{}", output::next_step_with_detail("bonesdeploy site runtime", "when ready"));
        return Ok(());
    }
    apply().await?;
    println!("Runtime applied.");
    Ok(())
}

pub(super) async fn apply() -> Result<()> {
    println!("Applying runtime...");
    let cfg = config::load(Path::new(paths::BONESDEPLOY_CONFIG_FILE))?;
    apply_runtime(&cfg, Path::new(".")).await?;
    Ok(())
}
