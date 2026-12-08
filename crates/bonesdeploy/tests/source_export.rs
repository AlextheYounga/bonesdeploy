use std::fs;
use std::os::unix::fs::symlink;

use bonesdeploy::build::source::sanitize_exported_context;
use bonesdeploy_core::paths;

#[test]
fn exported_context_removes_local_environment_and_preserves_a_symlink_target() -> anyhow::Result<()> {
    let context = tempfile::tempdir()?;
    fs::write(context.path().join(paths::DOT_ENV), "SECRET=tracked")?;
    fs::write(context.path().join(paths::CONFIG_FILE), "Config()")?;

    sanitize_exported_context(context.path())?;

    assert!(!context.path().join(paths::DOT_ENV).exists());
    assert_eq!(fs::read_to_string(context.path().join(paths::CONFIG_FILE))?, "Config()");

    symlink(paths::CONFIG_FILE, context.path().join(paths::DOT_ENV))?;
    sanitize_exported_context(context.path())?;
    assert!(!context.path().join(paths::DOT_ENV).exists());
    assert_eq!(fs::read_to_string(context.path().join(paths::CONFIG_FILE))?, "Config()");
    Ok(())
}
