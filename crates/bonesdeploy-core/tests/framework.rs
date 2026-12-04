use anyhow::Context;
use anyhow::Result;
use bonesdeploy_core::framework::{Framework, assets};

#[test]
fn parses_every_builtin_framework_definition() -> Result<()> {
    for path in assets::paths().into_iter().filter(|path| path.ends_with("/infra/framework/framework.ron")) {
        let source = String::from_utf8(assets::get(&path).context("embedded definition disappeared")?.into_owned())?;
        Framework::from_ron(&source).map_err(|error| anyhow::anyhow!("{path}: {error:#}"))?;
    }
    Ok(())
}

#[test]
fn rejects_unsafe_framework_paths() {
    let source = r#"
Framework(
    schema: 1,
    id: "unsafe",
    name: "Unsafe",
    permissions: [Directory(path: "../outside", mode: 750, recursive: false)],
    variants: [(web_root: "public", web: Static)],
)
"#;

    let error = Framework::from_ron(source).expect_err("unsafe path must be rejected");
    assert!(error.to_string().contains("permission path must be a non-empty relative path"));
}

#[test]
fn rejects_service_configuration_injection() {
    let source = r#"
Framework(
    schema: 1,
    id: "unsafe",
    name: "Unsafe",
    variants: [(
        web_root: "public",
        web: Proxy(service: "app", template: None),
        services: [(
            name: "app",
            label: "safe\nExecStart=/bin/sh",
            command: (executable: "/usr/bin/node"),
            listener: Unix(name: "app.sock"),
            writable_paths: ["/etc"],
        )],
    )],
)
"#;

    let error = Framework::from_ron(source).expect_err("service configuration injection must be rejected");
    assert!(error.to_string().contains("label may not contain control characters"));
}

#[test]
fn rejects_runtime_installers_on_static_variants_instead_of_ignoring_them() {
    let source = r#"
Framework(
    schema: 1,
    id: "static-app",
    name: "Static app",
    variants: [(
        web_root: "public",
        install: [Python],
        web: Static,
    )],
)
"#;

    let error = Framework::from_ron(source).expect_err("unsupported static installer must be rejected");
    assert!(error.to_string().contains("static variants may not declare"));
}
