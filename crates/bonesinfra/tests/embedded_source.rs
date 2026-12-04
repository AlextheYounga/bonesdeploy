use bonesdeploy_core::names;

use bonesinfra::embedded_template_paths;

#[test]
fn template_inventory_contains_shared_runtime_assets() {
    let paths = embedded_template_paths().collect::<Vec<_>>();
    assert!(paths.iter().any(|path| path == names::INDEX_TEMPLATE));
    assert!(paths.iter().any(|path| path == "shared/nginx/static-site-nginx.conf.j2"));
    assert!(paths.iter().any(|path| path == "shared/systemd/project.service.j2"));
    assert!(!paths.iter().any(|path| path.starts_with("frameworks/")));
    assert!(!paths.iter().any(|path| path.starts_with("tests/") || path.contains("__pycache__")));
}
