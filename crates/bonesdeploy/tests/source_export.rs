use std::fs;
use std::os::unix::fs::symlink;

use bonesdeploy::build::source::sanitize_exported_context;
use bonesdeploy_core::paths;

#[test]
fn exported_context_removes_environment_and_config_and_preserves_other_files() -> anyhow::Result<()> {
    let context = tempfile::tempdir()?;
    let committed = context.path().join("composer.json");
    fs::write(&committed, "{}")?;
    fs::write(context.path().join(paths::DOT_ENV), "SECRET=tracked")?;
    fs::create_dir_all(context.path().join(paths::LOCAL_INFRA_DIR))?;
    fs::write(context.path().join(paths::CONFIG_FILE), "Config()")?;

    sanitize_exported_context(context.path())?;

    assert!(!context.path().join(paths::DOT_ENV).exists());
    assert!(!context.path().join(paths::CONFIG_FILE).exists());
    assert_eq!(fs::read_to_string(&committed)?, "{}");

    symlink("composer.json", context.path().join(paths::CONFIG_FILE))?;
    sanitize_exported_context(context.path())?;
    assert!(!context.path().join(paths::CONFIG_FILE).exists());
    fs::write(context.path().join(paths::LEGACY_PROJECT_CONFIG_FILE), "legacy tracked config")?;
    sanitize_exported_context(context.path())?;
    assert!(!context.path().join(paths::LEGACY_PROJECT_CONFIG_FILE).exists());
    assert_eq!(fs::read_to_string(&committed)?, "{}");
    Ok(())
}
