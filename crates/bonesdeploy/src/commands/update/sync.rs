use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use anyhow::{Context, Result};
use bonesdeploy_core::paths;

pub fn refresh_local_infrastructure(source_dir: &Path, project_root: &Path, template: Option<&str>) -> Result<()> {
    let infra_dir = project_root.join(paths::LOCAL_INFRA_DIR);
    if !infra_dir.exists() {
        return Ok(());
    }
    bonesinfra::reject_custom_provisioning(project_root)?;

    sync_kit_deployment_functions(source_dir, &infra_dir)?;
    if let Some(template) = template {
        if is_framework_id(template) {
            let built_in = source_dir
                .join("crates/bonesdeploy-core/frameworks")
                .join(template)
                .join(paths::LOCAL_INFRA_DEPLOYMENT_DIR);
            if built_in.is_dir() {
                sync_tree(&built_in, &infra_dir.join(paths::DEPLOYMENT_DIR), true)?;
            }
        }
    }

    Ok(())
}

fn is_framework_id(value: &str) -> bool {
    value.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && value.bytes().all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

fn sync_kit_deployment_functions(source_dir: &Path, infra_dir: &Path) -> Result<()> {
    for name in [paths::DEPLOYMENT_FUNCTIONS_FILE, paths::DEPLOYMENT_MISE_FILE] {
        let source = source_dir.join("crates/bonesdeploy/assets/kit/deployment").join(name);
        if source.is_file() {
            copy_file(&source, &infra_dir.join("deployment").join(name), true)?;
        }
    }
    Ok(())
}

fn sync_tree(source_root: &Path, dest_root: &Path, executable: bool) -> Result<()> {
    if !source_root.is_dir() {
        return Ok(());
    }

    for entry in fs::read_dir(source_root).with_context(|| format!("Failed to read {}", source_root.display()))? {
        let entry = entry.with_context(|| format!("Failed to read entry in {}", source_root.display()))?;
        let file_type =
            entry.file_type().with_context(|| format!("Failed to read file type for {}", entry.path().display()))?;
        let source_path = entry.path();
        let dest_path = dest_root.join(entry.file_name());

        if file_type.is_dir() {
            fs::create_dir_all(&dest_path).with_context(|| format!("Failed to create {}", dest_path.display()))?;
            sync_tree(&source_path, &dest_path, executable)?;
            continue;
        }

        copy_file(&source_path, &dest_path, executable)?;
    }

    Ok(())
}

fn copy_file(source: &Path, dest: &Path, executable: bool) -> Result<()> {
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).with_context(|| format!("Failed to create {}", parent.display()))?;
    }

    fs::copy(source, dest).with_context(|| format!("Failed to copy {} to {}", source.display(), dest.display()))?;

    if executable {
        fs::set_permissions(dest, fs::Permissions::from_mode(0o755))
            .with_context(|| format!("Failed to set permissions on {}", dest.display()))?;
    }

    Ok(())
}
