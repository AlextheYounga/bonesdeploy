use std::path::Path;

use anyhow::{Context, Result};
use console::style;

use crate::config;
use crate::infra::ssh;
use crate::ui::output;
use bonesdeploy_core::paths;

pub async fn run() -> Result<()> {
    let config_file = Path::new(paths::BONESDEPLOY_CONFIG_FILE);
    let cfg = config::load(config_file).context(super::deploy::local_bones_load_error())?;

    println!(
        "{} {} {} {}",
        style("Rolling back").yellow().bold(),
        style(&cfg.project_name).bold(),
        style("on").dim(),
        style(&cfg.host).dim(),
    );

    let session = ssh::SshTransport::connect_privileged(&cfg).await?;
    let command = format!("bonesremote release rollback --site {}", ssh::shell_quote(&cfg.project_name));
    session.stream_cmd(&command).await?;
    session.close().await?;

    println!("{} Rollback complete.", output::success_marker());
    println!();
    println!("{}", output::next_step("bonesdeploy site status"));

    Ok(())
}
