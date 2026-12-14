use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write, stdin};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process;

use anyhow::{Context, Result, bail};
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::{config, paths};
use rustix::fs::{Gid, Mode, OFlags, Uid, fchmod, fchown, fstat, open};

use crate::release::SiteMutation;

use std::thread_local;

const CONTROL_PLANE_ROOT_MODE: u32 = 0o755;
const CONTROL_PLANE_SITE_MODE: u32 = 0o750;
const GROUP_OR_OTHER_WRITE: u32 = 0o022;

thread_local! {
    static CONF_ROOT_OVERRIDE: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

pub fn override_control_plane_root(root: PathBuf) -> ScopedConfRoot {
    ScopedConfRoot(CONF_ROOT_OVERRIDE.with(|slot| slot.replace(Some(root))))
}

#[must_use = "the scope must be retained for the root override to remain active"]
pub struct ScopedConfRoot(Option<PathBuf>);

impl Drop for ScopedConfRoot {
    fn drop(&mut self) {
        CONF_ROOT_OVERRIDE.with(|slot| {
            slot.replace(self.0.take());
        });
    }
}

fn resolved_conf_root() -> PathBuf {
    CONF_ROOT_OVERRIDE
        .with(|slot| slot.borrow().clone())
        .unwrap_or_else(|| PathBuf::from(paths::DEFAULT_CONF_ROOT_PARENT))
}

pub fn read_stdin_config() -> Result<String> {
    let mut input = String::new();
    stdin().read_to_string(&mut input).context("Failed to read deployment configuration from stdin")?;
    Ok(input)
}

#[expect(clippy::panic, reason = "the required PathBuf API cannot return site validation errors")]
pub fn snapshot_path(site: &str) -> PathBuf {
    if let Err(error) = config::validate_site_name(site) {
        panic!("invalid site name for snapshot path: {error}");
    }
    resolved_conf_root().join(site).join(paths::CONTROL_PLANE_CONFIG_FILE)
}

/// Parses a synchronized snapshot, refusing configuration for another site so
/// derived paths and service names can never cross site boundaries.
fn parse_snapshot(site: &str, content: &str) -> Result<Bones> {
    let parsed = config::parse_project(content)?;
    if parsed.project_name != site {
        bail!("Synchronized config.ron belongs to project `{}`; expected `{site}`", parsed.project_name);
    }
    Ok(parsed)
}

/// Synchronizes a site's deployment configuration while excluding concurrent
/// mutations and refusing to replace the snapshot of an interrupted release.
/// Callers must authorize the operation before invoking this function.
pub fn sync(site: &str, content: &str) -> Result<()> {
    let mutation = SiteMutation::acquire(site)?;
    mutation.ensure_idle()?;
    store(site, content)
}

pub fn store(site: &str, content: &str) -> Result<()> {
    config::validate_site_name(site)?;
    parse_snapshot(site, content).context("Refusing to store invalid control-plane configuration")?;
    let parent = secure_control_plane_parent(site)?;
    let path = parent.join(paths::CONTROL_PLANE_CONFIG_FILE);

    let content = if content.ends_with('\n') { content.to_owned() } else { format!("{content}\n") };
    let temp = parent.join(format!(".config.ron.tmp-{}", process::id()));
    {
        let mut file = File::create(&temp).with_context(|| format!("Failed to create {}", temp.display()))?;
        file.write_all(content.as_bytes()).with_context(|| format!("Failed to write {}", temp.display()))?;
        file.flush().with_context(|| format!("Failed to flush {}", temp.display()))?;
        file.sync_all().with_context(|| format!("Failed to sync {}", temp.display()))?;
        fs::set_permissions(&temp, fs::Permissions::from_mode(0o644))
            .with_context(|| format!("Failed to set permissions on {}", temp.display()))?;
    }
    fs::rename(&temp, &path).with_context(|| format!("Failed to install {}", path.display()))?;
    File::open(&parent)
        .and_then(|dir| dir.sync_all())
        .with_context(|| format!("Failed to sync {}", parent.display()))?;
    remove_previous_snapshot(site)?;
    Ok(())
}

/// Reconciles an existing site with the root-owned configuration directory
/// contract before installing a new snapshot.
///
/// `config sync` runs as root, so it can repair a directory left runtime-owned
/// by an older provision while preserving the runtime group that nginx needs
/// to read the site configuration. Entries that the runtime can still modify
/// are refused instead of silently publishing privileged configuration next
/// to them; the maintenance subtree is the only intended mutable state.
fn secure_control_plane_parent(site: &str) -> Result<PathBuf> {
    let root = resolved_conf_root();
    secure_directory(&root, CONTROL_PLANE_ROOT_MODE, false)
        .with_context(|| format!("Failed to secure control-plane root {}", root.display()))?;

    let parent = root.join(site);
    secure_directory(&parent, CONTROL_PLANE_SITE_MODE, true)
        .with_context(|| format!("Failed to secure control-plane directory {}", parent.display()))?;
    ensure_privileged_entries(&parent, &parent.join(paths::CONF_MAINTENANCE_DIR))?;
    Ok(parent)
}

fn secure_directory(path: &Path, mode: u32, preserve_group: bool) -> Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.file_type().is_dir() => {
            bail!("Control-plane path {} must be a real directory", path.display());
        }
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {
            fs::create_dir_all(path)
                .with_context(|| format!("Failed to create control-plane directory {}", path.display()))?;
        }
        Err(error) => {
            return Err(error).with_context(|| format!("Failed to inspect {}", path.display()));
        }
    }

    let directory = open(path, OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())
        .with_context(|| format!("Failed to open control-plane directory {}", path.display()))?;
    if effective_uid() == 0 {
        let metadata = fstat(&directory).with_context(|| format!("Failed to inspect {}", path.display()))?;
        let group = if preserve_group { Gid::from_raw(metadata.st_gid) } else { Gid::ROOT };
        fchown(&directory, Some(Uid::ROOT), Some(group))
            .with_context(|| format!("Failed to set control-plane ownership for {}", path.display()))?;
    }
    fchmod(&directory, Mode::from(mode))
        .with_context(|| format!("Failed to set control-plane directory permissions {}", path.display()))
}

fn ensure_privileged_entries(directory: &Path, mutable: &Path) -> Result<()> {
    for entry in fs::read_dir(directory)
        .with_context(|| format!("Failed to read control-plane directory {}", directory.display()))?
    {
        let entry = entry.with_context(|| format!("Failed to enumerate {}", directory.display()))?;
        let path = entry.path();
        if path == mutable {
            continue;
        }
        let metadata = fs::symlink_metadata(&path).with_context(|| format!("Failed to inspect {}", path.display()))?;
        if !(metadata.file_type().is_file() || metadata.file_type().is_dir()) {
            bail!(
                "Privileged control-plane entry {} must be a regular file or directory; reprovision the site with `bonesdeploy site setup --yes` and reapply its runtime",
                path.display()
            );
        }
        if effective_uid() == 0 && metadata.uid() != 0 {
            bail!(
                "Privileged control-plane entry {} is not root-owned; reprovision the site with `bonesdeploy site setup --yes` and reapply its runtime",
                path.display()
            );
        }
        if metadata.mode() & GROUP_OR_OTHER_WRITE != 0 {
            bail!(
                "Privileged control-plane entry {} is writable by its group or other; reprovision the site with `bonesdeploy site setup --yes` and reapply its runtime",
                path.display()
            );
        }
    }
    Ok(())
}

fn effective_uid() -> u32 {
    // SAFETY: `geteuid` has no preconditions and only reads the process credential.
    unsafe { libc::geteuid() }
}

pub fn load(site: &str) -> Result<Bones> {
    config::validate_site_name(site)?;
    let path = snapshot_path(site);
    let content = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            if path.with_file_name(paths::CONTROL_PLANE_PREVIOUS_SNAPSHOT).is_file() {
                bail!(
                    "site '{site}' still uses the previous control-plane snapshot — run `bonesdeploy site doctor` from that project or redeploy it to synchronize {}",
                    paths::CONTROL_PLANE_CONFIG_FILE
                );
            }
            bail!(
                "site '{site}' has no synchronized configuration at {} — run `bonesdeploy site doctor` from that project or redeploy",
                path.display()
            )
        }
        Err(error) => return Err(error).with_context(|| format!("Failed to read {}", path.display())),
    };
    parse_snapshot(site, &content).with_context(|| format!("Failed to parse {}", path.display()))
}

fn remove_previous_snapshot(site: &str) -> Result<()> {
    let previous = resolved_conf_root().join(site).join(paths::CONTROL_PLANE_PREVIOUS_SNAPSHOT);
    match fs::remove_file(&previous) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error)
            .with_context(|| format!("Failed to remove previous control-plane snapshot {}", previous.display())),
    }
}
