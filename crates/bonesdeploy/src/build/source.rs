use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result, bail};
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::paths;
use tempfile::TempDir;

use crate::infra::git;

pub struct BuildContext {
    context: TempDir,
    pub revision: String,
}

impl BuildContext {
    pub fn path(&self) -> &Path {
        self.context.path()
    }
}

/// Exports the configured committed source tree for either deployment backend.
pub fn export(config: &Bones) -> Result<BuildContext> {
    let context =
        tempfile::Builder::new().prefix("bonesdeploy-build-").tempdir().context("Failed to create build context")?;
    let repo = env::current_dir().context("Failed to determine project directory")?;
    let revision = git::resolve_branch_commit(&repo, &config.branch)?;
    git::export_commit(&repo, &revision, context.path())?;
    sanitize_exported_context(context.path())?;

    Ok(BuildContext { context, revision })
}

/// Removes the local sensitive environment and committed configuration before
/// anything can read the export.
pub fn sanitize_exported_context(source_context: &Path) -> Result<()> {
    remove_exported_file(source_context, paths::DOT_ENV)?;
    remove_exported_file(source_context, paths::CONFIG_FILE)?;
    remove_exported_file(source_context, paths::LEGACY_PROJECT_CONFIG_FILE)
}

fn remove_exported_file(source_context: &Path, name: &str) -> Result<()> {
    let path = source_context.join(name);
    match fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_file() || metadata.file_type().is_symlink() => {
            fs::remove_file(&path).with_context(|| format!("Failed to remove exported {name}"))?;
        }
        Ok(metadata) => {
            bail!("Exported {name} has unsupported file type: {:?}", metadata.file_type());
        }
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error).with_context(|| format!("Failed to inspect exported {name}")),
    }
    Ok(())
}
