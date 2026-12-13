use std::cell::RefCell;
use std::fs;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::thread_local;

use anyhow::{Context, Result, bail};

use bonesdeploy_core::{config, paths};

pub mod atomic;
pub mod record;
pub mod releases;
pub mod store;

pub use atomic::atomic_write;
pub use record::{DeploymentPhase, DeploymentRecord, ProcessIdentity};
pub use releases::{
    current_release_dir, current_release_name, list_releases_sorted, point_symlink_atomically, release_dir, shared_dir,
};
pub use store::quarantine_candidates;

thread_local! {
    static SITES_ROOT_OVERRIDE: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// Overrides the state root for the current thread until the returned scope is dropped.
pub fn override_sites_root(root: PathBuf) -> ScopedSitesRoot {
    let prev = SITES_ROOT_OVERRIDE.with(|slot| slot.replace(Some(root)));
    ScopedSitesRoot(prev)
}

#[must_use = "the scope must be retained for the root override to remain active"]
pub struct ScopedSitesRoot(Option<PathBuf>);

impl Drop for ScopedSitesRoot {
    fn drop(&mut self) {
        let previous = self.0.take();
        SITES_ROOT_OVERRIDE.with(|slot| {
            slot.replace(previous);
        });
    }
}

pub fn resolved_sites_root() -> PathBuf {
    SITES_ROOT_OVERRIDE.with(|slot| slot.borrow().clone()).unwrap_or_else(paths::bonesremote_sites_root)
}

pub fn resolved_site_root(site: &str) -> PathBuf {
    resolved_sites_root().join(site)
}

pub fn recovery_dir(site: &str) -> PathBuf {
    resolved_site_root(site).join(paths::RECOVERY_DIR)
}

fn deployment_lock_path(site: &str) -> PathBuf {
    resolved_sites_root().join(format!(".{site}.{}", paths::DEPLOYMENT_LOCK_FILE))
}

pub struct DeploymentLock(File);

impl DeploymentLock {
    pub fn acquire(site: &str) -> Result<Self> {
        let path = deployment_lock_path(site);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create deployment state directory {}", parent.display()))?;
        }

        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(&path)
            .with_context(|| format!("Failed to open deployment lock {}", path.display()))?;
        match file.try_lock() {
            Ok(()) => Ok(Self(file)),
            Err(TryLockError::WouldBlock) => {
                bail!("A deployment is already running for {site}. Run 'bonesdeploy site releases' to inspect it.")
            }
            Err(TryLockError::Error(error)) => {
                Err(error).with_context(|| format!("Failed to lock deployment state for {site}"))
            }
        }
    }
}

impl Drop for DeploymentLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

/// Reads the centralized per-site state (migrating previous files on first read).
pub fn read_site_state(site: &str) -> Result<store::SiteState> {
    store::read_state(site)
}

pub fn read_active_deployment(site: &str) -> Result<Option<DeploymentRecord>> {
    Ok(store::read_state(site)?.active().cloned())
}

pub fn write_active_deployment(site: &str, deployment: &DeploymentRecord) -> Result<()> {
    let state = store::read_state(site)?;
    let state = state.archiving_committed_origin().with_active(Some(deployment.clone()));
    store::write_state(site, &state).with_context(|| format!("Failed to write active deployment state for {site}"))
}

pub fn clear_active_deployment(site: &str) -> Result<()> {
    let state = store::read_state(site)?;
    let state = state.archiving_committed_origin().with_active(None);
    store::write_state(site, &state).with_context(|| format!("Failed to clear active deployment state for {site}"))
}

/// Drops durable release origins whose release directory was pruned. Intentional
/// here rather than in the rollback query: losing an origin for a retained
/// release would make rollback fall back to sorted order.
pub fn retain_release_origins(site: &str, releases: &[String]) -> Result<()> {
    let state = store::read_state(site)?;
    let state = state.retaining_release_origins(releases);
    store::write_state(site, &state).with_context(|| format!("Failed to retain release origins for {site}"))
}

/// Returns the release that `release` actually replaced, preferring durable
/// deployment history and falling back to a still-present committed record for
/// state written before origins were archived. `None` means the origin is
/// unknown (for example, older state with no record).
pub fn durable_previous_release(site: &str, release: &str) -> Result<Option<String>> {
    let state = store::read_state(site)?;
    if let Some(previous) = state.previous_release(release) {
        return Ok(Some(previous.to_string()));
    }
    Ok(state
        .active()
        .filter(|active| active.release() == release)
        .and_then(|active| active.previous_release().map(str::to_string)))
}

/// Returns `Ok(name)` with the staged release present in the store, or an error
/// when no staging is recorded (mirrors the historical staged-release behavior).
pub fn read_staged_release(site: &str) -> Result<String> {
    match store::read_state(site)?.staged_release() {
        Some(release) if !release.is_empty() => Ok(release.to_string()),
        _ => bail!("Staged release state is empty: {}", store::state_path(site).display()),
    }
}

/// Returns the staged release name if one is recorded.
pub fn staged_release(site: &str) -> Result<Option<String>> {
    Ok(store::read_state(site)?.staged_release().map(str::to_string))
}

pub fn write_staged_release(site: &str, release: &str) -> Result<()> {
    let state = store::read_state(site)?;
    let state = state.with_staged_release(Some(release.to_string()));
    store::write_state(site, &state).with_context(|| format!("Failed to write staged release state for {site}"))
}

pub fn clear_staged_release(site: &str) -> Result<()> {
    let state = store::read_state(site)?;
    let state = state.with_staged_release(None);
    store::write_state(site, &state).with_context(|| format!("Failed to clear staged release state for {site}"))
}

pub fn remove_site_registration(site: &str) -> Result<()> {
    config::validate_site_name(site)?;
    let sites_root = resolved_sites_root();
    let site_root = resolved_site_root(site);
    if site_root.parent() != Some(sites_root.as_path()) {
        bail!("Refusing to remove site registration outside {}", sites_root.display());
    }
    let metadata = match fs::symlink_metadata(&site_root) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error).with_context(|| format!("Failed to inspect {}", site_root.display())),
    };
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        bail!("Refusing to recursively remove non-directory site registration {}", site_root.display());
    }
    // Keep backup recovery material outside registration: doctor enumerates
    // directories here as live sites. A sibling file is not a registered site.
    let passphrase = site_root.join(paths::BORG_PASSPHRASE_FILE);
    match fs::symlink_metadata(&passphrase) {
        Ok(metadata) if metadata.is_file() && !metadata.file_type().is_symlink() => {
            retain_backup_key(&passphrase, &sites_root.join(paths::retained_borg_passphrase_filename(site)))?;
        }
        Ok(_) => bail!("Refusing to remove site registration with an invalid backup passphrase file"),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(error).context("Failed to inspect retained backup passphrase file"),
    }
    fs::remove_dir_all(&site_root)
        .with_context(|| format!("Failed to remove site registration {}", site_root.display()))
}

fn retain_backup_key(source: &Path, destination: &Path) -> Result<()> {
    // Hard linking is atomic and never overwrites an older retained key. If the
    // filesystem cannot link it, fail before removing any registration data.
    match fs::hard_link(source, destination) {
        Ok(()) => {}
        Err(error) if error.kind() == ErrorKind::AlreadyExists => {
            let metadata = fs::symlink_metadata(destination)?;
            if !metadata.is_file() || fs::read(source)? != fs::read(destination)? {
                bail!("Retained backup key at {} differs; refusing to overwrite it", destination.display());
            }
        }
        Err(error) => return Err(error).context("Failed to retain the backup key before removing registration"),
    }
    fs::set_permissions(destination, fs::Permissions::from_mode(0o600))?;
    File::open(destination)?.sync_all()?;
    let parent = destination.parent().context("Retained backup key has no parent")?;
    File::open(parent)?.sync_all().context("Failed to sync retained backup key directory")
}
