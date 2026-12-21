use std::env;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::slice::from_ref;

use anyhow::{Result, ensure};
use bonesdeploy_core::artifact::{COMPOSE_IMAGE_INVENTORY_FILE, ComposeImage};
use bonesdeploy_core::paths;
use bonesremote::release::prune::prune_old_releases;

const IMAGE_ID_A: &str = "sha256:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const IMAGE_ID_B: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

// Release pruning must reclaim only images unique to the deleted release while preserving images referenced by retained releases and legacy tags whose ownership cannot be established. In the retained scenario, pruning must remove only the old release directory and issue removal for its unshared web image and absent worker tag, followed by inspection of that already-missing tag; the shared job image and ambiguous legacy tag must produce no Docker calls. These assertions protect active releases and other sites from accidental image deletion while allowing safe cleanup to finish.
#[test]
fn pruning_releases_removes_unreferenced_images_and_preserves_shared_and_legacy_tags() -> Result<()> {
    let absent_worker = image_tag("worker", IMAGE_ID_B)?;
    run_cleanup_scenario("retained", &absent_worker, &absent_worker)
}

// If Docker cannot remove an image that still exists, pruning must stop before deleting its release directory so the deployment retains a recoverable artifact and an accurate image inventory. The failure scenario requires an error naming the release-specific web image, verifies both old and retained release directories remain, and checks the `rm`/`inspect` sequence that established the image still exists. This prevents failed cleanup from being reported as successful pruning or causing data loss.
#[test]
fn failed_image_removal_preserves_the_release_being_pruned() -> Result<()> {
    let web = image_tag("web", IMAGE_ID_A)?;
    run_cleanup_scenario("failure", &web, "")
}

fn image_tag(service: &str, image_id: &str) -> Result<String> {
    Ok(ComposeImage::new("atlas", service.to_string(), image_id)?.tag)
}

fn run_cleanup_scenario(scenario: &str, rm_fail_tag: &str, inspect_missing_tag: &str) -> Result<()> {
    let root = tempfile::tempdir()?;
    let bin = root.path().join("bin");
    fs::create_dir(&bin)?;
    let docker = bin.join("docker");
    fs::write(
        &docker,
        "#!/bin/sh\nprintf '%s %s %s\\n' \"$1\" \"$2\" \"$3\" >> \"$BONES_DOCKER_LOG\"\n\
         if [ \"$2\" = \"rm\" ] && [ \"$3\" = \"$BONES_DOCKER_RM_FAIL_TAG\" ]; then exit 1; fi\n\
         if [ \"$2\" = \"inspect\" ] && [ \"$3\" = \"$BONES_DOCKER_INSPECT_MISSING_TAG\" ]; then exit 1; fi\n",
    )?;
    fs::set_permissions(&docker, fs::Permissions::from_mode(0o755))?;
    let output = Command::new(env::current_exe()?)
        .args(["--exact", "run_cleanup_with_recording_docker", "--nocapture"])
        .env("BONES_CLEANUP_ROOT", root.path())
        .env("BONES_CLEANUP_SCENARIO", scenario)
        .env("BONES_DOCKER_LOG", root.path().join("docker.log"))
        .env("BONES_DOCKER_RM_FAIL_TAG", rm_fail_tag)
        .env("BONES_DOCKER_INSPECT_MISSING_TAG", inspect_missing_tag)
        .env("PATH", bin)
        .output()?;
    ensure!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

// This subprocess entry point runs the real `prune_old_releases` scenarios against a recording Docker executable, allowing the parent tests to observe daemon calls without a running daemon. It dispatches the retained and failure fixtures through their production pruning paths and propagates assertion failures via a nonzero exit; with no cleanup environment it returns successfully as a no-op. The parent's status check therefore makes the filesystem and Docker-log assertions evidence of actual cleanup behavior.
#[test]
fn run_cleanup_with_recording_docker() -> Result<()> {
    let Some(root) = env::var_os("BONES_CLEANUP_ROOT") else { return Ok(()) };
    let root = PathBuf::from(root);
    match env::var("BONES_CLEANUP_SCENARIO")?.as_str() {
        "retained" => prune_preserves_retained_and_legacy_images(&root),
        "failure" => prune_failure_keeps_release(&root),
        scenario => anyhow::bail!("unknown cleanup scenario: {scenario}"),
    }
}

fn prune_preserves_retained_and_legacy_images(root: &Path) -> Result<()> {
    let (project_root, old_release, retained_release) = create_release_project(root)?;
    let web = ComposeImage::new("atlas", "web".into(), IMAGE_ID_A)?;
    let shared = ComposeImage::new("atlas", "job".into(), IMAGE_ID_A)?;
    let absent = ComposeImage::new("atlas", "worker".into(), IMAGE_ID_B)?;
    let legacy =
        ComposeImage { service: "old-service".into(), tag: "could-belong-to-another-site".into(), image_id: None };
    write_inventory(&old_release, &[web.clone(), shared.clone(), absent.clone(), legacy])?;
    write_inventory(&retained_release, &[shared])?;

    let pruned = prune_old_releases(&project_root.to_string_lossy(), 1)?;

    assert_eq!(pruned, vec!["20260101_000000"]);
    assert!(!old_release.exists(), "pruned release directory must be removed");
    assert!(retained_release.exists(), "retained release directory must remain");
    assert_eq!(
        docker_calls()?,
        vec![
            format!("image rm {}", web.tag),
            format!("image rm {}", absent.tag),
            format!("image inspect {}", absent.tag),
        ]
    );
    Ok(())
}

fn prune_failure_keeps_release(root: &Path) -> Result<()> {
    let (project_root, old_release, retained_release) = create_release_project(root)?;
    let web = ComposeImage::new("atlas", "web".into(), IMAGE_ID_A)?;
    let retained = ComposeImage::new("atlas", "job".into(), IMAGE_ID_A)?;
    write_inventory(&old_release, from_ref(&web))?;
    write_inventory(&retained_release, &[retained])?;

    let Err(error) = prune_old_releases(&project_root.to_string_lossy(), 1) else {
        anyhow::bail!("release pruning must fail while a release image remains on the daemon");
    };

    assert!(
        error.to_string().contains(&format!("Failed to remove release-specific Compose image {}", web.tag)),
        "{error:#}"
    );
    assert!(old_release.exists(), "failed image cleanup must preserve the release directory");
    assert!(retained_release.exists());
    assert_eq!(docker_calls()?, vec![format!("image rm {}", web.tag), format!("image inspect {}", web.tag)]);
    Ok(())
}

fn create_release_project(root: &Path) -> Result<(PathBuf, PathBuf, PathBuf)> {
    let project_root = root.join("project");
    let releases = project_root.join(paths::RELEASES_DIR);
    let old_release = releases.join("20260101_000000");
    let retained_release = releases.join("20260102_000000");
    fs::create_dir_all(&old_release)?;
    fs::create_dir_all(&retained_release)?;
    symlink(&retained_release, project_root.join(paths::CURRENT_LINK))?;
    Ok((project_root, old_release, retained_release))
}

fn write_inventory(release: &Path, images: &[ComposeImage]) -> Result<()> {
    fs::write(release.join(COMPOSE_IMAGE_INVENTORY_FILE), serde_json::to_vec(images)?)?;
    Ok(())
}

fn docker_calls() -> Result<Vec<String>> {
    let log = env::var("BONES_DOCKER_LOG")?;
    Ok(fs::read_to_string(log)?.lines().map(str::to_owned).collect())
}
