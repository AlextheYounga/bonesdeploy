pub mod frameworks;
pub mod kit;
pub mod skill;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use anyhow::{Context, Result};

use bonesdeploy_core::paths;

fn write_asset(bones_dir: &Path, relative_path: &str, bytes: &[u8]) -> Result<()> {
    let dest = bones_dir.join(relative_path);

    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).with_context(|| format!("Failed to create {}", parent.display()))?;
    }

    fs::write(&dest, bytes).with_context(|| format!("Failed to write {}", dest.display()))?;

    let project_deployment = Path::new(paths::LOCAL_INFRA_DIR).join(paths::KIT_DEPLOYMENT_DIR);
    if Path::new(relative_path).starts_with(paths::KIT_DEPLOYMENT_DIR)
        || Path::new(relative_path).starts_with(project_deployment)
    {
        fs::set_permissions(&dest, fs::Permissions::from_mode(0o755))
            .with_context(|| format!("Failed to set permissions on {}", dest.display()))?;
    }

    Ok(())
}
