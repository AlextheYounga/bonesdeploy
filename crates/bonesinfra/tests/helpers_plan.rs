use std::fs;
use std::sync::Arc;

use anyhow::Result;
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::{names, paths};
use bonesinfra::provisioning::{ProvisioningPlan, prepare_helpers};
use bonesinfra::{ProvisioningRuntime, ServerContext, TemplateResolver};
use rustinfra::connectors::Connector;
use rustinfra::operations::{DeployRuntime, NullReporter};

mod common;

use common::{RecordingConnector, run_plan};

// Executing helper provisioning with project templates must install the baseline packages and tools, upload the expected shell and editor assets, and render etckeeper recording as the final command. Inspecting the recording connector's commands and upload contents verifies the complete host-side workflow and protects against missing tools, stale configuration, or an etc snapshot taken before helper changes finish.
#[tokio::test]
async fn helper_execution_installs_packages_tools_assets_and_records_etc_last() -> Result<()> {
    let project = tempfile::tempdir()?;
    for (path, content) in [
        (paths::ASSET_INSTALL_DEBIAN_ALIASES, "debian aliases script"),
        (paths::ASSET_INSTALL_NEOVIM, "neovim installer script"),
        (paths::ASSET_INSTALL_NEOVIM_CONFIG, "neovim config installer script"),
        (paths::ASSET_STARSHIP_TOML, "starship configuration"),
        (paths::ASSET_BONESINFRA_SHELL_PROFILE, "shell profile content"),
        (names::ETCKEEPER_TEMPLATE, include_str!("../templates/scripts/etckeeper-record.sh.j2")),
    ] {
        let target = project.path().join(paths::LOCAL_INFRA_TEMPLATES_DIR).join(path);
        fs::create_dir_all(target.parent().ok_or_else(|| anyhow::anyhow!("asset has no parent"))?)?;
        fs::write(target, content)?;
    }
    let mut config = Bones::for_site("example");
    config.host = "server.example.com".to_owned();
    let server = ServerContext::from_bones(&config)?;
    let provisioning = ProvisioningRuntime::new(&server)?;
    let deploy = prepare_helpers(&provisioning, &TemplateResolver::new(project.path()))?;
    let plan = ProvisioningPlan::single("helpers", deploy);
    let connector = Arc::new(RecordingConnector::default());
    let selected: Arc<dyn Connector> = connector.clone();
    let runtime = DeployRuntime::new([(server.host.clone(), selected)].into_iter().collect())
        .with_reporter(Arc::new(NullReporter));

    run_plan(&plan, &runtime, provisioning.inventory()).await?;

    let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    let packages = commands
        .iter()
        .find(|command| command.contains("apt-get") && command.contains(" install "))
        .ok_or_else(|| anyhow::anyhow!("helper apt package installation was not executed: {commands:?}"))?;
    for package in ["age", "ripgrep", "jq", "tmux", "btop"] {
        assert!(packages.contains(package), "helper package {package} was not installed: {packages}");
    }
    assert!(
        commands.iter().any(|command| command.contains("https://starship.rs/install.sh")),
        "starship prompt installer was not executed: {commands:?}"
    );
    assert!(
        commands.iter().any(|command| command.contains("/usr/local/lib/bonesinfra/install-neovim.sh")),
        "neovim installer was not executed: {commands:?}"
    );
    assert!(
        commands.iter().any(|command| command.contains("rainfrog/main/install.sh")),
        "rainfrog installer was not executed: {commands:?}"
    );

    let uploads = connector.uploads.lock().unwrap_or_else(|error| error.into_inner());
    let uploaded = |path: &str| {
        uploads
            .iter()
            .find(|(destination, _)| destination == path)
            .map(|(_, content)| String::from_utf8_lossy(content).into_owned())
    };
    assert_eq!(uploaded(paths::ETC_STARSHIP_CONFIG).as_deref(), Some("starship configuration"));
    assert_eq!(uploaded(paths::ETC_PROFILE_D_BONESINFRA_SHELL).as_deref(), Some("shell profile content"));
    assert_eq!(
        uploaded(&format!("{}/install-neovim.sh", paths::USR_LOCAL_LIB_BONESINFRA)).as_deref(),
        Some("neovim installer script")
    );
    assert!(uploads.iter().any(|(_, content)| content == b"debian aliases script"));
    assert!(uploads.iter().any(|(_, content)| content == b"neovim config installer script"));

    let record = uploads
        .iter()
        .find(|(_, content)| {
            let text = String::from_utf8_lossy(content);
            text.contains("etckeeper commit") && text.contains("BonesInfra helper provisioning")
        })
        .ok_or_else(|| anyhow::anyhow!("etckeeper record script was not rendered and uploaded"))?;
    assert!(
        commands.last().is_some_and(|command| command.contains(&record.0)),
        "etckeeper record must execute last: {commands:?}"
    );
    Ok(())
}
