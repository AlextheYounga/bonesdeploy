use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use anyhow::{Context, Result};
use bonesdeploy::assets::kit::kit_asset;

#[test]
fn node_installer_adds_libatomic_for_node_25_but_not_node_24() -> Result<()> {
    for (version, needs_atomic) in [("24.19.0", false), ("25.9.0", true)] {
        let project = tempfile::tempdir()?;
        let deployment = project.path().join("deployment");
        let cache = project.path().join("cache");
        let node_bin = cache.join(format!("mise/data/installs/node/{version}/bin"));
        let fake_bin = project.path().join("bin");
        fs::create_dir_all(&deployment)?;
        fs::create_dir_all(&node_bin)?;
        fs::create_dir_all(&fake_bin)?;
        for asset in ["functions.sh", "mise.sh"] {
            fs::write(
                deployment.join(asset),
                kit_asset(&format!("deployment/{asset}")).context("missing deployment helper")?,
            )?;
        }
        for (path, content) in [
            (node_bin.join("node"), format!("#!/bin/sh\necho v{version}\n")),
            (node_bin.join("npm"), "#!/bin/sh\necho npm\n".to_owned()),
            (fake_bin.join("apt-get"), "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"$APT_LOG\"\n".to_owned()),
        ] {
            fs::write(&path, content)?;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
        }
        let log = project.path().join("apt.log");
        let output = Command::new("bash")
            .arg("-c")
            .arg("source \"$FUNCTIONS_FILE\"; install_node_dependencies")
            .current_dir(project.path())
            .env("FUNCTIONS_FILE", deployment.join("functions.sh"))
            .env("BUILD_CACHE_DIR", cache)
            .env("NODE_VERSION", version)
            .env("BONES_BUILD_COREPACK", "false")
            .env("APT_LOG", &log)
            .env("PATH", format!("{}:/usr/bin:/bin", fake_bin.display()))
            .output()?;
        assert!(output.status.success(), "{version}: {}", String::from_utf8_lossy(&output.stderr));
        assert_eq!(log.exists(), needs_atomic, "{version}: unexpected apt installation");
        if needs_atomic {
            assert!(fs::read_to_string(log)?.contains("install -y --no-install-recommends libatomic1"));
        }
    }
    Ok(())
}

#[test]
fn ruby_toolchain_keeps_the_managed_mise_binary_reachable_for_gem_hooks() -> Result<()> {
    let project = tempfile::tempdir()?;
    let deployment = project.path().join("deployment");
    let cache = project.path().join("cache");
    let ruby_bin = cache.join("mise/data/installs/ruby/3.3.8/bin");
    let mise_bin = cache.join("mise/bin");
    fs::create_dir_all(&deployment)?;
    fs::create_dir_all(&ruby_bin)?;
    fs::create_dir_all(&mise_bin)?;
    for asset in ["functions.sh", "mise.sh"] {
        fs::write(
            deployment.join(asset),
            kit_asset(&format!("deployment/{asset}")).context("missing deployment helper")?,
        )?;
    }
    for (path, content) in [
        (ruby_bin.join("ruby"), "#!/bin/sh\necho 3.3.8\n".to_owned()),
        (mise_bin.join("mise"), "#!/bin/sh\nexit 0\n".to_owned()),
    ] {
        fs::write(&path, content)?;
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
    }
    let output = Command::new("bash")
        .arg("-c")
        .arg(
            "source \"$FUNCTIONS_FILE\"; ruby_enable_toolchain; command -v mise; printf '%s\\n' \"$MISE_INSTALLS_DIR\"",
        )
        .current_dir(project.path())
        .env("FUNCTIONS_FILE", deployment.join("functions.sh"))
        .env("BUILD_CACHE_DIR", &cache)
        .env("RUBY_VERSION", "3.3.8")
        .env("PATH", "/usr/bin:/bin")
        .output()?;
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let stdout = String::from_utf8(output.stdout)?;
    let mut lines = stdout.lines().filter(|line| !line.starts_with("[bonesdeploy]"));
    assert_eq!(lines.next(), Some(mise_bin.join("mise").to_string_lossy().as_ref()));
    assert_eq!(lines.next(), Some(cache.join("mise/data/installs").to_string_lossy().as_ref()));
    Ok(())
}
