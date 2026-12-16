use std::collections::BTreeSet;
use std::path::PathBuf;

use super::fs::{Authority, account_can_modify, has_login_shell};
use super::types::{
    Account, CurrentState, FileKind, Finding, PathTree, PolicyDecision, ReleaseEvidence, Rule, Site, Status,
    SudoEvidence, finding, unverified,
};

const RUNTIME_SUDO_RULE: Rule = Rule {
    name: "Runtime sudo authority is absent",
    remediation: "Remove the runtime identity from sudoers and all sudo-capable groups.",
};

const PRIVILEGED_PATH_RULE: Rule = Rule {
    name: "Privileged configuration is root-controlled",
    remediation: "Reprovision the affected paths with `bonesdeploy server setup --yes` (host paths) or `bonesdeploy site setup --yes` (site paths), then rerun doctor.",
};

const RELEASE_WRITE_RULE: Rule = Rule {
    name: "Release activation is root-controlled",
    remediation: "Redeploy with `bonesdeploy deploy` to reseal the release, then rerun doctor.",
};

const IDENTITY_RULE: Rule = Rule {
    name: "Site identity isolation",
    remediation: "Assign distinct UIDs and primary GIDs; remove cross-site and deploy-group membership.",
};

/// One identity-isolation violation with the sites it implicates, so a
/// site-scoped audit fails only when its own site is involved.
struct IdentityViolation {
    sites: Vec<String>,
    message: String,
}

/// Evaluates identity isolation across every imported site.
///
/// `scope` restricts the verdict to one site: violations that do not implicate
/// that site are evidence for the evaluation but never fail it. `None` reports
/// every violation, which is the server-baseline behavior.
pub fn evaluate_identities(sites: &[Site], deploy: &Account, scope: Option<&str>) -> Finding {
    let violations = identity_violations(sites, deploy);
    let relevant: Vec<&IdentityViolation> = match scope {
        None => violations.iter().collect(),
        Some(site) => violations.iter().filter(|v| v.sites.iter().any(|name| name == site)).collect(),
    };
    if relevant.is_empty() {
        let observed = match scope {
            None => format!("{} imported site(s) have distinct required identities", sites.len()),
            Some(site) => format!("site {site} has distinct required identities"),
        };
        return finding(Status::Pass, IDENTITY_RULE, observed);
    }
    let observed = relevant.iter().map(|violation| violation.message.as_str()).collect::<Vec<_>>().join("; ");
    finding(Status::Fail, IDENTITY_RULE, observed)
}

fn identity_violations(sites: &[Site], deploy: &Account) -> Vec<IdentityViolation> {
    let mut runtime_user_ids = BTreeSet::new();
    let mut runtime_primary_groups = BTreeSet::new();
    let mut violations = Vec::new();
    for site in sites {
        let uid_conflict = !runtime_user_ids.insert(site.runtime.uid);
        let gid_conflict = !runtime_primary_groups.insert(site.runtime.gid);
        if uid_conflict {
            let others = sharing_sites(sites, site, |other| other.runtime.uid == site.runtime.uid);
            violations.push(IdentityViolation {
                sites: others.involved,
                message: format!("site {} and {} share the runtime UID {}", site.name, others.named, site.runtime.uid),
            });
        }
        if gid_conflict {
            let others = sharing_sites(sites, site, |other| other.runtime.gid == site.runtime.gid);
            violations.push(IdentityViolation {
                sites: others.involved,
                message: format!(
                    "site {} and {} share the runtime primary GID {}",
                    site.name, others.named, site.runtime.gid
                ),
            });
        }
        if has_login_shell(&site.runtime.shell) {
            violations.push(IdentityViolation {
                sites: vec![site.name.clone()],
                message: format!("runtime user {} has login shell {}", site.runtime.name, site.runtime.shell),
            });
        }
        if deploy.groups.contains(&site.runtime.gid) {
            violations.push(IdentityViolation {
                sites: vec![site.name.clone()],
                message: format!("deploy user {} belongs to runtime group for {}", deploy.name, site.name),
            });
        }
        for other in sites {
            if site.name != other.name && accounts_share_identity_group(site, other) {
                violations.push(IdentityViolation {
                    sites: vec![site.name.clone(), other.name.clone()],
                    message: format!("{} account belongs to an identity group for {}", site.name, other.name),
                });
            }
        }
    }
    violations
}

fn accounts_share_identity_group(site: &Site, other: &Site) -> bool {
    site.runtime.groups.contains(&other.runtime.gid)
}

/// Names the sites that share an identity property with `site`, for the
/// violation message and for site-scoped filtering.
fn sharing_sites(sites: &[Site], site: &Site, shares: impl Fn(&Site) -> bool) -> SharingSites {
    let mut involved = vec![site.name.clone()];
    let mut named = Vec::new();
    for other in sites {
        if other.name != site.name && shares(other) {
            named.push(format!("site {}", other.name));
            involved.push(other.name.clone());
        }
    }
    SharingSites { involved, named: named.join(", ") }
}

struct SharingSites {
    involved: Vec<String>,
    named: String,
}

pub fn evaluate_runtime_sudo(evidence: &SudoEvidence) -> Finding {
    match &evidence.decision {
        PolicyDecision::Denied => {
            finding(Status::Pass, RUNTIME_SUDO_RULE, format!("sudo policy denied all authority for {}", evidence.user))
        }
        PolicyDecision::Allowed(output) => {
            finding(Status::Fail, RUNTIME_SUDO_RULE, format!("sudo policy for {}:\n{}", evidence.user, output))
        }
        PolicyDecision::Unverified(error) => unverified(
            RUNTIME_SUDO_RULE.name,
            format!("could not determine sudo authority for {}: {error}", evidence.user),
        ),
    }
}

pub fn evaluate_privileged_path(tree: &PathTree, untrusted: &[&Account]) -> Finding {
    evaluate_privileged_path_except(tree, untrusted, &[])
}

/// Evaluates a privileged tree while allowing runtime ownership inside the
/// explicitly mutable subtrees, such as a site's maintenance page.
pub fn evaluate_privileged_path_except(
    tree: &PathTree,
    untrusted: &[&Account],
    mutable_subtrees: &[PathBuf],
) -> Finding {
    let mut uncertainty = None;
    for node in tree.nodes.values() {
        if node.kind == FileKind::Symlink || mutable_subtrees.iter().any(|root| node.path.starts_with(root)) {
            continue;
        }
        for account in untrusted {
            match account_can_modify(&node.path, account, tree) {
                Authority::Granted => {
                    return finding(
                        Status::Fail,
                        PRIVILEGED_PATH_RULE,
                        format!(
                            "{} can modify {} in the protected tree rooted at {}",
                            account.name,
                            node.path.display(),
                            tree.requested.display()
                        ),
                    );
                }
                Authority::Unverified(error) => {
                    uncertainty.get_or_insert(error);
                }
                Authority::Denied => {}
            }
        }
    }
    if let Some(error) = uncertainty {
        return unverified(PRIVILEGED_PATH_RULE.name, error);
    }
    finding(
        Status::Pass,
        PRIVILEGED_PATH_RULE,
        format!(
            "{} filesystem objects under {} were denied to all untrusted identities",
            tree.nodes.len(),
            tree.requested.display()
        ),
    )
}

pub fn evaluate_active_release(evidence: &ReleaseEvidence, runtime: &Account) -> Finding {
    let Some(target) = active_release_target(evidence) else {
        return release_current_finding(evidence);
    };
    if !target.starts_with(&evidence.releases_root) || target == &evidence.releases_root {
        return finding(
            Status::Fail,
            Rule {
                name: "Release activation is root-controlled",
                remediation: "Reactivate a release contained by the site's releases directory.",
            },
            format!("current resolves to {} outside {}", target.display(), evidence.releases_root.display()),
        );
    }

    let mut uncertainty = None;
    for node in evidence.filesystem.nodes.values() {
        if node.kind == FileKind::Symlink {
            continue;
        }
        match account_can_modify(&node.path, runtime, &evidence.filesystem) {
            Authority::Granted => {
                return finding(
                    Status::Fail,
                    RELEASE_WRITE_RULE,
                    format!("runtime user {} can modify {}", runtime.name, node.path.display()),
                );
            }
            Authority::Unverified(error) => {
                uncertainty.get_or_insert(error);
            }
            Authority::Denied => {}
        }
    }
    if let Some(error) = uncertainty {
        return unverified(RELEASE_WRITE_RULE.name, error);
    }
    finding(
        Status::Pass,
        RELEASE_WRITE_RULE,
        format!("active release {} and activation parents are immutable to {}", target.display(), runtime.name),
    )
}

fn active_release_target(evidence: &ReleaseEvidence) -> Option<&PathBuf> {
    match &evidence.current {
        CurrentState::Active(target) => Some(target),
        CurrentState::Missing | CurrentState::Broken | CurrentState::NotSymlink => None,
    }
}

fn release_current_finding(evidence: &ReleaseEvidence) -> Finding {
    match &evidence.current {
        CurrentState::Missing => finding(
            Status::NotApplicable,
            Rule { name: "Release activation is root-controlled", remediation: "Deploy once, then rerun doctor." },
            format!("site {} has no current entry before its first activation", evidence.site),
        ),
        CurrentState::Broken => finding(
            Status::Fail,
            Rule {
                name: "Release activation is root-controlled",
                remediation: "Activate a valid sealed release through BonesRemote.",
            },
            format!("{} is a broken symlink", evidence.filesystem.requested.display()),
        ),
        CurrentState::NotSymlink => finding(
            Status::Fail,
            Rule {
                name: "Release activation is root-controlled",
                remediation: "Restore current through a BonesRemote activation.",
            },
            format!("{} exists but is not a symlink", evidence.filesystem.requested.display()),
        ),
        CurrentState::Active(_) => unreachable!("active release was handled before evaluating its state"),
    }
}
