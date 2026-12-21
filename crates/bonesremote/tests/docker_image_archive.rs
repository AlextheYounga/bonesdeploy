use std::env;
use std::fs::{self, File};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::slice::from_ref;

use anyhow::{Context, Result, ensure};
use bonesdeploy_core::artifact::{COMPOSE_IMAGE_ARCHIVE_FILE, ComposeImage};
use bonesremote::runtime::docker::command::load_artifact_images;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tar::{Builder, Header};

const CONFIG: &[u8] = br#"{"architecture":"amd64","os":"linux"}"#;

// Compose image import must load only the exact tags and content identities validated from the artifact, not whatever else a Docker archive claims to contain. The scenarios accept either verified ID, reject a post-load daemon ID mismatch, and reject extra classic/OCI tags or differing OCI content before `docker load`; the command log establishes which checks ran. This protects deployments from substituted or unrelated images and ensures verification failures cannot be bypassed by archive metadata.
#[test]
fn compose_archive_loads_only_verified_tags_and_checks_the_loaded_content() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let fixture = directory.path();
    let config_id = digest(CONFIG);
    let oci_manifest = json!({"config":{"digest":config_id}}).to_string();
    let oci_id = digest(oci_manifest.as_bytes());
    let image = ComposeImage::new("atlas", "web".into(), &oci_id)?;
    let manifest = json!([{"RepoTags":[image.tag], "Config":"config.json"}]);
    let oci_entry = json!({
        "digest":oci_id,
        "annotations":{"io.containerd.image.name":format!("docker.io/{}",image.tag)}
    });

    for id in [&config_id, &oci_id] {
        write_archive(fixture, &manifest, Some(from_ref(&oci_entry)), &oci_manifest)?;
        assert_eq!(invoke_import(fixture, &image, id, "")?, "load\nimage inspect\n");
    }
    let wrong_id = format!("sha256:{}", "b".repeat(64));
    assert_eq!(
        invoke_import(fixture, &image, &wrong_id, "does not match its verified image ID")?,
        "load\nimage inspect\n"
    );

    let wrong_manifest = json!([{"RepoTags":[image.tag,"example/extra:latest"], "Config":"config.json"}]);
    write_archive(fixture, &wrong_manifest, Some(from_ref(&oci_entry)), &oci_manifest)?;
    assert!(invoke_import(fixture, &image, &oci_id, "Unexpected Docker archive tag")?.is_empty());

    let mut unrelated = oci_entry.clone();
    unrelated["annotations"]["io.containerd.image.name"] = json!("docker.io/example/extra:latest");
    write_archive(fixture, &manifest, Some(&[oci_entry.clone(), unrelated]), &oci_manifest)?;
    assert!(invoke_import(fixture, &image, &oci_id, "Unexpected Docker archive OCI tag")?.is_empty());

    let different_config = json!({"config":{"digest":wrong_id}}).to_string();
    let different_digest = digest(different_config.as_bytes());
    let mut replaced = oci_entry;
    replaced["digest"] = json!(different_digest);
    write_archive(fixture, &manifest, Some(&[replaced]), &different_config)?;
    assert!(invoke_import(fixture, &image, &oci_id, "OCI image differs from Docker image")?.is_empty());
    Ok(())
}

// containerd can assign a new OCI image ID when importing a classic-only Docker archive, so comparing only the inspected ID would reject a valid deployment. When inspection returns that synthesized ID, `load_artifact_images` must export the loaded image and successfully revalidate its original config identity, as shown by the `load`, `inspect`, and `save` command sequence. This preserves classic archive compatibility without weakening content verification.
#[test]
fn classic_only_archive_can_be_verified_when_the_daemon_assigns_an_oci_id() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let fixture = directory.path();
    let config_id = digest(CONFIG);
    let oci_manifest = json!({"config":{"digest":config_id}}).to_string();
    let oci_id = digest(oci_manifest.as_bytes());
    let image = ComposeImage::new("atlas", "web".into(), &config_id)?;
    let manifest = json!([{"RepoTags":[image.tag], "Config":"config.json"}]);
    let oci_entry = json!({
        "digest": oci_id,
        "annotations":{"io.containerd.image.name":format!("docker.io/{}",image.tag)}
    });
    write_archive(fixture, &manifest, Some(&[oci_entry]), &oci_manifest)?;
    fs::rename(fixture.join(COMPOSE_IMAGE_ARCHIVE_FILE), fixture.join("daemon-export.tar"))?;
    write_archive(fixture, &manifest, None, &oci_manifest)?;

    assert_eq!(invoke_import(fixture, &image, &oci_id, "")?, "load\nimage inspect\nimage save\n");
    Ok(())
}

// This test is the isolated subprocess entry point used by the archive scenarios to exercise the real `load_artifact_images` path against a recording Docker executable. With fixture environment variables set, it returns import success directly or asserts that the failure contains the scenario's expected verification error; without them it is a no-op so normal test runs do not require Docker. The parent tests use its exit status and command log to distinguish accepted imports from pre- and post-load rejections.
#[test]
fn run_compose_image_import() -> Result<()> {
    let Some(fixture) = env::var_os("BONES_ARCHIVE_FIXTURE") else { return Ok(()) };
    let image = ComposeImage::new("atlas", "web".into(), &env::var("BONES_ARCHIVE_IMAGE_ID")?)?;
    let result = load_artifact_images(&PathBuf::from(fixture), &[image]);
    let expected_error = env::var("BONES_ARCHIVE_EXPECTED_ERROR")?;
    if expected_error.is_empty() {
        return result;
    }
    let error = result.err().context("Expected import to fail")?;
    assert!(format!("{error:#}").contains(&expected_error), "{error:#}");
    Ok(())
}

fn invoke_import(fixture: &Path, image: &ComposeImage, daemon_id: &str, expected_error: &str) -> Result<String> {
    let docker = fixture.join("docker");
    let log = fixture.join("docker.log");
    fs::write(&log, "")?;
    fs::write(
        &docker,
        "#!/bin/sh\nprintf '%s\\n' \"$1${2:+ $2}\" >> \"$BONES_ARCHIVE_LOG\"\n\
         case \"$2\" in\n\
         inspect) printf '%s\\n' \"$BONES_ARCHIVE_DAEMON_ID\" ;;\n\
         save) /usr/bin/cp \"$BONES_ARCHIVE_FIXTURE/daemon-export.tar\" \"$4\" ;;\n\
         esac\n",
    )?;
    fs::set_permissions(&docker, fs::Permissions::from_mode(0o755))?;
    let output = Command::new(env::current_exe()?)
        .args(["--exact", "run_compose_image_import", "--nocapture"])
        .env("PATH", fixture)
        .env("BONES_ARCHIVE_FIXTURE", fixture)
        .env("BONES_ARCHIVE_IMAGE_ID", image.image_id.as_deref().context("Missing expected image ID")?)
        .env("BONES_ARCHIVE_LOG", &log)
        .env("BONES_ARCHIVE_DAEMON_ID", daemon_id)
        .env("BONES_ARCHIVE_EXPECTED_ERROR", expected_error)
        .output()?;
    ensure!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(fs::read_to_string(log)?)
}

fn write_archive(fixture: &Path, manifest: &Value, index_entries: Option<&[Value]>, oci_manifest: &str) -> Result<()> {
    let mut archive = Builder::new(File::create(fixture.join(COMPOSE_IMAGE_ARCHIVE_FILE))?);
    let oci_path = format!("blobs/sha256/{:x}", Sha256::digest(oci_manifest.as_bytes()));
    let mut files = vec![("manifest.json", manifest.to_string().into_bytes()), ("config.json", CONFIG.to_vec())];
    if let Some(entries) = index_entries {
        files.push(("index.json", json!({"manifests":entries}).to_string().into_bytes()));
        files.push((oci_path.as_str(), oci_manifest.as_bytes().to_vec()));
    }
    for (name, bytes) in files {
        let mut header = Header::new_ustar();
        header.set_mode(0o644);
        header.set_size(bytes.len() as u64);
        archive.append_data(&mut header, name, bytes.as_slice())?;
    }
    archive.finish()?;
    Ok(())
}

fn digest(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}
