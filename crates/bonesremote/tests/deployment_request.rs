use std::fs;
use std::io::Cursor;

use anyhow::Result;
use bonesdeploy_core::artifact::{ArtifactManifest, ComposeImage, write_manifest};
use bonesdeploy_core::config::{self, Bones, RuntimeBackend};
use bonesremote::control_plane;
use bonesremote::release::lifecycle::request;
use bonesremote::release::state::{DeploymentLock, override_sites_root};
use bonesremote::shared;

const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";

fn config_ron(docker: bool) -> Result<String> {
    let mut bones = Bones::for_site("atlas");
    if docker {
        bones.runtime.backend = RuntimeBackend::Docker;
    }
    config::to_ron(&bones)
}

fn frame(manifest: &ArtifactManifest) -> Result<Cursor<Vec<u8>>> {
    let mut bytes = Vec::new();
    write_manifest(&mut bytes, manifest)?;
    Ok(Cursor::new(bytes))
}

// Deployment requests must acquire the site lock before consuming configuration or artifact bytes so a concurrent deployment cannot be invalidated partway through receipt. While the lock is held, `request::receive` must report an already-running deployment and leave the input cursor at zero; after unlocking, the same malformed input must still be unread because invalid configuration is rejected first. This protects lock ordering and ensures failures do not partially consume an artifact stream.
#[test]
fn deployment_acquires_the_lock_before_reading_the_configuration_or_artifact() -> Result<()> {
    let root = tempfile::tempdir()?;
    let _sites = override_sites_root(root.path().join("sites"));
    let _conf = control_plane::override_control_plane_root(root.path().join("conf"));
    control_plane::store("atlas", &config_ron(false)?)?;
    let lock = DeploymentLock::acquire("atlas")?;
    fs::write(control_plane::snapshot_path("atlas"), "invalid json")?;
    let mut input = Cursor::new(b"not a manifest".to_vec());

    let Err(error) = request::receive("atlas", &mut input) else {
        anyhow::bail!("locked deployment was accepted");
    };
    assert!(error.to_string().contains("already running"), "{error:#}");
    assert_eq!(input.position(), 0);
    drop(lock);
    let Err(error) = request::receive("atlas", &mut input) else {
        anyhow::bail!("invalid configuration was accepted");
    };
    assert!(format!("{error:#}").contains("parse"), "{error:#}");
    assert_eq!(input.position(), 0);
    Ok(())
}

// Application environment installation shares the deployment mutation path but must not allow artifact-supplied dotenv data to overwrite operator-only `BONES_*` secrets. After a valid native request produces a mutation, `shared::install_environment` must reject `BONES_BORG_PASSPHRASE` and name the forbidden key in its error. This protects backup credentials and other operator settings from artifact-controlled environment injection.
#[test]
fn shared_environment_installation_rejects_operator_only_bones_keys() -> Result<()> {
    let root = tempfile::tempdir()?;
    let _sites = override_sites_root(root.path().join("sites"));
    let _conf = control_plane::override_control_plane_root(root.path().join("conf"));
    control_plane::store("atlas", &config_ron(false)?)?;
    let manifest = ArtifactManifest::new_native_tree("atlas".into(), REVISION.into(), 1, &"a".repeat(64));
    let (mutation, _) = request::receive("atlas", &mut frame(&manifest)?)?;

    let Err(error) =
        shared::install_environment(&mutation, &mut Cursor::new(b"BONES_BORG_PASSPHRASE=operator-only\n".to_vec()))
    else {
        anyhow::bail!("operator-only dotenv key was accepted into the application environment");
    };
    assert!(error.to_string().contains("BONES_BORG_PASSPHRASE"), "{error:#}");
    Ok(())
}

// Artifact receipt must bind the uploaded manifest to both the destination site and its configured runtime before returning a deployment guard. The backend matrix accepts only native/native and Compose/Docker pairings and confirms accepted requests retain the site lock, while a manifest for `other` is rejected with a site-mismatch error. These observations prevent cross-site deployment and runtime-specific payload execution, and ensure successful validation cannot leave the site unlocked.
#[test]
fn deployment_accepts_only_artifacts_matching_the_configured_backend_and_site() -> Result<()> {
    let root = tempfile::tempdir()?;
    let _sites = override_sites_root(root.path().join("sites"));
    let _conf = control_plane::override_control_plane_root(root.path().join("conf"));
    let native = ArtifactManifest::new_native_tree("atlas".into(), REVISION.into(), 1, &"a".repeat(64));
    let image = ComposeImage::new("atlas", "web".into(), &format!("sha256:{}", "a".repeat(64)))?;
    let compose = native.clone().with_compose_images(vec![image]);
    for (docker, manifest, accepted) in
        [(false, &native, true), (false, &compose, false), (true, &native, false), (true, &compose, true)]
    {
        control_plane::store("atlas", &config_ron(docker)?)?;
        let result = request::receive("atlas", &mut frame(manifest)?);
        assert_eq!(result.is_ok(), accepted, "docker={docker}, manifest={:?}", manifest.kind);
        if let Ok((guard, _)) = result {
            assert!(DeploymentLock::acquire("atlas").is_err(), "successful request must retain the site lock");
            drop(guard);
        }
    }
    let other = ArtifactManifest::new_native_tree("other".into(), REVISION.into(), 1, &"a".repeat(64));
    control_plane::store("atlas", &config_ron(false)?)?;
    let Err(error) = request::receive("atlas", &mut frame(&other)?) else {
        anyhow::bail!("artifact for another site was accepted");
    };
    assert!(error.to_string().contains("artifact site does not match"));
    Ok(())
}
