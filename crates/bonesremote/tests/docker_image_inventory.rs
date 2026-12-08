use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use std::slice;

use anyhow::Result;
use bonesdeploy_core::artifact::{self, ComposeImage};
use bonesdeploy_core::paths;
use bonesremote::runtime::docker::command;
use tempfile::TempDir;

const IMAGE_ID: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

#[test]
fn generated_override_is_last_and_pins_release_image_tags() -> Result<()> {
    let fixture = Fixture::new()?;
    fs::write(fixture.root().join("current-release").join(paths::COMPOSE_OVERRIDE_YAML), "services: {}\n")?;
    let image = ComposeImage::new("atlas", "web".into(), IMAGE_ID)?;
    fs::write(
        fixture.root().join("current-release").join(artifact::COMPOSE_IMAGE_INVENTORY_FILE),
        serde_json::to_vec(slice::from_ref(&image))?,
    )?;
    fs::write(
        fixture.root().join("current-release").join(artifact::COMPOSE_OVERRIDE_FILE),
        artifact::compose_override_contents(slice::from_ref(&image)),
    )?;
    command::validate_release_override(&fixture.root().join("current-release"), slice::from_ref(&image))?;

    let files = command::ComposeFiles::discover(&fixture.root().join("current-release"))?;
    assert_eq!(
        files
            .paths()
            .iter()
            .map(|path| path.file_name().map_or_else(String::new, |name| name.to_string_lossy().into_owned()))
            .collect::<Vec<_>>(),
        [paths::COMPOSE_BASE_FILES[0], paths::COMPOSE_OVERRIDE_YAML, paths::COMPOSE_RELEASE_OVERRIDE_FILE]
    );
    assert!(
        fs::read_to_string(fixture.root().join("current-release").join(paths::COMPOSE_RELEASE_OVERRIDE_FILE))?
            .contains(&image.tag)
    );
    Ok(())
}

#[test]
fn generated_override_validation_rejects_missing_mismatched_and_symlinked_files() -> Result<()> {
    let fixture = Fixture::new()?;
    let release = fixture.root().join("current-release");
    let image = ComposeImage::new("atlas", "web".into(), IMAGE_ID)?;
    let path = release.join(artifact::COMPOSE_OVERRIDE_FILE);

    assert!(command::validate_release_override(&release, slice::from_ref(&image)).is_err());
    fs::write(&path, "services: {}\n")?;
    assert!(command::validate_release_override(&release, slice::from_ref(&image)).is_err());
    fs::remove_file(&path)?;
    let outside = fixture.root().join("override-outside");
    fs::write(&outside, artifact::compose_override_contents(slice::from_ref(&image)))?;
    symlink(&outside, &path)?;
    assert!(command::validate_release_override(&release, slice::from_ref(&image)).is_err());
    Ok(())
}

#[test]
fn pruning_preserves_tags_referenced_by_retained_releases() -> Result<()> {
    let fixture = Fixture::new()?;
    let discarded = fixture.root().join("discarded");
    let retained = fixture.root().join("retained");
    fs::create_dir(&discarded)?;
    fs::create_dir(&retained)?;
    fs::write(
        discarded.join(artifact::COMPOSE_IMAGE_INVENTORY_FILE),
        serde_json::to_vec(&[
            serde_json::json!({"service":"web", "tag":"shared", "image_id":IMAGE_ID}),
            serde_json::json!({"service":"job", "tag":"discarded", "image_id":IMAGE_ID}),
            serde_json::json!({"service":"old-service", "tag":"could-belong-to-another-site"}),
        ])?,
    )?;
    fs::write(
        retained.join(artifact::COMPOSE_IMAGE_INVENTORY_FILE),
        serde_json::to_vec(&[
            serde_json::json!({"service":"web", "tag":"shared", "image_id":IMAGE_ID}),
            serde_json::json!({"service":"job", "tag":"retained"}),
        ])?,
    )?;

    assert_eq!(command::unreferenced_release_image_tags(&discarded, &[retained])?, ["discarded"]);
    Ok(())
}

#[test]
fn manifest_cleanup_calculates_only_unretained_tags() -> Result<()> {
    let fixture = Fixture::new()?;
    let retained = fixture.root().join("retained-manifest");
    fs::create_dir(&retained)?;
    fs::write(
        retained.join(artifact::COMPOSE_IMAGE_INVENTORY_FILE),
        serde_json::to_vec(&[serde_json::json!({"service":"web", "tag":"shared", "image_id":IMAGE_ID})])?,
    )?;

    assert_eq!(command::unreferenced_image_tags(&["shared".into(), "failed".into()], &[retained])?, ["failed"]);
    Ok(())
}

struct Fixture {
    directory: TempDir,
}

impl Fixture {
    fn new() -> Result<Self> {
        let directory = TempDir::new()?;
        fs::create_dir_all(directory.path().join("shared"))?;
        let current = directory.path().join("current-release");
        fs::create_dir(&current)?;
        fs::write(current.join(paths::COMPOSE_BASE_FILES[0]), "services: {}\n")?;
        symlink(&current, directory.path().join("current"))?;
        Ok(Self { directory })
    }

    fn root(&self) -> &Path {
        self.directory.path()
    }
}
