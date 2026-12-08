use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Component, Path, PathBuf};
use std::str;

use anyhow::{Context, Result, bail};
use bonesdeploy_core::framework::assets as built_in_assets;
use bonesdeploy_core::framework::built_in as built_in_definition;
use bonesdeploy_core::framework::{DEFINITION_PATH, Framework};
use bonesdeploy_core::names;
use bonesdeploy_core::paths;

use super::{kit, write_asset};

#[derive(Clone, Debug)]
pub enum PackageSource {
    BuiltIn(String),
    Directory(PathBuf),
}

#[derive(Clone, Debug)]
pub struct FrameworkPackage {
    pub definition: Framework,
    source: PackageSource,
}

impl FrameworkPackage {
    /// Loads a built-in framework by identifier or a framework package directory.
    ///
    /// # Errors
    /// Returns an error when the selector does not name a built-in package or a
    /// valid local package rooted at `infra/framework/framework.ron`.
    pub fn load(selector: &str) -> Result<Self> {
        let path = Path::new(selector);
        if path.is_dir() {
            return Self::from_directory(path);
        }
        Self::built_in(selector)
    }

    pub fn built_in(id: &str) -> Result<Self> {
        Ok(Self { definition: built_in_definition::definition(id)?, source: PackageSource::BuiltIn(id.to_owned()) })
    }

    pub fn from_directory(root: &Path) -> Result<Self> {
        let root =
            root.canonicalize().with_context(|| format!("Failed to resolve framework package {}", root.display()))?;
        validate_package_tree(&root)?;
        let definition_path = root.join(DEFINITION_PATH);
        let source = fs::read_to_string(&definition_path)
            .with_context(|| format!("Failed to read {}", definition_path.display()))?;
        let definition =
            Framework::from_ron(&source).with_context(|| format!("Invalid framework package {}", root.display()))?;
        Ok(Self { definition, source: PackageSource::Directory(root) })
    }

    /// Installs the package overlay into the project after the complete source
    /// tree has passed validation.
    ///
    /// # Errors
    /// Returns an error for invalid package paths or filesystem failures.
    pub fn materialize(&self, project_root: &Path) -> Result<()> {
        let infra = project_root.join(paths::LOCAL_INFRA_DIR);
        let framework = project_root.join(paths::LOCAL_INFRA_FRAMEWORK_DIR);
        if framework.exists() {
            fs::remove_dir_all(&framework).with_context(|| format!("Failed to replace {}", framework.display()))?;
        }
        fs::create_dir_all(&infra)?;
        match &self.source {
            PackageSource::BuiltIn(id) => materialize_embedded(id, project_root)?,
            PackageSource::Directory(root) => materialize_directory(root, project_root)?,
        }
        kit::scaffold_deployment_functions(&infra)?;
        Ok(())
    }

    pub fn asset_text(&self, relative: &str) -> Result<Option<String>> {
        validate_relative(Path::new(relative))?;
        let package_path = format!("{}/{relative}", paths::LOCAL_INFRA_FRAMEWORK_DIR);
        let bytes = match &self.source {
            PackageSource::BuiltIn(id) => built_in_assets::get(&format!("{id}/{package_path}")).map(Cow::into_owned),
            PackageSource::Directory(root) => {
                let path = root.join(package_path);
                path.is_file().then(|| fs::read(path)).transpose()?
            }
        };
        bytes.map(|bytes| String::from_utf8(bytes).context("Framework text asset is not UTF-8")).transpose()
    }
}

#[must_use]
pub fn framework_names() -> Vec<String> {
    built_in_assets::paths()
        .iter()
        .filter_map(|path| path.split('/').next().map(str::to_owned))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

// Compatibility boundary used by existing asset-contract tests.
pub fn framework_asset(path: &str) -> Option<Vec<u8>> {
    let (id, relative) = path.split_once('/')?;
    built_in_assets::get(&format!("{id}/{}/{relative}", paths::LOCAL_INFRA_DIR)).map(Cow::into_owned)
}

#[must_use]
pub fn framework_asset_paths() -> Vec<String> {
    let infix = format!("/{}/", paths::LOCAL_INFRA_DIR);
    built_in_assets::paths()
        .iter()
        .filter_map(|path| {
            let (id, relative) = path.split_once(&infix)?;
            Some(format!("{id}/{relative}"))
        })
        .collect()
}

fn materialize_embedded(id: &str, project_root: &Path) -> Result<()> {
    let prefix = format!("{id}/");
    for embedded in built_in_assets::paths().into_iter().filter(|path| path.starts_with(&prefix)) {
        let relative = embedded.strip_prefix(&prefix).context("embedded framework prefix changed")?;
        if relative == DEFINITION_PATH || relative.ends_with(&format!("/{}", names::ENV_EXAMPLE)) {
            continue;
        }
        validate_install_path(Path::new(relative))?;
        let asset = built_in_assets::get(&embedded).context("embedded framework asset disappeared")?;
        write_asset(project_root, relative, asset.as_ref())?;
    }
    Ok(())
}

fn materialize_directory(root: &Path, project_root: &Path) -> Result<()> {
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            let path = entry.path();
            if file_type.is_symlink() {
                bail!("Framework packages may not contain symlinks: {}", path.display());
            }
            if file_type.is_dir() {
                pending.push(path);
                continue;
            }
            let relative = path.strip_prefix(root).context("framework package path escaped its root")?;
            validate_install_path(relative)?;
            if relative == Path::new(DEFINITION_PATH)
                || relative.file_name().is_some_and(|name| name == names::ENV_EXAMPLE)
            {
                continue;
            }
            let destination = project_root.join(relative);
            if let Some(parent) = destination.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::copy(&path, &destination).with_context(|| {
                format!("Failed to install framework asset {} to {}", path.display(), destination.display())
            })?;
            if relative.starts_with(paths::LOCAL_INFRA_DEPLOYMENT_DIR) {
                fs::set_permissions(&destination, fs::Permissions::from_mode(0o755))
                    .with_context(|| format!("Failed to make {} executable", destination.display()))?;
            }
        }
    }
    Ok(())
}

fn validate_package_tree(root: &Path) -> Result<()> {
    let mut pending = vec![root.to_path_buf()];
    let mut definition = false;
    while let Some(directory) = pending.pop() {
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            let path = entry.path();
            if file_type.is_symlink() {
                bail!("Framework packages may not contain symlinks: {}", path.display());
            }
            if file_type.is_dir() {
                pending.push(path);
                continue;
            }
            let relative = path.strip_prefix(root).context("framework package path escaped its root")?;
            validate_install_path(relative)?;
            definition |= relative == Path::new(DEFINITION_PATH);
        }
    }
    if !definition {
        bail!("Framework package is missing {DEFINITION_PATH}");
    }
    Ok(())
}

fn validate_install_path(path: &Path) -> Result<()> {
    validate_relative(path)?;
    if path.starts_with(paths::LOCAL_INFRA_FRAMEWORK_DIR) || path.starts_with(paths::LOCAL_INFRA_DEPLOYMENT_DIR) {
        return Ok(());
    }
    bail!(
        "Framework package path {} must be under {}/ or {}/",
        path.display(),
        paths::LOCAL_INFRA_FRAMEWORK_DIR,
        paths::LOCAL_INFRA_DEPLOYMENT_DIR
    )
}

fn validate_relative(path: &Path) -> Result<()> {
    if path.as_os_str().is_empty()
        || path.is_absolute()
        || path.components().any(|component| !matches!(component, Component::Normal(_)))
    {
        bail!("Framework package paths must be non-empty relative paths: {}", path.display());
    }
    Ok(())
}
