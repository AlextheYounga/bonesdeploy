use std::fs;
use std::path::Path;
use std::sync::Arc;

use anyhow::Result;
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::framework::built_in;
use bonesdeploy_core::{names, paths};
use bonesinfra::provisioning::prepare_runtime;
use bonesinfra::{ProvisioningContext, ProvisioningRuntime, TemplateResolver};
use rustinfra::connectors::Connector;
use rustinfra::operations::{DeployRuntime, NullReporter};

mod common;

use common::{RecordingConnector, run_plan};

struct EmittedRuntime {
    context: ProvisioningContext,
    connector: Arc<RecordingConnector>,
}

async fn emit_runtime(framework: &str, is_static: Option<bool>, legacy_templates: bool) -> Result<EmittedRuntime> {
    let project = tempfile::tempdir()?;
    let mut config = Bones::for_site("atlas");
    config.host = "server.example.com".to_owned();
    config.runtime.template = framework.to_owned();
    config.framework = built_in::find(framework)?;
    if let Some(is_static) = is_static {
        config.runtime.extra.insert(names::IS_STATIC.to_owned(), serde_json::json!(is_static));
    }
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    if legacy_templates {
        write_legacy_templates(project.path())?;
    }
    let context = ProvisioningContext::from_bones(&config)?;
    let provisioning = ProvisioningRuntime::new(&context.server)?;
    let plan = prepare_runtime(&context, &provisioning, &TemplateResolver::new(project.path()))?;
    let connector = Arc::new(RecordingConnector::default());
    let selected: Arc<dyn Connector> = connector.clone();
    let runtime = DeployRuntime::new([(context.server.host.clone(), selected)].into_iter().collect())
        .with_reporter(Arc::new(NullReporter));
    run_plan(&plan, &runtime, provisioning.inventory()).await?;
    Ok(EmittedRuntime { context, connector })
}

fn write_legacy_templates(project_root: &Path) -> Result<()> {
    let templates = project_root.join(paths::LOCAL_INFRA_TEMPLATES_DIR);
    for (relative, contents) in [
        (
            paths::TEMPLATE_APPARMOR_APP,
            r#"#include <tunables/global>
profile test {
  #include <abstractions/base>
  {{ apparmor_network | default("network unix stream,") }}
}
"#,
        ),
        (
            paths::TEMPLATE_SYSTEMD_APP,
            "[Service]\nRestrictAddressFamilies={{ runtime_address_families | default(\"AF_UNIX\") }}\n",
        ),
    ] {
        let template = templates.join(relative);
        fs::create_dir_all(template.parent().ok_or_else(|| anyhow::anyhow!("missing template parent"))?)?;
        fs::write(template, contents)?;
    }
    Ok(())
}

fn uploaded(connector: &RecordingConnector, path: &str) -> Result<String> {
    let uploads = connector.uploads.lock().unwrap_or_else(|error| error.into_inner());
    let (_, contents) = uploads
        .iter()
        .find(|(destination, _)| destination == path)
        .ok_or_else(|| anyhow::anyhow!("{path} was not uploaded"))?;
    Ok(String::from_utf8(contents.clone())?)
}

// Native SvelteKit and Next runtimes must receive outbound IPv4/IPv6, DNS resolver access, and HTTP-capable network rules regardless of listener shape, without gaining Node addon execution. Their nginx policy must still differ by routing mode—IPv4-only for the probed Next ingress and Unix-only for SvelteKit—so the uploaded units and profiles verify both application connectivity and least-privilege ingress isolation.
#[tokio::test]
async fn native_app_policy_allows_ipv4_and_ipv6_dns_and_http_independent_of_listener() -> Result<()> {
    for (framework, service, is_static) in [("sveltekit", "sveltekit", None), ("next", "next", Some(false))] {
        let emitted = emit_runtime(framework, is_static, false).await?;
        let service_unit = uploaded(&emitted.connector, &emitted.context.paths.systemd_service(service))?;
        assert!(
            service_unit.contains("RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6"),
            "{framework} service did not allow outbound IPv4 and IPv6: {service_unit}"
        );

        let profile = uploaded(&emitted.connector, &emitted.context.paths.apparmor_profile(service))?;
        for rule in [
            "network unix stream,",
            "network inet stream,",
            "network inet dgram,",
            "network inet6 stream,",
            "network inet6 dgram,",
            "/run/resolvconf/resolv.conf r,",
            "/run/systemd/resolve/stub-resolv.conf r,",
            "/run/systemd/resolve/resolv.conf r,",
            "/run/systemd/resolve/io.systemd.Resolve rw,",
        ] {
            assert!(profile.contains(rule), "{framework} profile is missing {rule}: {profile}");
        }
        assert!(!profile.contains(".node mr"), "{framework} unexpectedly received Node addon execution");

        let nginx_service = uploaded(&emitted.connector, &emitted.context.paths.systemd_site_nginx_service)?;
        let nginx_profile = uploaded(&emitted.connector, &emitted.context.paths.nginx_apparmor_profile)?;
        if framework == "next" {
            assert!(nginx_service.contains("RestrictAddressFamilies=AF_UNIX AF_INET"));
            assert!(nginx_service.contains("IPAddressDeny=any"));
            assert!(nginx_profile.contains("network inet stream,"));
            assert!(!nginx_profile.contains("network inet dgram,"));
        } else {
            assert!(nginx_service.contains("RestrictAddressFamilies=AF_UNIX"));
            assert!(nginx_profile.contains("network unix stream,"));
            assert!(!nginx_profile.contains("network inet stream,"));
        }
    }
    Ok(())
}

// Projects carrying stale AppArmor and systemd template snapshots must still receive the standard IPv6, DNS, and address-family policy during runtime execution. The uploaded profile and unit assertions protect existing projects from retaining outdated sandbox rules after template defaults evolve.
#[tokio::test]
async fn stale_project_template_snapshots_receive_the_standard_network_policy() -> Result<()> {
    let emitted = emit_runtime("sveltekit", None, true).await?;
    let profile = uploaded(&emitted.connector, &emitted.context.paths.apparmor_profile("sveltekit"))?;
    for rule in ["network inet6 dgram,", "/run/systemd/resolve/io.systemd.Resolve rw,"] {
        assert!(profile.contains(rule), "stale profile is missing {rule}: {profile}");
    }
    let service_unit = uploaded(&emitted.connector, &emitted.context.paths.systemd_service("sveltekit"))?;
    assert!(
        service_unit.contains("RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6"),
        "stale service unit did not receive the standard address families: {service_unit}"
    );
    Ok(())
}

// A server-rendered Nuxt runtime may map native addons from release directories and write only shared content, its runtime socket directory, and its log directory, while release files stay read-only and sensitive root and SSH paths remain denied. The uploaded AppArmor profile, exact systemd `ReadWritePaths`, and shared-content `mkdir` protect native addon functionality without granting broad filesystem or host-secret access.
#[tokio::test]
async fn nuxt_server_grants_release_native_addons_and_shared_content_only() -> Result<()> {
    let emitted = emit_runtime("nuxt", Some(false), false).await?;
    let releases = &emitted.context.paths.releases;
    let shared_content = format!("{}/content", emitted.context.paths.shared);

    let profile = uploaded(&emitted.connector, &emitted.context.paths.apparmor_profile("nuxt"))?;
    assert!(profile.contains(&format!("  {releases}/*/*.node mr,")), "{profile}");
    assert!(profile.contains(&format!("  {releases}/*/**/*.node mr,")), "{profile}");
    assert!(profile.contains(&format!("  {shared_content}/ rw,")), "{profile}");
    assert!(profile.contains(&format!("  {shared_content}/** rwk,")), "{profile}");
    assert!(profile.contains(&format!("  {releases}/*/** r,")), "release tree must remain read-only: {profile}");
    assert!(profile.contains("deny /root/** r,"));
    assert!(profile.contains("deny /etc/ssh/** r,"));

    let commands = emitted.connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    assert!(
        commands.iter().any(|command| command.starts_with("mkdir -p ") && command.contains(&shared_content)),
        "Nuxt shared content directory was not provisioned: {commands:?}"
    );

    let service_unit = uploaded(&emitted.connector, &emitted.context.paths.systemd_service("nuxt"))?;
    let expected_write_paths = format!(
        "ReadWritePaths={}/nuxt {shared_content} /var/log/bonesdeploy/atlas",
        emitted.context.paths.runtime_socket_dir
    );
    assert!(
        service_unit.lines().any(|line| line == expected_write_paths),
        "Nuxt systemd unit has unexpected writable paths: {service_unit}"
    );
    Ok(())
}
