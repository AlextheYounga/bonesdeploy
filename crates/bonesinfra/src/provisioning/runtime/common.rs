#![allow(
    clippy::too_many_arguments,
    reason = "provisioning registrars keep security-sensitive ownership, modes, and destinations explicit"
)]

use bonesdeploy_core::names;

use std::path::{Path, PathBuf};

use anyhow::Result;
use bonesdeploy_core::paths;
use rustinfra::api::FileMode;
use rustinfra::connectors::Connector;
use rustinfra::facts::files::{Link as LinkFact, PathInfo, PathInput};
use rustinfra::facts::{FactExecutor, FactOptions};
use rustinfra::operations::files::{DirectoryInput, LinkInput, Template, TemplateInput};
use rustinfra::operations::server::{Script, ScriptInput, ScriptTemplate, ScriptTemplateInput};
use rustinfra::operations::systemd::{DaemonReload, DaemonReloadInput, ServiceInput};
use rustinfra::operations::{DeployError, DeployHost, StatefulOperation, StatefulOperationFuture};
use serde_json::{Map, Value, json};

use super::super::operations::{
    directory as add_directory, escaped, link as add_link, named, service as add_service, shell,
    template as add_template,
};
use crate::{ProvisioningContext, TemplateResolver};

pub(super) struct Assets {
    nginx_profile: PathBuf,
    pub(super) site_target: PathBuf,
    nginx_service: PathBuf,
    default_certificate: PathBuf,
    default_site: PathBuf,
    router: PathBuf,
    validate_nginx: PathBuf,
    etckeeper: PathBuf,
}

#[derive(Clone, Debug)]
struct CertificateAwareRouterInput {
    template: TemplateInput,
    certificate: String,
    key: String,
}

#[derive(Clone, Copy, Debug, Default)]
struct CertificateAwareRouter;

impl StatefulOperation for CertificateAwareRouter {
    type Input = CertificateAwareRouterInput;

    fn name(&self) -> &'static str {
        "bonesinfra.certificate_aware_router"
    }

    fn is_idempotent(&self) -> bool {
        true
    }

    fn commands<'a>(
        &'a self,
        input: &'a Self::Input,
        connector: &'a dyn Connector,
        fact_options: &'a FactOptions,
    ) -> StatefulOperationFuture<'a> {
        Box::pin(async move {
            let facts = FactExecutor::new(connector, fact_options);
            let certificate = facts.get(&LinkFact, &PathInput::from(input.certificate.clone())).await?;
            let key = facts.get(&LinkFact, &PathInput::from(input.key.clone())).await?;
            let mut template = input.template.clone();
            template.data.insert(
                names::NGINX_SSL_ENABLED.to_owned(),
                json!(matches!(certificate, PathInfo::Present(_)) && matches!(key, PathInfo::Present(_))),
            );
            Template.commands(&template, connector, fact_options).await
        })
    }
}

impl Assets {
    pub(super) fn resolve(templates: &TemplateResolver) -> Result<Self> {
        Ok(Self {
            nginx_profile: templates.resolve(paths::TEMPLATE_APPARMOR_PROJECT_NGINX)?,
            site_target: templates.resolve(paths::TEMPLATE_SYSTEMD_SITE_TARGET)?,
            nginx_service: templates.resolve(paths::TEMPLATE_NGINX_SITE_SERVICE)?,
            default_certificate: templates.resolve(names::DEFAULT_CERTIFICATE_TEMPLATE)?,
            default_site: templates.resolve(names::DEFAULT_DENY_TEMPLATE)?,
            router: templates.resolve(names::ROUTER_TEMPLATE)?,
            validate_nginx: templates.resolve(names::NGINX_VALIDATION_SCRIPT)?,
            etckeeper: templates.resolve(names::ETCKEEPER_TEMPLATE)?,
        })
    }
}

/// Deploys the nginx AppArmor profile that confines the per-site nginx and
/// grants it read access to the maintenance page.
pub(super) fn prepare_nginx_profile(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    template_data: &Map<String, Value>,
    assets: &Assets,
    uses_tcp: bool,
) -> Result<(), DeployError> {
    let mut data = template_data.clone();
    data.insert(
        "nginx_apparmor_network".to_owned(),
        json!(if uses_tcp { "network inet stream," } else { "network unix stream," }),
    );
    data.insert(names::APPARMOR_PROFILE_NAME.to_owned(), json!(format!("bonesdeploy-{}-nginx", context.project_name)));
    shell(host, "Verify apparmor kernel enabled", &format!("cat {}", escaped(&context.paths.apparmor_enabled_param)?))?;
    template(
        host,
        "Deploy per-project nginx AppArmor profile",
        &assets.nginx_profile,
        &context.paths.nginx_apparmor_profile,
        data,
        FileMode::from_bits(0o644),
    )?;
    shell(
        host,
        "Load updated nginx AppArmor profile",
        &format!("apparmor_parser -r {}", escaped(&context.paths.nginx_apparmor_profile)?),
    )?;
    shell(
        host,
        "Ensure nginx profile is in enforce mode",
        &format!("aa-enforce {}", escaped(&context.paths.nginx_apparmor_profile)?),
    )?;
    Ok(())
}

/// Deploys the per-site nginx runtime directories and service unit, with its
/// requirement link from the site target, and reloads systemd.
pub(super) fn prepare_nginx_service(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    template_data: &Map<String, Value>,
    assets: &Assets,
    uses_tcp: bool,
) -> Result<(), DeployError> {
    let mut data = template_data.clone();
    directory(
        host,
        "Ensure socket directory exists",
        &context.paths.runtime_socket_dir,
        context,
        FileMode::from_bits(0o711),
    )?;
    directory(
        host,
        "Ensure nginx runtime directory exists",
        &context.paths.runtime_nginx_dir,
        context,
        FileMode::from_bits(0o711),
    )?;
    directory(host, "Ensure conf directory exists", &context.paths.conf_root, context, FileMode::from_bits(0o750))?;
    data.insert(
        "nginx_address_families".to_owned(),
        json!(if uses_tcp { names::AF_UNIX_INET } else { names::AF_UNIX }),
    );
    data.insert("nginx_ip_loopback_only".to_owned(), json!(uses_tcp));
    template(
        host,
        "Deploy per-site nginx systemd service",
        &assets.nginx_service,
        &context.paths.systemd_site_nginx_service,
        data,
        FileMode::from_bits(0o644),
    )?;
    require_service(host, context, "nginx")?;
    host.add_with_options(
        DaemonReload,
        DaemonReloadInput::default(),
        named("Reload systemd after site-nginx service change"),
    )?;
    Ok(())
}

/// Restarts the per-site nginx so it serves the freshly deployed site
/// configuration.
pub(super) fn restart_site_nginx(host: &mut DeployHost<'_>, context: &ProvisioningContext) -> Result<(), DeployError> {
    shell(
        host,
        "Restart site nginx service",
        &format!("systemctl restart {}", escaped(&names::service_unit(&context.project_name, "nginx"))?),
    )
}

pub(super) fn setup(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    template_data: &Map<String, Value>,
    assets: &Assets,
    uses_tcp: bool,
) -> Result<(), DeployError> {
    prepare_nginx_profile(host, context, template_data, assets, uses_tcp)?;
    template(
        host,
        "Deploy site systemd target",
        &assets.site_target,
        &context.paths.systemd_site_target,
        template_data.clone(),
        FileMode::from_bits(0o644),
    )?;
    shell(
        host,
        "Reconcile site systemd target memberships",
        &format!(
            "rm -rf -- {0}; install -d -o root -g root -m 0755 -- {0}",
            escaped(&context.paths.systemd_site_target_requires)?
        ),
    )?;
    prepare_nginx_service(host, context, template_data, assets, uses_tcp)?;

    let cert_data = Map::from_iter([
        ("cert".to_owned(), json!(context.paths.nginx_default_deny_ssl_certificate)),
        ("key".to_owned(), json!(context.paths.nginx_default_deny_ssl_certificate_key)),
    ]);
    host.add_stateful(
        ScriptTemplate,
        ScriptTemplateInput { source: assets.default_certificate.clone(), arguments: Vec::new(), data: cert_data },
        named("Ensure nginx default-deny SSL certificate exists"),
    )?;
    template(
        host,
        "Deploy nginx default-deny server",
        &assets.default_site,
        &context.paths.nginx_default_deny_site_available,
        template_data.clone(),
        FileMode::from_bits(0o644),
    )?;
    link(
        host,
        "Enable nginx default-deny server",
        &context.paths.nginx_default_deny_site_enabled,
        &context.paths.nginx_default_deny_site_available,
        true,
    )?;
    link(host, "Disable Debian default nginx site", &context.paths.nginx_default_site_enabled, "", false)?;

    if !context.domain.is_empty() {
        let mut router = template_data.clone();
        let certificate = paths::ssl_certificate_path(&context.domain);
        let key = paths::ssl_certificate_key_path(&context.domain);
        router.extend([
            (names::NGINX_SERVER_NAME.to_owned(), json!(context.domain)),
            (names::NGINX_SSL_CERTIFICATE_PATH.to_owned(), json!(certificate)),
            (names::NGINX_SSL_CERTIFICATE_KEY_PATH.to_owned(), json!(key)),
        ]);
        let mut template = TemplateInput::new(&assets.router, &context.paths.nginx_site_available);
        template.data = router;
        template.user = Some("root".to_owned());
        template.group = Some("root".to_owned());
        template.mode = FileMode::from_bits(0o644);
        host.add_stateful(
            CertificateAwareRouter,
            CertificateAwareRouterInput { template, certificate, key },
            named("Deploy router nginx config"),
        )?;
        link(
            host,
            "Enable router nginx site",
            &context.paths.nginx_site_enabled,
            &context.paths.nginx_site_available,
            true,
        )?;
        script(host, "Validate nginx configuration", &assets.validate_nginx)?;
    }
    Ok(())
}

pub(super) fn finish(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    assets: &Assets,
) -> Result<(), DeployError> {
    if context.domain.is_empty() {
        link(host, "Disable project nginx router", &context.paths.nginx_site_enabled, "", false)?;
        shell(
            host,
            "Remove project nginx router config",
            &format!("rm -f -- {}", escaped(&context.paths.nginx_site_available)?),
        )?;
        script(host, "Validate nginx configuration after router removal", &assets.validate_nginx)?;
        reload(host, "Reload nginx after router removal", "nginx")?;
    }
    let mut nginx = ServiceInput::new("nginx");
    nginx.enabled = Some(true);
    add_service(host, "Ensure nginx service is enabled and started", nginx)?;
    shell(
        host,
        "Remove nginx service from direct multi-user boot",
        &format!("rm -f -- /etc/systemd/system/multi-user.target.wants/{}-nginx.service", context.project_name),
    )?;
    enable_site_target(host, context)?;
    shell(host, "Reload nginx to apply site config changes", "systemctl reload nginx")?;
    let mut data = Map::new();
    data.insert("message".to_owned(), json!("BonesInfra runtime apply"));
    host.add_stateful(
        ScriptTemplate,
        ScriptTemplateInput { source: assets.etckeeper.clone(), arguments: Vec::new(), data },
        named(names::ETCKEEPER_RECORD_OPERATION),
    )?;
    Ok(())
}

pub(super) fn enable_site_target(host: &mut DeployHost<'_>, context: &ProvisioningContext) -> Result<(), DeployError> {
    let mut target = ServiceInput::new(paths::site_target_name(&context.project_name));
    target.enabled = Some(true);
    target.restarted = true;
    target.daemon_reload = true;
    add_service(host, "Enable and restart site systemd target", target)
}

pub(super) fn require_service(
    host: &mut DeployHost<'_>,
    context: &ProvisioningContext,
    service: &str,
) -> Result<(), DeployError> {
    let unit = names::service_unit(&context.project_name, service);
    shell(
        host,
        &format!("Require {unit} from site target"),
        &format!(
            "install -d -o root -g root -m 0755 -- {requires} && ln -sfn -- {source} {requires}/{unit}",
            requires = escaped(&context.paths.systemd_site_target_requires)?,
            source = escaped(&context.paths.systemd_service(service))?
        ),
    )
}

pub(super) fn template(
    host: &mut DeployHost<'_>,
    name: &str,
    source: &Path,
    destination: &str,
    data: Map<String, Value>,
    mode: Option<FileMode>,
) -> Result<(), DeployError> {
    let mut input = TemplateInput::new(source, destination);
    input.data = data;
    input.user = Some("root".to_owned());
    input.group = Some("root".to_owned());
    input.mode = mode;
    add_template(host, name, input)
}

fn directory(
    host: &mut DeployHost<'_>,
    name: &str,
    path: &str,
    context: &ProvisioningContext,
    mode: Option<FileMode>,
) -> Result<(), DeployError> {
    let mut input = DirectoryInput::new(path);
    input.user = Some(context.runtime_user.clone());
    input.group = Some(context.runtime_group.clone());
    input.mode = mode;
    add_directory(host, name, input)
}

fn link(host: &mut DeployHost<'_>, name: &str, path: &str, target: &str, present: bool) -> Result<(), DeployError> {
    let mut input = LinkInput::new(path, target);
    input.present = present;
    add_link(host, name, input)
}

fn script(host: &mut DeployHost<'_>, name: &str, source: &Path) -> Result<(), DeployError> {
    host.add_stateful(Script, ScriptInput { source: source.to_path_buf(), arguments: Vec::new() }, named(name))?;
    Ok(())
}

fn reload(host: &mut DeployHost<'_>, name: &str, service: &str) -> Result<(), DeployError> {
    let mut input = ServiceInput::new(service);
    input.running = None;
    input.reloaded = true;
    add_service(host, name, input)
}
