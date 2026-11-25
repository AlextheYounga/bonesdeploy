use std::fs::{self, File, OpenOptions, Permissions};
use std::io::Write;
use std::path::Path;
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

use anyhow::{Context, Result};

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

pub(super) fn atomic_write(path: &Path, content: &[u8]) -> Result<()> {
    let dir = path.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let name = path.file_name().and_then(|name| name.to_str()).unwrap_or("config");
    let temp = dir.join(format!(".{name}.bones-{}-{}", process::id(), TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)));
    let result = (|| {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        let mut file =
            options.open(&temp).with_context(|| format!("Failed to create temporary file {}", temp.display()))?;
        if let Ok(metadata) = fs::metadata(path) {
            preserve_mode(&file, &metadata.permissions());
        }
        file.write_all(content).with_context(|| format!("Failed to write temporary file for {}", path.display()))?;
        file.sync_all().with_context(|| format!("Failed to sync temporary file for {}", path.display()))?;
        fs::rename(&temp, path).with_context(|| format!("Failed to replace {}", path.display()))?;
        File::open(dir)
            .with_context(|| format!("Failed to open directory {}", dir.display()))?
            .sync_all()
            .with_context(|| format!("Failed to sync directory {}", dir.display()))?;
        Ok::<(), anyhow::Error>(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result.with_context(|| format!("Failed to atomically write {}", path.display()))
}

#[cfg(unix)]
fn preserve_mode(file: &File, permissions: &Permissions) {
    use std::os::unix::fs::PermissionsExt;
    let _ = file.set_permissions(Permissions::from_mode(permissions.mode()));
}

#[cfg(not(unix))]
fn preserve_mode(_file: &File, _permissions: &Permissions) {}
