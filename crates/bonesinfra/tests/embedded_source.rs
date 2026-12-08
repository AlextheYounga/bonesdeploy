use bonesdeploy_core::{names, paths};

use bonesinfra::embedded_template_paths;

#[test]
fn template_inventory_contains_shared_runtime_assets() {
    let paths = embedded_template_paths().collect::<Vec<_>>();
    assert!(paths.iter().any(|path| path == names::INDEX_TEMPLATE));
    assert!(paths.iter().any(|path| path == paths::TEMPLATE_NGINX_STATIC_SITE));
    assert!(paths.iter().any(|path| path == paths::TEMPLATE_SYSTEMD_PROJECT));
    assert!(!paths.iter().any(|path| path.starts_with("frameworks/")));
    assert!(!paths.iter().any(|path| path.starts_with("tests/") || path.contains("__pycache__")));
}
