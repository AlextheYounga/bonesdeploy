mod common;

use std::fs;
use std::os::unix::fs::symlink;

use anyhow::Result;

// Import must validate the supplied archive before reading project configuration or contacting SSH. A missing file therefore reports the archive-open failure rather than a configuration error, establishing an early, safe failure that avoids misleading setup work and remote access for invalid input.
#[test]
fn missing_archive_fails_before_project_configuration_or_ssh() -> Result<()> {
    let env = common::TestEnv::new()?;

    let output = env.run(&["site", "import", "missing.zip", "--yes"])?;

    assert!(!output.status.success());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Failed to open archive"), "unexpected error: {stderr}");
    assert!(!stderr.contains("project configuration"), "archive validation must happen first: {stderr}");
    Ok(())
}

// For a readable archive, import must report its actual size before progressing to project configuration and any SSH operation. The 12-byte output followed by the expected missing-configuration failure verifies that local archive inspection occurs first and gives operators accurate input feedback without requiring a configured project.
#[test]
fn valid_archive_reports_its_size_before_project_configuration_or_ssh() -> Result<()> {
    let env = common::TestEnv::new()?;
    fs::write(env.repo().join("archive.zip"), b"archive data")?;

    let output = env.run(&["site", "import", "archive.zip", "--yes"])?;

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Archive size: 12 bytes."));
    assert!(String::from_utf8_lossy(&output.stderr).contains("Failed to load the project configuration"));
    Ok(())
}

// Import must accept only regular archive files, rejecting directories and symlinks before configuration or network access. The directory-specific error and symlink open failure establish that path-type validation prevents ambiguous or unintended file sources from reaching the import pipeline.
#[test]
fn directory_and_symlink_archives_are_rejected_before_ssh() -> Result<()> {
    let env = common::TestEnv::new()?;
    fs::create_dir(env.repo().join("archive.zip"))?;

    let output = env.run(&["site", "import", "archive.zip", "--yes"])?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("not a regular file"));

    fs::remove_dir(env.repo().join("archive.zip"))?;
    fs::write(env.repo().join("actual.zip"), b"not read because project configuration is absent")?;
    symlink("actual.zip", env.repo().join("archive.zip"))?;

    let output = env.run(&["site", "import", "archive.zip", "--yes"])?;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("Failed to open archive"));
    Ok(())
}
