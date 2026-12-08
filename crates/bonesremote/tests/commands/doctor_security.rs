use bonesdeploy_core::names;

use std::collections::BTreeSet;
use std::path::PathBuf;

use bonesremote::commands::doctor::security::evaluators::evaluate_identities;
use bonesremote::commands::doctor::security::fs::has_login_shell;
use bonesremote::commands::doctor::security::types::{Account, Site, Status};

fn account(name: &str, uid: u32, gid: u32) -> Account {
    Account { name: name.to_string(), uid, gid, shell: names::NOLOGIN_SHELL.to_string(), groups: BTreeSet::from([gid]) }
}

fn site(name: &str, uid: u32, gid: u32) -> Site {
    Site {
        name: name.to_string(),
        project_root: PathBuf::from(format!("/srv/sites/{name}")),
        runtime: account(name, uid, gid),
    }
}

#[test]
fn nologin_shells_are_not_interactive() {
    assert!(!has_login_shell(names::NOLOGIN_SHELL));
    assert!(!has_login_shell("/bin/false"));
    assert!(has_login_shell("/bin/bash"));
}

#[test]
fn duplicate_runtime_identity_fails_isolation() {
    let deploy = account("deploy", 1000, 1000);
    let sites = vec![site("atlas", 1001, 1001), site("beacon", 1001, 1001)];

    assert_eq!(evaluate_identities(&sites, &deploy, None).status, Status::Fail);
}

#[test]
fn site_without_a_build_identity_remains_isolated() {
    let deploy = account("deploy", 1000, 1000);
    let sites = vec![site("atlas", 1001, 1001)];

    assert_eq!(evaluate_identities(&sites, &deploy, None).status, Status::Pass);
}

#[test]
fn site_scoped_identity_ignores_violations_between_other_sites() {
    let deploy = account("deploy", 1000, 1000);
    let sites = vec![site("atlas", 1001, 1001), site("beacon", 1002, 1002), site("cove", 1002, 1002)];

    let finding = evaluate_identities(&sites, &deploy, Some("atlas"));

    assert_eq!(finding.status, Status::Pass);
    assert!(
        finding.observed.contains("site atlas has distinct required identities"),
        "{observed}",
        observed = finding.observed
    );
}

#[test]
fn site_scoped_identity_fails_when_the_site_shares_an_identity() {
    let deploy = account("deploy", 1000, 1000);
    let sites = vec![site("atlas", 1001, 1001), site("beacon", 1001, 1002)];

    let finding = evaluate_identities(&sites, &deploy, Some("atlas"));

    assert_eq!(finding.status, Status::Fail);
    assert!(finding.observed.contains("atlas"), "{observed}", observed = finding.observed);
}

#[test]
fn site_scoped_identity_ignores_another_sites_login_shell() {
    let deploy = account("deploy", 1000, 1000);
    let mut beacon = site("beacon", 1002, 1002);
    beacon.runtime.shell = "/bin/bash".to_string();
    let sites = vec![site("atlas", 1001, 1001), beacon];

    assert_eq!(evaluate_identities(&sites, &deploy, Some("atlas")).status, Status::Pass);
}
