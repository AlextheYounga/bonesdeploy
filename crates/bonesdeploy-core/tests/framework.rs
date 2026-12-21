use anyhow::{Context, Result};
use bonesdeploy_core::framework::{assets, built_in};
use bonesdeploy_core::paths;

// Verifies that every embedded built-in framework loads by its asset-derived id and resolves to one usable
// default variant with a non-empty web root. Initialization and provisioning depend on packaged definitions
// being consistent and selectable without project-specific settings. Checking every embedded definition path,
// requiring at least one asset, and asserting id equality and variant selection protect against broken assets,
// ambiguous variants, and empty deployment roots.
#[test]
fn embedded_builtin_frameworks_load_by_id_and_select_a_default_variant() -> Result<()> {
    let definition_suffix = format!("/{}", paths::LOCAL_INFRA_FRAMEWORK_DEFINITION);
    let mut checked = 0;
    for path in assets::paths().into_iter().filter(|path| path.ends_with(&definition_suffix)) {
        let id = path.strip_suffix(&definition_suffix).context("built-in definition path has no framework id")?;
        let definition = built_in::definition(id).map_err(|error| anyhow::anyhow!("{path}: {error:#}"))?;
        assert_eq!(definition.id, id, "{path} declares a different framework id");
        let variant = definition.selected_variant().map_err(|error| anyhow::anyhow!("{path}: {error:#}"))?;
        assert!(!variant.web_root.is_empty(), "{path} selects an empty web root");
        checked += 1;
    }
    assert!(checked > 0, "no embedded built-in framework definitions were checked");
    Ok(())
}
