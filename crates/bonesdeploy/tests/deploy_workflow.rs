mod common;

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, ensure};
use bonesdeploy::infra::ssh::shell_quote;
use bonesdeploy_core::artifact::{ArtifactManifest, decode_manifest};
use bonesdeploy_core::paths;
use common::{TestEnv, set_ssh_user, ssh::SshFixture};
use flate2::read::GzDecoder;

// Configures deploy with a missing branch and an SSH fixture that records any remote command, config sync, or artifact
// upload. The packaging error together with absent log and output files establishes that source failure happens before
// all remote effects, protecting production from partial deployment when no exact commit can be packaged.
#[test]
fn deploy_package_failure_prevents_all_remote_effects() -> Result<()> {
    let env = TestEnv::new()?;
    let log = env.repo().join("remote-commands.log");
    let synced = env.repo().join("synced-config.ron");
    let uploaded = env.repo().join("uploaded-artifact");
    let fixture = SshFixture::start(&remote_script(&log, &synced, &uploaded))?;
    let init = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--branch",
        "missing",
        "--host",
        "127.0.0.1",
        "--port",
        &fixture.port.to_string(),
        "--template",
        "none",
    ])?;
    ensure!(init.status.success(), "init failed: {}", String::from_utf8_lossy(&init.stderr));
    set_ssh_user(&env.repo().join(paths::CONFIG_FILE), &current_username()?)?;

    let output = fixture.run(&env, &["deploy"])?;

    assert!(!output.status.success(), "a missing deploy branch must fail packaging");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("missing"), "missing branch error expected: {stderr}");
    assert!(
        !log.exists(),
        "package failure must not contact the remote host: {}",
        fs::read_to_string(&log).unwrap_or_default()
    );
    assert!(!synced.exists(), "package failure must not synchronize the control plane");
    assert!(!uploaded.exists(), "package failure must not upload an artifact");
    Ok(())
}

// Runs a successful CLI deploy against the SSH fixture after committing a known application revision. The remote command
// order, sanitized synced config, and decoded upload manifest/archive establish that production secrets are checked
// before config sync and deployment, local secrets stay local, and the server receives exactly the committed artifact
// without .env or project config. This protects release reproducibility and the boundary between local credentials and
// the remote control plane.
#[test]
fn successful_deploy_uploads_packaged_commit_after_remote_preflight() -> Result<()> {
    let env = TestEnv::new()?;
    let log = env.repo().join("remote-commands.log");
    let synced = env.repo().join("synced-config.ron");
    let uploaded = env.repo().join("uploaded-artifact");
    let fixture = SshFixture::start(&remote_script(&log, &synced, &uploaded))?;
    let init = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--branch",
        "master",
        "--host",
        "127.0.0.1",
        "--port",
        &fixture.port.to_string(),
        "--template",
        "none",
    ])?;
    ensure!(init.status.success(), "init failed: {}", String::from_utf8_lossy(&init.stderr));
    set_ssh_user(&env.repo().join(paths::CONFIG_FILE), &current_username()?)?;
    fs::write(env.repo().join("application.txt"), "committed application release")?;
    run_git(env.repo(), ["add", "."])?;
    run_git(env.repo(), ["commit", "-m", "release"])?;
    let revision = git_output(env.repo(), ["rev-parse", "HEAD"])?;

    let output = fixture.run(&env, &["deploy"])?;

    ensure!(output.status.success(), "deploy failed: {}", String::from_utf8_lossy(&output.stderr));
    assert!(String::from_utf8_lossy(&output.stdout).contains("Deployment complete."));

    let commands = fs::read_to_string(&log)?;
    let lines = commands.lines().collect::<Vec<_>>();
    let secret_index = lines
        .iter()
        .position(|line| line.contains("test -f") && line.contains("shared/.env"))
        .context("deploy did not check production secrets")?;
    let sync_index = lines
        .iter()
        .position(|line| line.contains("bonesremote config sync") && line.contains("atlas"))
        .with_context(|| format!("deploy did not synchronize the control plane:\n{commands}"))?;
    let deploy_index = lines
        .iter()
        .position(|line| line.contains("bonesremote deploy") && line.contains("atlas"))
        .with_context(|| format!("deploy did not upload the artifact:\n{commands}"))?;
    assert!(secret_index < sync_index && sync_index < deploy_index, "unexpected remote order:\n{commands}");

    let synced_config = fs::read_to_string(&synced)?;
    assert!(synced_config.contains("project_name: \"atlas\""), "unexpected control plane: {synced_config}");
    assert!(!synced_config.contains("BONES_BORG_PASSPHRASE"), "local secrets must not enter the control plane");

    let upload = fs::read(&uploaded)?;
    let (manifest, artifact) = split_upload(&upload)?;
    assert_eq!(manifest.site, "atlas");
    assert_eq!(manifest.revision, revision);
    assert_eq!(manifest.artifact_length, artifact.len() as u64);
    let files = archive_files(artifact)?;
    assert_eq!(files.get("application.txt").map(String::as_str), Some("committed application release"));
    assert!(!files.contains_key(paths::DOT_ENV), "artifact must exclude local .env");
    assert!(!files.contains_key(paths::CONFIG_FILE), "artifact must exclude project config");
    Ok(())
}

fn remote_script(log: &Path, synced: &Path, uploaded: &Path) -> String {
    format!(
        r#"#!/bin/sh
printf '%s\n' "$SSH_ORIGINAL_COMMAND" >> {log}
case "$SSH_ORIGINAL_COMMAND" in
  *"test -f"*) printf present ;;
  *"bonesremote config sync"*) cat > {synced} ;;
  *"bonesremote deploy"*) cat > {uploaded} ;;
  *) exit 0 ;;
esac
"#,
        log = shell_quote(&log.display().to_string()),
        synced = shell_quote(&synced.display().to_string()),
        uploaded = shell_quote(&uploaded.display().to_string()),
    )
}

fn split_upload(upload: &[u8]) -> Result<(ArtifactManifest, &[u8])> {
    ensure!(upload.len() >= 4, "uploaded artifact is missing its manifest frame");
    let manifest_length = u32::from_be_bytes(upload[..4].try_into()?) as usize;
    let frame_end = 4 + manifest_length;
    ensure!(frame_end <= upload.len(), "uploaded artifact manifest frame is truncated");
    let manifest = decode_manifest(&upload[..frame_end])?;
    Ok((manifest, &upload[frame_end..]))
}

fn archive_files(artifact: &[u8]) -> Result<BTreeMap<String, String>> {
    let mut files = BTreeMap::new();
    let mut archive = tar::Archive::new(GzDecoder::new(artifact));
    for entry in archive.entries()? {
        let mut entry = entry?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path()?.into_owned();
        let mut content = String::new();
        entry.read_to_string(&mut content)?;
        files.insert(path.display().to_string(), content);
    }
    Ok(files)
}

fn current_username() -> Result<String> {
    Ok(String::from_utf8(Command::new("id").arg("-un").output()?.stdout)?.trim().to_owned())
}

fn run_git<const N: usize>(repository: &Path, arguments: [&str; N]) -> Result<()> {
    let status = Command::new("git")
        .arg("-C")
        .arg(repository)
        .args(["-c", "user.name=BonesDeploy", "-c", "user.email=bonesdeploy@local", "-c", "commit.gpgsign=false"])
        .args(arguments)
        .status()
        .context("failed to run git")?;
    ensure!(status.success(), "git command failed with status {status}");
    Ok(())
}

fn git_output<const N: usize>(repository: &Path, arguments: [&str; N]) -> Result<String> {
    let output = Command::new("git").arg("-C").arg(repository).args(arguments).output()?;
    ensure!(output.status.success(), "git command failed");
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}
