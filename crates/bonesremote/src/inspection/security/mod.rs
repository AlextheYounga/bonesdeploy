//! Read-only security inspection of the authority boundaries around a site.
//!
//! Collection deliberately uses only metadata and account databases, so the
//! rules in [`evaluators`] can be exercised without a host.

use std::path::PathBuf;

use bonesdeploy_core::paths;

pub mod collection;
pub mod evaluators;
pub mod fs;
pub mod types;

use collection::{
    collect_accounts, collect_identity_groups, collect_path_tree, collect_release, collect_sites, collect_sudo_policy,
};
pub use types::Finding;
use types::unverified;

/// Inspects the host and every imported site for security drift.
///
/// `site` restricts site-scoped rules to one site; host-wide rules still
/// observe every site. `exhaustive` scans the active release for permission
/// drift instead of trusting the release seal.
pub fn audit(site: Option<&str>, exhaustive: bool) -> Vec<Finding> {
    let accounts = match collect_accounts() {
        Ok(accounts) => accounts,
        Err(error) => return vec![unverified("Site identity isolation", error)],
    };
    let sites = match collect_sites(&accounts) {
        Ok(sites) => sites,
        Err(error) => return vec![unverified("Site identity isolation", error)],
    };
    let Some(deploy) = accounts.get(paths::DEPLOY_USER).cloned() else {
        return vec![unverified("Site identity isolation", format!("deploy user {} is absent", paths::DEPLOY_USER))];
    };
    let deploy = match collect_identity_groups(deploy) {
        Ok(deploy) => deploy,
        Err(error) => return vec![unverified("Site identity isolation", error)],
    };

    let mut findings = vec![evaluators::evaluate_identities(&sites, &deploy, site)];
    findings.extend(sites.iter().filter(|checked| site.is_none_or(|name| checked.name == name)).map(|checked| {
        let evidence = collect_sudo_policy(&checked.runtime.name);
        evaluators::evaluate_runtime_sudo(&evidence)
    }));

    let mut untrusted: Vec<_> = sites.iter().map(|checked| &checked.runtime).collect();
    untrusted.push(&deploy);
    for path in protected_paths() {
        match collect_path_tree(&path, false) {
            Ok(tree) => findings.push(evaluators::evaluate_privileged_path(&tree, &untrusted)),
            Err(error) => findings.push(unverified("Privileged configuration is root-controlled", error)),
        }
    }
    for checked in sites.iter().filter(|checked| site.is_none_or(|name| checked.name == name)) {
        let conf_root = paths::conf_root_for(&checked.name);
        let maintenance = paths::conf_maintenance_dir_for(&checked.name);
        match collect_path_tree(&conf_root, false) {
            Ok(tree) => findings.push(evaluators::evaluate_privileged_path_except(&tree, &untrusted, &[maintenance])),
            Err(error) => findings.push(unverified("Privileged configuration is root-controlled", error)),
        }
    }
    for checked in sites.iter().filter(|checked| site.is_none_or(|name| checked.name == name)) {
        match collect_release(checked, exhaustive) {
            Ok(evidence) => findings.push(evaluators::evaluate_active_release(&evidence, &checked.runtime)),
            Err(error) => findings.push(unverified("Release activation is root-controlled", error)),
        }
    }
    findings
}

fn protected_paths() -> Vec<PathBuf> {
    vec![
        paths::bonesremote_config_root(),
        paths::ETC_SYSTEMD_SYSTEM.into(),
        paths::ETC_SUDOERS_D.into(),
        paths::ETC_NGINX_SITES_AVAILABLE.into(),
        paths::ETC_NGINX_SITES_ENABLED.into(),
        paths::ETC_APPARMOR_D.into(),
        paths::SUDOERS_PATH.into(),
        paths::bonesremote_global_link(),
    ]
}
