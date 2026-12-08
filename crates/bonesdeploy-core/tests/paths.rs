//! Path derivation for the `bonesdeploy-core` library.

use bonesdeploy_core::paths;

#[test]
fn site_target_name_is_exactly_project_derived() {
    assert_eq!(paths::site_target_name("nexttest"), "nexttest.target");
    assert_ne!(paths::site_target_name("shop"), "shop-admin.target");
}

#[test]
fn nginx_and_cloudflared_site_config_names_are_project_derived() {
    assert_eq!(paths::nginx_site_config_name("shop"), "shop.conf");
    assert_eq!(paths::cloudflared_site_config_name("shop"), "bonesdeploy-cloudflared-shop.conf");
}

#[test]
fn legacy_project_files_keep_their_rejected_layout_names() {
    assert_eq!(
        (paths::LEGACY_PROJECT_CONFIG_FILE, paths::LEGACY_PROJECT_CONFIG_JSON, paths::LEGACY_BUILD_ENV_FILE),
        ("config.ron", "bonesdeploy.json", ".env.build")
    );
}
