use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, Mutex};

use anyhow::{Context, Result};
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::paths;
use regex::Regex;
use rustinfra::connectors::Connector;
use rustinfra::facts::files::{FindFiles, FindInput, FindLinks, FindLinksInput};
use rustinfra::facts::{FactExecutor, FactOptions};
use rustinfra::operations::{OperationOptions, StatefulOperation, StatefulOperationFuture};

use super::{ArtifactKind, DeletionArtifact, DeletionPlan, DeletionService, declarations, within};
use crate::{ProvisioningContext, ProvisioningRuntime, reject_custom_provisioning};

/// Deletion owner recorded for leftovers that the current declarations no
/// longer contain.
pub const OBSOLETE_OWNER: &str = "obsolete";

/// One file or link observed inside a namespace BonesDeploy manages.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RemoteEntry {
    pub path: String,
    pub kind: ArtifactKind,
}

/// Discovers BonesDeploy-owned files and links on the target host that the
/// current manifest declarations no longer contain.
///
/// Only project-derived systemd units and files inside the site's managed
/// paths are candidates. Shared data, backup material, TLS material, Docker
/// data, and anything outside those namespaces are never reported.
///
/// # Errors
/// Returns an error for existing custom provisioning, invalid declarations,
/// connection/fact failures, or an inspection result that cannot be validated.
pub async fn inspect_obsolete(config: &Bones, project_root: &Path) -> Result<DeletionPlan> {
    reject_custom_provisioning(project_root)?;
    let context = ProvisioningContext::from_bones(config)?;
    let entries = discover(&context).await?;
    obsolete_deletion_plan(&context, project_root, &entries)
}

/// Builds a validated deletion plan from a synthetic or remote listing.
///
/// The plan is secret-free and uses the same path and service safety rules as
/// site deletion. Retained material and anything outside the candidate
/// namespaces is dropped even when the listing contains it.
///
/// # Errors
/// Returns an error for invalid declarations, an unsafe surviving artifact, or
/// an unsafe service unit.
pub fn obsolete_deletion_plan(
    context: &ProvisioningContext,
    project_root: &Path,
    entries: &[RemoteEntry],
) -> Result<DeletionPlan> {
    let protected = protected_paths(context, project_root)?;
    let names = ManagedNames::new(context)?;
    let mut artifacts = Vec::new();
    let mut services = Vec::new();

    for entry in entries {
        if !matches!(entry.kind, ArtifactKind::File | ArtifactKind::Link) {
            continue;
        }
        if protected.contains(&entry.path) || is_retained(context, Path::new(&entry.path)) {
            continue;
        }
        let Some(namespace) = names.classify(&entry.path) else {
            continue;
        };
        let path = Path::new(&entry.path);
        let file_name = path.file_name().and_then(|name| name.to_str()).context("Managed artifact has no file name")?;
        artifacts.push(DeletionArtifact {
            name: format!("obsolete {} {file_name}", namespace.label()),
            path: entry.path.clone(),
            kind: entry.kind,
            owner: OBSOLETE_OWNER.to_owned(),
        });
        if namespace == Namespace::SystemdUnits && names.unit_pattern.is_match(file_name) {
            services.push(DeletionService {
                name: format!("obsolete unit {file_name}"),
                unit: file_name.to_owned(),
                owner: OBSOLETE_OWNER.to_owned(),
            });
        }
    }

    artifacts.sort_by(|left, right| left.path.cmp(&right.path));
    services.sort_by(|left, right| left.unit.cmp(&right.unit));
    let plan = DeletionPlan { artifacts, services };
    plan.validate(context)?;
    Ok(plan)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Namespace {
    SystemdUnits,
    SystemdRequirements,
    ProjectConfiguration,
    NginxConfiguration,
}

impl Namespace {
    fn label(self) -> &'static str {
        match self {
            Self::SystemdUnits | Self::SystemdRequirements => "systemd unit",
            Self::ProjectConfiguration => "project configuration",
            Self::NginxConfiguration => "nginx configuration",
        }
    }
}

/// The project-derived names that identify BonesDeploy-owned entries in each
/// candidate namespace.
struct ManagedNames {
    project_name: String,
    unit_pattern: Regex,
    cloudflared_configuration: String,
    requirements_dir: String,
    conf_root: String,
}

impl ManagedNames {
    fn new(context: &ProvisioningContext) -> Result<Self> {
        let project_name = &context.project_name;
        let unit_pattern = Regex::new(&format!(r"^{}-[a-z0-9][a-z0-9_-]*\.service$", regex::escape(project_name)))?;
        Ok(Self {
            project_name: project_name.clone(),
            unit_pattern,
            cloudflared_configuration: paths::cloudflared_site_config_name(project_name),
            requirements_dir: context.paths.systemd_site_target_requires.clone(),
            conf_root: context.paths.conf_root.clone(),
        })
    }

    fn classify(&self, path: &str) -> Option<Namespace> {
        let path = Path::new(path);
        let parent = path.parent()?;
        let name = path.file_name()?.to_str()?;
        if parent == Path::new(paths::ETC_SYSTEMD_SYSTEM) {
            return self.unit_pattern.is_match(name).then_some(Namespace::SystemdUnits);
        }
        if parent == Path::new(&self.requirements_dir) {
            return self.unit_pattern.is_match(name).then_some(Namespace::SystemdRequirements);
        }
        if parent == Path::new(&self.conf_root) {
            return Some(Namespace::ProjectConfiguration);
        }
        if parent == Path::new(paths::ETC_NGINX_SITES_AVAILABLE) || parent == Path::new(paths::ETC_NGINX_SITES_ENABLED)
        {
            let project_configuration = name == paths::nginx_site_config_name(&self.project_name);
            let project_prefixed = name.starts_with(&format!("{}-", self.project_name));
            return (project_configuration || project_prefixed || name == self.cloudflared_configuration)
                .then_some(Namespace::NginxConfiguration);
        }
        None
    }
}

/// Narrows the remote listing to the paths that are actually scanned so the
/// discovery operation cannot stray outside the candidate namespaces.
fn managed_roots(context: &ProvisioningContext) -> Vec<String> {
    vec![
        paths::ETC_SYSTEMD_SYSTEM.to_owned(),
        context.paths.systemd_site_target_requires.clone(),
        context.paths.conf_root.clone(),
        paths::ETC_NGINX_SITES_AVAILABLE.to_owned(),
        paths::ETC_NGINX_SITES_ENABLED.to_owned(),
    ]
}

fn protected_paths(context: &ProvisioningContext, project_root: &Path) -> Result<BTreeSet<String>> {
    let (artifacts, services, _) = declarations(context, project_root)?;
    let mut protected = artifacts.into_iter().map(|artifact| artifact.path).collect::<BTreeSet<_>>();
    for service in &services {
        protected.insert(format!("{}/{}", paths::ETC_SYSTEMD_SYSTEM, service.unit));
    }
    protected.extend([
        // The synchronized control-plane snapshot and the previous-format
        // snapshot are written by BonesRemote and are not part of the
        // provisioning manifest. The old snapshot is the daemon's signal to
        // demand a redeploy, so cleanup must never erase it.
        Path::new(&context.paths.conf_root).join(paths::CONTROL_PLANE_CONFIG_FILE).display().to_string(),
        Path::new(&context.paths.conf_root).join(paths::CONTROL_PLANE_PREVIOUS_SNAPSHOT).display().to_string(),
        // Maintenance state is owned by `site maintenance`, not by the
        // provisioning declarations, so cleanup must never remove it.
        context.paths.maintenance_flag.clone(),
        context.paths.maintenance_index.clone(),
        context.paths.backup_repository.clone(),
        context.paths.backup_passphrase_file.clone(),
        context.paths.backup_cron_file.clone(),
        context.paths.systemd_cloudflared_service.clone(),
        context.paths.nginx_cloudflared_site_available.clone(),
        context.paths.nginx_cloudflared_site_enabled.clone(),
    ]);
    Ok(protected)
}

fn is_retained(context: &ProvisioningContext, path: &Path) -> bool {
    let retained = [
        context.paths.shared.clone(),
        context.paths.backup_repository.clone(),
        context.paths.backup_passphrase_file.clone(),
        context.paths.backup_cron_file.clone(),
        paths::ETC_LETSENCRYPT_LIVE.to_owned(),
        paths::ETC_SSL_CERTS.to_owned(),
        paths::ETC_SSL_PRIVATE.to_owned(),
    ];
    retained.iter().any(|retained| within(path, Path::new(retained)))
}

async fn discover(context: &ProvisioningContext) -> Result<Vec<RemoteEntry>> {
    let output = Arc::new(Mutex::new(None));
    let input = DiscoveryInput { roots: managed_roots(context) };
    let runtime = ProvisioningRuntime::new(&context.server)?;
    let deploy = runtime.prepare(|host| {
        host.add_stateful(
            ObsoleteDiscovery { output: Arc::clone(&output) },
            input.clone(),
            OperationOptions {
                name: Some("Discover obsolete site artifacts".to_owned()),
                ..OperationOptions::default()
            },
        )?;
        Ok(())
    })?;
    runtime.execute(&deploy).await?;
    output
        .lock()
        .map_err(|_| anyhow::anyhow!("obsolete artifact inspection result lock was poisoned"))?
        .take()
        .context("RustInfra completed without an obsolete artifact inspection result")
}

#[derive(Clone)]
struct DiscoveryInput {
    roots: Vec<String>,
}

struct ObsoleteDiscovery {
    output: Arc<Mutex<Option<Vec<RemoteEntry>>>>,
}

impl StatefulOperation for ObsoleteDiscovery {
    type Input = DiscoveryInput;

    fn name(&self) -> &'static str {
        "bonesinfra.obsolete_discovery"
    }

    fn is_idempotent(&self) -> bool {
        true
    }

    fn commands<'a>(
        &'a self,
        input: &'a Self::Input,
        connector: &'a dyn Connector,
        options: &'a FactOptions,
    ) -> StatefulOperationFuture<'a> {
        Box::pin(async move {
            let facts = FactExecutor::new(connector, options);
            let mut entries = Vec::new();
            let mut seen = BTreeSet::new();
            for root in &input.roots {
                let files = FindInput { path: root.clone(), max_depth: Some(1), ..FindInput::default() };
                for path in facts.get(&FindFiles, &files).await? {
                    if seen.insert(path.clone()) {
                        entries.push(RemoteEntry { path, kind: ArtifactKind::File });
                    }
                }
                for path in facts.get(&FindLinks, &FindLinksInput::new(root.clone())).await? {
                    if seen.insert(path.clone()) {
                        entries.push(RemoteEntry { path, kind: ArtifactKind::Link });
                    }
                }
            }
            *self.output.lock().map_err(|_| "obsolete artifact inspection result lock was poisoned")? = Some(entries);
            Ok(Vec::new())
        })
    }
}
