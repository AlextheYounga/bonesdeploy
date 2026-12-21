use std::fs;
use std::io::Cursor;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

use anyhow::{Result, bail};
use bonesdeploy_core::artifact::{ArtifactManifest, read_manifest, write_manifest};
use flate2::Compression;
use flate2::write::GzEncoder;
use sha2::{Digest, Sha256};
use tempfile::tempdir;

use bonesremote::release::lifecycle::artifact::{MAX_ARTIFACT_PATH_BYTES, receive_payload};

const SITE: &str = "demo";
const REVISION: &str = "0123456789abcdef0123456789abcdef01234567";

fn archive(entries: &[(&str, &[u8])]) -> Result<Vec<u8>> {
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    let mut tar = tar::Builder::new(&mut gzip);
    for (path, contents) in entries {
        let mut header = tar::Header::new_gnu();
        header.set_size(contents.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        tar.append_data(&mut header, path, *contents)?;
    }
    tar.finish()?;
    drop(tar);
    Ok(gzip.finish()?)
}

fn framed(payload: &[u8]) -> Result<Vec<u8>> {
    let digest = format!("{:x}", Sha256::digest(payload));
    let manifest = ArtifactManifest::new(SITE.into(), REVISION.into(), payload.len() as u64, &digest);
    framed_manifest(&manifest, payload)
}

fn framed_manifest(manifest: &ArtifactManifest, payload: &[u8]) -> Result<Vec<u8>> {
    let mut frame = Vec::new();
    write_manifest(&mut frame, manifest)?;
    frame.extend_from_slice(payload);
    Ok(frame)
}

/// Exercises the production receipt path: the deployment request reads the
/// manifest and `receive_payload` authenticates the stream before extraction.
fn receive_frame(input: &mut Cursor<Vec<u8>>, site: &str, context: &Path) -> Result<()> {
    let manifest = read_manifest(input)?;
    receive_payload(input, &manifest, site, context)
}

fn special_archive(entry_type: tar::EntryType, path: &str, link: Option<&str>) -> Result<Vec<u8>> {
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    let mut tar = tar::Builder::new(&mut gzip);
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(entry_type);
    header.set_size(0);
    header.set_mode(0o755);
    header.set_cksum();
    if let Some(link) = link {
        tar.append_link(&mut header, path, link)?;
    } else {
        tar.append_data(&mut header, path, Cursor::new([]))?;
    }
    tar.finish()?;
    drop(tar);
    Ok(gzip.finish()?)
}

// Verifies that a correctly framed artifact is authenticated against its manifest and extracted through the production receipt path without losing file contents or executable permissions. This protects deployments from silently receiving corrupted or incorrectly materialized executables; the assertions on the received bytes and mode establish both integrity and faithful extraction.
#[test]
fn receipt_materializes_regular_files_with_declared_digest() -> Result<()> {
    let context = tempdir()?;
    let mut frame = Cursor::new(framed(&archive(&[("bin/run", b"#!/bin/sh")])?)?);
    receive_frame(&mut frame, SITE, context.path())?;
    assert_eq!(fs::read(context.path().join("bin/run"))?, b"#!/bin/sh");
    assert_eq!(fs::metadata(context.path().join("bin/run"))?.permissions().mode() & 0o111, 0o111);
    Ok(())
}

// Ensures receipt rejects a payload whose bytes no longer match the manifest digest and rejects extra bytes after the declared frame. These checks prevent tampered or ambiguously framed uploads from being extracted; both malformed inputs must return errors through `receive_frame`.
#[test]
fn receipt_rejects_digest_mismatch_and_trailing_transport_data() -> Result<()> {
    let payload = archive(&[("file", b"contents")])?;
    let mut bad_digest = framed(&payload)?;
    if let Some(last) = bad_digest.last_mut() {
        *last ^= 1;
    } else {
        bail!("test artifact frame is empty");
    }
    assert!(receive_frame(&mut Cursor::new(bad_digest), SITE, tempdir()?.path()).is_err());

    let mut trailing = framed(&payload)?;
    trailing.push(0);
    assert!(receive_frame(&mut Cursor::new(trailing), SITE, tempdir()?.path()).is_err());
    Ok(())
}

// Verifies malformed manifest headers and payloads shortened from their declared length are rejected before extraction. This protects the receiver from accepting incomplete uploads as valid artifacts; the error assertions cover both transport framing and payload truncation.
#[test]
fn receipt_rejects_truncated_frames_and_payloads() -> Result<()> {
    assert!(receive_frame(&mut Cursor::new(vec![0, 0, 0]), SITE, tempdir()?.path()).is_err());
    let payload = archive(&[("file", b"contents")])?;
    let mut frame = framed(&payload)?;
    frame.pop();
    assert!(receive_frame(&mut Cursor::new(frame), SITE, tempdir()?.path()).is_err());
    Ok(())
}

// Ensures an artifact manifest addressed to another site cannot be received into the requested site's context, even when its digest and payload are otherwise valid. This prevents cross-site artifact substitution; the production receipt path must return an error for the mismatched site identity.
#[test]
fn receipt_rejects_wrong_site() -> Result<()> {
    let payload = archive(&[("file", b"contents")])?;
    let digest = format!("{:x}", Sha256::digest(&payload));
    let wrong_site = ArtifactManifest::new("other".into(), REVISION.into(), payload.len() as u64, &digest);
    assert!(receive_frame(&mut Cursor::new(framed_manifest(&wrong_site, &payload)?), SITE, tempdir()?.path()).is_err());
    Ok(())
}

// Verifies archive extraction refuses parent or absolute paths and duplicate entries rather than allowing writes outside the deployment context or ambiguous overwrites. These filesystem-safety guarantees protect the host and deterministic artifact contents; each malicious archive must fail through `receive_frame`.
#[test]
fn receipt_rejects_parent_paths_and_duplicate_paths() -> Result<()> {
    for path in ["../escape", "/escape"] {
        let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
        let mut tar = tar::Builder::new(&mut gzip);
        let mut header = tar::Header::new_gnu();
        header.as_mut_bytes()[..path.len()].copy_from_slice(path.as_bytes());
        header.set_size(0);
        header.set_mode(0o644);
        header.set_cksum();
        tar.append(&header, Cursor::new([]))?;
        tar.finish()?;
        drop(tar);
        assert!(receive_frame(&mut Cursor::new(framed(&gzip.finish()?)?), SITE, tempdir()?.path()).is_err());
    }
    let mut duplicate = Cursor::new(framed(&archive(&[("file", b"one"), ("file", b"two")])?)?);
    assert!(receive_frame(&mut duplicate, SITE, tempdir()?.path()).is_err());
    Ok(())
}

// Ensures receipt rejects file/directory path conflicts, symlinks escaping the extraction root, and unsupported hard-link or FIFO entries. These checks prevent archive entries from corrupting the destination layout or accessing special files outside the regular-file artifact model; every unsafe archive is required to fail.
#[test]
fn receipt_rejects_conflicts_unsafe_links_and_special_entries() -> Result<()> {
    let mut conflict = Cursor::new(framed(&archive(&[("file", b"one"), ("file/child", b"two")])?)?);
    assert!(receive_frame(&mut conflict, SITE, tempdir()?.path()).is_err());
    let unsafe_link = special_archive(tar::EntryType::Symlink, "link", Some("../escape"))?;
    assert!(receive_frame(&mut Cursor::new(framed(&unsafe_link)?), SITE, tempdir()?.path()).is_err());
    for entry_type in [tar::EntryType::Link, tar::EntryType::Fifo] {
        let payload = special_archive(entry_type, "special", Some("target"))?;
        assert!(receive_frame(&mut Cursor::new(framed(&payload)?), SITE, tempdir()?.path()).is_err());
    }
    Ok(())
}

// Verifies safe directory metadata survives receipt while symlink targets exceeding the artifact path limit are rejected. This protects both faithful permissions for private deployment directories and bounded, path-safe link handling; the mode assertion and error assertion cover those respective guarantees.
#[test]
fn receipt_preserves_directory_modes_and_limits_symlink_targets() -> Result<()> {
    let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
    let mut tar = tar::Builder::new(&mut gzip);
    let mut directory = tar::Header::new_gnu();
    directory.set_entry_type(tar::EntryType::Directory);
    directory.set_size(0);
    directory.set_mode(0o750);
    directory.set_cksum();
    tar.append_data(&mut directory, "private", Cursor::new([]))?;
    tar.finish()?;
    drop(tar);
    let payload = gzip.finish()?;
    let context = tempdir()?;
    receive_frame(&mut Cursor::new(framed(&payload)?), SITE, context.path())?;
    assert_eq!(fs::metadata(context.path().join("private"))?.permissions().mode() & 0o777, 0o750);
    let long_target = "x".repeat(MAX_ARTIFACT_PATH_BYTES + 1);
    let payload = special_archive(tar::EntryType::Symlink, "link", Some(&long_target))?;
    assert!(receive_frame(&mut Cursor::new(framed(&payload)?), SITE, tempdir()?.path()).is_err());
    Ok(())
}
