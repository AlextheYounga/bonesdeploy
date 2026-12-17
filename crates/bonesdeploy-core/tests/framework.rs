use anyhow::Context;
use anyhow::Result;
use bonesdeploy_core::framework::{Framework, assets};
use bonesdeploy_core::paths;

#[test]
fn parses_every_builtin_framework_definition() -> Result<()> {
    let definition_suffix = format!("/{}", paths::LOCAL_INFRA_FRAMEWORK_DEFINITION);
    for path in assets::paths().into_iter().filter(|path| path.ends_with(&definition_suffix)) {
        let source = String::from_utf8(assets::get(&path).context("embedded definition disappeared")?.into_owned())?;
        Framework::from_ron(&source).map_err(|error| anyhow::anyhow!("{path}: {error:#}"))?;
    }
    Ok(())
}
