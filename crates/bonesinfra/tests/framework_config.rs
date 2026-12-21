use std::fs;

use anyhow::Result;
use bonesdeploy_core::config::Bones;
use bonesinfra::{ProvisioningContext, frameworks};

// When project configuration names a framework but contains no framework definition, planning must fail even if an installed `framework.ron` exists. The asserted configuration error ensures an on-disk snapshot cannot silently supply policy that the user did not select, preventing unintended provisioning from stale project files.
#[test]
fn ignores_an_installed_definition_when_config_has_none() -> Result<()> {
    let project = tempfile::tempdir()?;
    let definition = project.path().join("infra/framework/framework.ron");
    fs::create_dir_all(definition.parent().ok_or_else(|| anyhow::anyhow!("missing framework parent"))?)?;
    fs::write(
        &definition,
        r#"Framework(schema: 1, id: "acme", name: "Acme", variants: [(web_root: "public", web: Static)])"#,
    )?;
    let mut config = Bones::for_site("atlas");
    config.host = "server.example.com".to_owned();
    config.runtime.template = "acme".to_owned();
    let context = ProvisioningContext::from_bones(&config)?;

    let Err(error) = frameworks::plan(&context) else {
        return Err(anyhow::anyhow!("config without a framework was accepted"));
    };

    assert!(format!("{error:#}").contains("config.ron does not contain a definition"));
    Ok(())
}
