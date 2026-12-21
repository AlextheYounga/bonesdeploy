use std::fs;
use std::os::unix::fs::PermissionsExt;

use anyhow::Result;
use bonesdeploy::assets::frameworks::{FrameworkPackage, framework_names};
use bonesdeploy_core::paths;

// Materializes every built-in framework's deployment package into a clean directory and checks the shared functions
// file, additional framework assets, and executable Node dependency installer. This protects each supported framework
// from shipping an incomplete or non-executable scaffold that would fail only when a real project reaches deployment.
#[test]
fn every_framework_scaffolds_deployment_assets() -> Result<()> {
    for framework in framework_names() {
        let temp = tempfile::tempdir()?;
        FrameworkPackage::built_in(&framework)?.materialize(temp.path())?;
        let deployment = temp.path().join(paths::LOCAL_INFRA_DEPLOYMENT_DIR);
        assert!(deployment.join("functions.sh").is_file(), "{framework} is missing deployment functions");
        assert!(deployment.read_dir()?.count() > 1, "{framework} is missing framework deployment assets");
        assert_ne!(fs::metadata(deployment.join("build/01_install_node_deps.sh"))?.permissions().mode() & 0o111, 0);
    }
    Ok(())
}
