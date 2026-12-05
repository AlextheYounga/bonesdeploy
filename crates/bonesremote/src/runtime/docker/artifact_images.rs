use std::fs;
use std::io::{ErrorKind, Seek};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::str::from_utf8;

use anyhow::{Context, Result, bail};
use bonesdeploy_core::artifact::{self, ComposeImage};
use tempfile::NamedTempFile;

use super::{archive, daemon_command};

pub fn load_artifact_images(context: &Path, images: &[ComposeImage]) -> Result<()> {
    let path = context.join(artifact::COMPOSE_IMAGE_ARCHIVE_FILE);
    let mut file = fs::File::open(&path)
        .with_context(|| format!("Compose artifact is missing image archive {}", path.display()))?;
    let identities = archive::validate(&mut file, images).context("Invalid Compose image archive")?;
    file.rewind()?;
    let status = daemon_command()
        .arg("load")
        .stdin(Stdio::from(file))
        .status()
        .context("Failed to load Compose artifact images")?;
    if !status.success() {
        bail!("Failed to load Compose artifact images: {status}");
    }
    let mut verify_classic_import = false;
    for (tag, ids) in identities {
        let output = daemon_command()
            .args(["image", "inspect", "--format", "{{.Id}}", "--", &tag])
            .output()
            .with_context(|| format!("Failed to verify loaded Compose image {tag}"))?;
        if !output.status.success() {
            bail!("Compose artifact did not load required image {tag}: {}", String::from_utf8_lossy(&output.stderr));
        }
        if !ids.contains(from_utf8(&output.stdout)?.trim()) {
            if ids.has_oci_id() {
                bail!("Loaded Compose image {tag} does not match its verified image ID");
            }
            verify_classic_import = true;
        }
    }
    if verify_classic_import {
        // A containerd daemon synthesizes OCI manifests when importing a classic-only
        // archive. Compare its exported config IDs when inspect has only the new OCI IDs.
        verify_classic_image_configs(context, images)?;
    }
    Ok(())
}

fn verify_classic_image_configs(context: &Path, images: &[ComposeImage]) -> Result<()> {
    let exported = NamedTempFile::new_in(context).context("Failed to stage Compose image verification")?;
    let status = daemon_command()
        .args(["image", "save", "--output"])
        .arg(exported.path())
        .args(images.iter().map(|image| &image.tag))
        .status()
        .context("Failed to export loaded Compose images for verification")?;
    if !status.success() {
        bail!("Failed to export loaded Compose images for verification: {status}");
    }
    // Docker may replace the path while saving, so open the completed export.
    let mut file = fs::File::open(exported.path())?;
    archive::validate(&mut file, images).context("Loaded Compose images do not match their verified image IDs")?;
    Ok(())
}

pub fn validate_artifact_images(context: &Path, images: &[ComposeImage]) -> Result<()> {
    let inventory = context.join(artifact::COMPOSE_IMAGE_INVENTORY_FILE);
    let contents = fs::read(&inventory)
        .with_context(|| format!("Compose artifact is missing image inventory {}", inventory.display()))?;
    let declared: Vec<ComposeImage> =
        serde_json::from_slice(&contents).context("Compose artifact image inventory is not valid JSON")?;
    if declared != images {
        bail!("Compose artifact image inventory does not match the manifest");
    }
    Ok(())
}

pub fn validate_release_override(release: &Path, images: &[ComposeImage]) -> Result<()> {
    let override_path = release.join(artifact::COMPOSE_OVERRIDE_FILE);
    let metadata = fs::symlink_metadata(&override_path)
        .with_context(|| format!("Compose artifact is missing generated override {}", override_path.display()))?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        bail!("Generated Compose override is not a regular non-symlink file: {}", override_path.display());
    }
    let contents = fs::read(&override_path)
        .with_context(|| format!("Failed to read generated Compose override {}", override_path.display()))?;
    if contents != artifact::compose_override_contents(images).as_bytes() {
        bail!("Generated Compose override does not match the artifact manifest: {}", override_path.display());
    }
    Ok(())
}

pub fn release_image_tags(release: &Path) -> Result<Vec<String>> {
    let inventory = release.join(artifact::COMPOSE_IMAGE_INVENTORY_FILE);
    let contents = match fs::read(&inventory) {
        Ok(contents) => contents,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => {
            return Err(error)
                .with_context(|| format!("Failed to read release image inventory {}", inventory.display()));
        }
    };
    let images: Vec<ComposeImage> = serde_json::from_slice(&contents)
        .with_context(|| format!("Release image inventory is not valid JSON: {}", inventory.display()))?;
    // The old flattened tags can also belong to another site on this daemon.
    Ok(images.into_iter().filter(|image| image.image_id.is_some()).map(|image| image.tag).collect())
}

pub fn remove_unreferenced_release_images(release: &Path, retained: &[PathBuf]) -> Result<()> {
    let mut executor = DockerImageExecutor;
    remove_unreferenced_release_images_with(release, retained, &mut executor)
}

pub fn remove_unreferenced_image_tags(tags: &[String], retained: &[PathBuf]) -> Result<()> {
    let mut executor = DockerImageExecutor;
    remove_unreferenced_image_tags_with(tags, retained, &mut executor)
}

pub(crate) fn remove_unreferenced_release_images_with(
    release: &Path,
    retained: &[PathBuf],
    executor: &mut impl ImageExecutor,
) -> Result<()> {
    remove_unreferenced_image_tags_with(&release_image_tags(release)?, retained, executor)
}

fn remove_unreferenced_image_tags_with(
    tags: &[String],
    retained: &[PathBuf],
    executor: &mut impl ImageExecutor,
) -> Result<()> {
    for tag in unreferenced_image_tags(tags, retained)? {
        if !executor.remove(&tag)? && executor.exists(&tag)? {
            bail!("Failed to remove release-specific Compose image {tag}");
        }
    }
    Ok(())
}

pub(crate) trait ImageExecutor {
    fn remove(&mut self, tag: &str) -> Result<bool>;
    fn exists(&mut self, tag: &str) -> Result<bool>;
}

struct DockerImageExecutor;

impl ImageExecutor for DockerImageExecutor {
    fn remove(&mut self, tag: &str) -> Result<bool> {
        Ok(daemon_command().args(["image", "rm", tag]).status()?.success())
    }

    fn exists(&mut self, tag: &str) -> Result<bool> {
        Ok(daemon_command().args(["image", "inspect", tag]).status()?.success())
    }
}

pub fn unreferenced_image_tags(tags: &[String], retained: &[PathBuf]) -> Result<Vec<String>> {
    let retained_tags = retained.iter().try_fold(Vec::new(), |mut tags, path| {
        tags.extend(release_image_tags(path)?);
        Ok::<_, anyhow::Error>(tags)
    })?;
    Ok(tags.iter().filter(|tag| !retained_tags.contains(tag)).cloned().collect())
}

pub fn unreferenced_release_image_tags(release: &Path, retained: &[PathBuf]) -> Result<Vec<String>> {
    let tags = release_image_tags(release)?;
    unreferenced_image_tags(&tags, retained)
}
