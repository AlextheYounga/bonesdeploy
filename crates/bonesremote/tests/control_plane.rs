use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use anyhow::Result;
use bonesdeploy_core::config::{self, Bones, RuntimeBackend};
use bonesdeploy_core::paths;
use bonesremote::control_plane::{load, override_control_plane_root, snapshot_path, store};

fn config_ron(site: &str) -> Result<String> {
    config::to_ron(&Bones::for_site(site))
}

// Control-plane snapshots are privileged deployment inputs, so replacement must leave a single complete snapshot with the intended permissions rather than temporary or backup artifacts. Storing a second configuration checks that `load` sees only the new backend, exactly one directory entry remains after replacement, and the directory/file modes are 0750/0644. This protects the snapshot replacement contract against leftover files, stale configuration, and unsafe permissions.
#[test]
fn storing_replaces_the_snapshot_atomically_with_restricted_permissions() -> Result<()> {
    let root = tempfile::tempdir()?;
    let _scope = override_control_plane_root(root.path().to_path_buf());
    store("atlas", &config_ron("atlas")?)?;

    let mut docker = Bones::for_site("atlas");
    docker.runtime.backend = RuntimeBackend::Docker;
    store("atlas", &config::to_ron(&docker)?)?;

    assert_eq!(load("atlas")?.runtime.backend, RuntimeBackend::Docker);
    assert_eq!(fs::read_dir(root.path().join("atlas"))?.count(), 1);

    let snapshot = snapshot_path("atlas");
    let directory = snapshot.parent().ok_or_else(|| anyhow::anyhow!("snapshot has no parent"))?;
    assert_eq!(fs::metadata(directory)?.permissions().mode() & 0o777, 0o750);
    assert_eq!(fs::metadata(snapshot)?.permissions().mode() & 0o777, 0o644);
    Ok(())
}

// Storing configuration under the wrong site would let one project's settings control another project's derived paths and services. `store("atlas", ...)` must reject a snapshot whose project name is `other`, report the expected site, and leave no Atlas snapshot behind. These checks establish that validation happens before filesystem publication and protect site isolation.
#[test]
fn storing_configuration_for_another_project_is_refused() -> Result<()> {
    let root = tempfile::tempdir()?;
    let _scope = override_control_plane_root(root.path().to_path_buf());

    let Err(error) = store("atlas", &config_ron("other")?) else {
        anyhow::bail!("configuration for another project was accepted");
    };
    assert!(format!("{error:#}").contains("expected `atlas`"), "{error:#}");
    assert!(!snapshot_path("atlas").exists());
    Ok(())
}

// Root-driven configuration synchronization must reconcile older site directories with the privileged control-plane permission contract. Starting with a group-writable 0770 directory, the test verifies that `store` repairs it to 0750 while still publishing a loadable Atlas configuration. This protects against insecure permissions persisting across reprovisioning or synchronization without preventing a valid sync.
#[test]
fn storing_repairs_a_group_writable_control_plane_directory() -> Result<()> {
    let root = tempfile::tempdir()?;
    let _scope = override_control_plane_root(root.path().to_path_buf());
    let directory = root.path().join("atlas");
    fs::create_dir_all(&directory)?;
    fs::set_permissions(&directory, fs::Permissions::from_mode(0o770))?;

    store("atlas", &config_ron("atlas")?)?;

    assert_eq!(fs::metadata(&directory)?.permissions().mode() & 0o777, 0o750);
    assert_eq!(load("atlas")?.project_name, "atlas");
    Ok(())
}

// A symlinked site directory could redirect privileged configuration writes outside the control-plane root. The test requires `store` to reject that path with a real-directory error and verifies that no configuration appears in the symlink target. This protects the host filesystem from cross-boundary writes during synchronization.
#[test]
fn storing_refuses_a_symlinked_control_plane_directory() -> Result<()> {
    let root = tempfile::tempdir()?;
    let _scope = override_control_plane_root(root.path().to_path_buf());
    let outside = root.path().join("outside");
    fs::create_dir_all(&outside)?;
    symlink(&outside, root.path().join("atlas"))?;

    let Err(error) = store("atlas", &config_ron("atlas")?) else {
        anyhow::bail!("a symlinked control-plane directory was accepted");
    };
    assert!(format!("{error:#}").contains("must be a real directory"), "{error:#}");
    assert!(!outside.join(paths::CONTROL_PLANE_CONFIG_FILE).exists());
    Ok(())
}

// Privileged entries beside a snapshot must not remain writable by the runtime group, because a compromised runtime could otherwise alter configuration that root later trusts. With a group-writable nginx configuration present, `store` must fail with the permission error and must not create a snapshot. The assertions protect the control plane from publishing new trusted state alongside mutable privileged files.
#[test]
fn storing_refuses_a_group_writable_privileged_entry() -> Result<()> {
    let root = tempfile::tempdir()?;
    let _scope = override_control_plane_root(root.path().to_path_buf());
    let directory = root.path().join("atlas");
    fs::create_dir_all(&directory)?;
    let nginx = directory.join(paths::NGINX_CONF);
    fs::write(&nginx, "worker_processes 1;")?;
    fs::set_permissions(&nginx, fs::Permissions::from_mode(0o660))?;

    let Err(error) = store("atlas", &config_ron("atlas")?) else {
        anyhow::bail!("privileged configuration writable by the runtime group was accepted");
    };
    assert!(format!("{error:#}").contains("writable by its group or other"), "{error:#}");
    assert!(!snapshot_path("atlas").exists());
    Ok(())
}

// A missing current snapshot with only a legacy previous snapshot indicates an unsynchronized site, not a valid empty configuration. `load` must explain that the previous snapshot is still in use and direct the operator to `bonesdeploy site doctor` without suggesting a root-only remedy; after `store`, the legacy file must disappear and the new configuration must load. This protects operators from silently deploying with stale or absent control-plane state while verifying synchronization completes the migration.
#[test]
fn previous_snapshot_is_reported_until_configuration_is_synchronized() -> Result<()> {
    let root = tempfile::tempdir()?;
    let _scope = override_control_plane_root(root.path().to_path_buf());
    let previous = snapshot_path("atlas").with_file_name(paths::CONTROL_PLANE_PREVIOUS_SNAPSHOT);
    fs::create_dir_all(previous.parent().ok_or_else(|| anyhow::anyhow!("snapshot has no parent"))?)?;
    fs::write(&previous, "{}")?;

    let Err(error) = load("atlas") else {
        anyhow::bail!("previous snapshot was loaded");
    };
    let message = error.to_string();
    assert!(message.contains("site 'atlas' still uses the previous control-plane snapshot"), "{message}");
    assert!(message.contains("bonesdeploy site doctor"), "{message}");
    assert!(!message.contains("as root"), "{message}");

    store("atlas", &config_ron("atlas")?)?;
    assert!(!previous.exists());
    assert_eq!(load("atlas")?.project_name, "atlas");
    Ok(())
}
