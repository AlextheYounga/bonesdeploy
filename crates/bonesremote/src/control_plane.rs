use std::cell::RefCell;
use std::fs::{self, File};
use std::io::{ErrorKind, Read, Write, stdin};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process;

use anyhow::{Context, Result, bail};
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::{config, paths};

use crate::release::SiteMutation;

use std::thread_local;

/// Snapshot filename used before the control plane stored `config.ron`.
const PREVIOUS_SNAPSHOT_FILE: &str = "bones.json";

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
    resolved_conf_root().join(site).join(paths::CONFIG_FILE)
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
    let path = snapshot_path(site);
    let parent = path.parent().context("Control-plane snapshot has no parent directory")?;
    fs::create_dir_all(parent)
        .with_context(|| format!("Failed to create control-plane directory {}", parent.display()))?;
    // 0750 matches the provisioned /srv/conf/<site> mode (root, runtime group).
    fs::set_permissions(parent, fs::Permissions::from_mode(0o750))
        .with_context(|| format!("Failed to set control-plane directory permissions {}", parent.display()))?;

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
    File::open(parent)
        .and_then(|dir| dir.sync_all())
        .with_context(|| format!("Failed to sync {}", parent.display()))?;
    remove_previous_snapshot(site)?;
    Ok(())
}

pub fn load(site: &str) -> Result<Bones> {
    config::validate_site_name(site)?;
    let path = snapshot_path(site);
    let content = match fs::read_to_string(&path) {
        Ok(content) => content,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            if path.with_file_name(PREVIOUS_SNAPSHOT_FILE).is_file() {
                bail!(
                    "Previous control-plane snapshot is unsupported — run bonesdeploy site doctor locally or redeploy to synchronize {}",
                    paths::CONFIG_FILE
                );
            }
            bail!(
                "Site configuration synchronized copy missing {} — run bonesdeploy site doctor locally or redeploy to synchronize",
                path.display()
            )
        }
        Err(error) => return Err(error).with_context(|| format!("Failed to read {}", path.display())),
    };
    parse_snapshot(site, &content).with_context(|| format!("Failed to parse {}", path.display()))
}

fn remove_previous_snapshot(site: &str) -> Result<()> {
    let previous = resolved_conf_root().join(site).join(PREVIOUS_SNAPSHOT_FILE);
    match fs::remove_file(&previous) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error)
            .with_context(|| format!("Failed to remove previous control-plane snapshot {}", previous.display())),
    }
}
