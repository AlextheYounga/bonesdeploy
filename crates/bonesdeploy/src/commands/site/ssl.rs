use std::path::Path;

use anyhow::{Result, bail};
use bonesdeploy_core::paths;
use bonesinfra::provisioning::apply_ssl;
use console::style;

use crate::config;
use crate::ui::output;
use crate::ui::prompts;

pub async fn run(yes: bool, domain: Option<String>, email: Option<String>) -> Result<()> {
    let config_file = Path::new(paths::BONESDEPLOY_CONFIG_FILE);
    let loaded = config::load_local(config_file)?;
    let mut cfg = loaded.environment;
    if let Some(value) = domain {
        cfg.domain = value.trim().to_string();
    } else if cfg.domain.is_empty() && !yes {
        cfg.domain = prompts::prompt_ssl_domain(Some(&cfg))?;
    }
    if let Some(value) = email {
        cfg.email = value.trim().to_string();
    } else if cfg.email.is_empty() && !yes {
        cfg.email = prompts::prompt_ssl_email(Some(&cfg))?;
    }
    if cfg.domain.is_empty() {
        bail!("SSL domain is missing. Pass --domain or set BONES_DOMAIN in root .env");
    }
    if cfg.email.is_empty() {
        bail!("SSL email is missing. Pass --email or set BONES_EMAIL in root .env");
    }
    if !yes && !prompts::confirm_site_ssl()? {
        println!("Skipped HTTPS setup.");
        println!();
        println!("{}", output::next_step_with_detail("bonesdeploy site ssl", "when DNS is ready"));
        return Ok(());
    }
    println!("{} {}", style("Configuring HTTPS for").cyan().bold(), style(&cfg.domain).bold());
    apply_ssl(&cfg, Path::new(".")).await?;
    config::write_local_environment(&cfg, Path::new(paths::DOT_ENV))?;
    println!("{} HTTPS configured.", output::success_marker());
    println!();
    println!("{}", output::next_step("bonesdeploy deploy"));
    Ok(())
}
