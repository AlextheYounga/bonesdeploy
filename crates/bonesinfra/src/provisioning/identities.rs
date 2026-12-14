//! Runtime Unix identity creation and its ownership guard.
//!
//! The project name is the runtime user and group name. Provisioning must not
//! silently adopt a pre-existing account, because that would grant the site the
//! existing account's authority. An account is recognized as BonesDeploy-owned
//! when it carries the runtime identity comment, or when the site's root-owned
//! BonesRemote registration directory exists and the account matches the exact
//! runtime identity shape. The site plan creates that directory immediately after
//! the guard and before the identity exists. A brand-new site therefore reaches
//! the guard with no registration directory and no marked account, and must
//! create the identity from scratch; repeat provisioning may reuse the identity
//! it created.

use std::error::Error;

use bonesdeploy_core::names;
use rustinfra::connectors::Connector;
use rustinfra::facts::files::{Directory as DirectoryFact, PathInfo, PathInput};
use rustinfra::facts::server::{Groups, UserInfo, Users};
use rustinfra::facts::{FactExecutor, FactOptions};
use rustinfra::operations::server::{Group, GroupInput, User, UserInput};
use rustinfra::operations::{DeployError, DeployHost, StatefulOperation, StatefulOperationFuture};

use super::operations::named;
use crate::ProvisioningContext;

const RUNTIME_HOME: &str = "/nonexistent";

/// Durable proof that an account was created or adopted by BonesDeploy. The
/// registration directory can be removed while the account remains, so the
/// account itself carries the marker too.
const RUNTIME_IDENTITY_COMMENT: &str = "BonesDeploy runtime identity";

/// Group memberships that give the runtime user host-level authority.
const PRIVILEGED_RUNTIME_GROUPS: &[&str] = &["admin", "docker", "incus", "lxd", "podman", "sudo", "wheel"];

struct IdentityGuardInput {
    runtime_user: String,
    runtime_group: String,
    site_registration: String,
}

/// Refuses to adopt a pre-existing account before the site plan mutates state.
pub(super) fn guard(host: &mut DeployHost<'_>, context: &ProvisioningContext) -> Result<(), DeployError> {
    host.add_stateful(
        IdentityGuard,
        IdentityGuardInput {
            runtime_user: context.runtime_user.clone(),
            runtime_group: context.runtime_group.clone(),
            site_registration: context.paths.site_root.clone(),
        },
        named("Verify runtime identity ownership"),
    )?;
    Ok(())
}

/// Creates the runtime group and user for a site that passed the guard.
pub(super) fn add(host: &mut DeployHost<'_>, context: &ProvisioningContext) -> Result<(), DeployError> {
    let mut group = GroupInput::new(&context.runtime_group);
    group.system = true;
    host.add_stateful(Group, group, named("Ensure runtime group exists"))?;

    let mut user = UserInput::new(&context.runtime_user);
    user.system = true;
    user.home = Some(RUNTIME_HOME.to_owned());
    user.shell = Some(names::NOLOGIN_SHELL.to_owned());
    user.comment = Some(RUNTIME_IDENTITY_COMMENT.to_owned());
    user.group = Some(context.runtime_group.clone());
    user.groups = vec![context.runtime_group.clone()];
    user.append = true;
    user.ensure_home = false;
    user.create_home = false;
    host.add_stateful(User, user, named("Ensure runtime user exists with groups"))?;
    Ok(())
}

struct IdentityGuard;

impl StatefulOperation for IdentityGuard {
    type Input = IdentityGuardInput;

    fn name(&self) -> &'static str {
        "bonesinfra.runtime_identity_guard"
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
            let users = facts.get(&Users, &()).await?;
            let groups = facts.get(&Groups, &()).await?;
            let registration = facts.get(&DirectoryFact, &PathInput::from(input.site_registration.clone())).await?;
            let observed = IdentityObservation {
                user: users.get(&input.runtime_user),
                group_exists: groups.iter().any(|group| group == &input.runtime_group),
                site_registered: registration_proves_ownership(&registration),
            };
            verify_identity(&input.runtime_user, &input.runtime_group, &observed)
                .map_err(|message| -> Box<dyn Error + Send + Sync> { message.into() })?;
            Ok(Vec::new())
        })
    }
}

/// The registration directory is root-owned and only BonesDeploy creates it for
/// a site. Its presence means this site name was already registered on the host.
fn registration_proves_ownership(registration: &PathInfo) -> bool {
    matches!(registration, PathInfo::Present(info) if info.user == "root")
}

struct IdentityObservation<'a> {
    user: Option<&'a UserInfo>,
    group_exists: bool,
    site_registered: bool,
}

fn verify_identity(runtime_user: &str, runtime_group: &str, observed: &IdentityObservation<'_>) -> Result<(), String> {
    let account_marked = observed.user.is_some_and(|user| user.comment.as_deref() == Some(RUNTIME_IDENTITY_COMMENT));
    if let Some(existing) = observed.user {
        if existing.uid == 0 {
            return Err(format!(
                "Refusing runtime identity '{runtime_user}': the existing account resolves to the superuser."
            ));
        }
        if existing.gid == 0 {
            return Err(format!(
                "Refusing runtime identity '{runtime_user}': its primary group resolves to the superuser group."
            ));
        }
        if let Some(group) = existing.groups.iter().find(|group| PRIVILEGED_RUNTIME_GROUPS.contains(&group.as_str())) {
            return Err(format!(
                "Runtime user '{runtime_user}' belongs to privileged group '{group}'. \
                 Remove that membership before provisioning."
            ));
        }
        let legacy_owned = observed.site_registered && has_runtime_identity_shape(existing, runtime_group);
        if !account_marked && !legacy_owned {
            return Err(format!(
                "Refusing to adopt existing user '{runtime_user}' as the runtime identity: it was not created by \
                 BonesDeploy for this site. Choose a different project name or remove the account deliberately."
            ));
        }
    }
    if observed.group_exists && !observed.site_registered && !account_marked {
        return Err(format!(
            "Refusing to adopt existing group '{runtime_group}' as the runtime identity for '{runtime_user}'. \
             Choose a different project name or remove the group deliberately."
        ));
    }
    Ok(())
}

/// Accounts created by BonesDeploy are system users with no home, no login, and
/// the project's own primary group. A human or unrelated service account does
/// not accidentally satisfy all three. This is the fallback proof for sites
/// provisioned before the account comment marker existed.
fn has_runtime_identity_shape(user: &UserInfo, runtime_group: &str) -> bool {
    user.home.as_deref() == Some(RUNTIME_HOME)
        && user.shell.as_deref() == Some(names::NOLOGIN_SHELL)
        && user.group == runtime_group
}

#[cfg(test)]
mod tests {
    use rustinfra::facts::server::UserInfo;

    use super::{IdentityObservation, RUNTIME_HOME, RUNTIME_IDENTITY_COMMENT, verify_identity};

    fn runtime_identity_user() -> UserInfo {
        UserInfo {
            home: Some(RUNTIME_HOME.to_owned()),
            comment: Some(RUNTIME_IDENTITY_COMMENT.to_owned()),
            shell: Some("/usr/sbin/nologin".to_owned()),
            group: "atlas".to_owned(),
            groups: Vec::new(),
            uid: 997,
            gid: 997,
            lastlog: None,
            password: "!".to_owned(),
        }
    }

    fn legacy_runtime_identity_user() -> UserInfo {
        UserInfo { comment: None, ..runtime_identity_user() }
    }

    fn observation(user: Option<&UserInfo>, group_exists: bool, site_registered: bool) -> IdentityObservation<'_> {
        IdentityObservation { user, group_exists, site_registered }
    }

    fn rejection(user: &str, group: &str, observed: &IdentityObservation<'_>) -> String {
        let result = verify_identity(user, group, observed);
        assert!(result.is_err(), "identity verification unexpectedly succeeded");
        result.err().unwrap_or_default()
    }

    #[test]
    fn first_provisioning_creates_identities_when_none_exist() {
        assert_eq!(verify_identity("atlas", "atlas", &observation(None, false, false)), Ok(()));
        assert_eq!(verify_identity("atlas", "atlas", &observation(None, true, true)), Ok(()));
    }

    #[test]
    fn first_provisioning_refuses_to_adopt_an_existing_user() {
        let existing = UserInfo {
            home: Some("/home/alex".to_owned()),
            shell: Some("/bin/bash".to_owned()),
            ..legacy_runtime_identity_user()
        };

        let error = rejection("atlas", "atlas", &observation(Some(&existing), false, false));

        assert!(error.contains("Refusing to adopt existing user 'atlas'"), "{error}");
    }

    #[test]
    fn first_provisioning_refuses_a_lookalike_account_without_registration() {
        let existing = legacy_runtime_identity_user();

        let error = rejection("atlas", "atlas", &observation(Some(&existing), false, false));

        assert!(error.contains("Refusing to adopt existing user 'atlas'"), "{error}");
    }

    #[test]
    fn first_provisioning_refuses_to_adopt_an_existing_group() {
        let error = rejection("atlas", "atlas", &observation(None, true, false));

        assert!(error.contains("Refusing to adopt existing group 'atlas'"), "{error}");
    }

    #[test]
    fn repeat_provisioning_reuses_the_registered_runtime_identity() {
        for existing in [runtime_identity_user(), legacy_runtime_identity_user()] {
            assert_eq!(verify_identity("atlas", "atlas", &observation(Some(&existing), true, true)), Ok(()));
        }
    }

    #[test]
    fn a_marked_account_without_registration_is_reused_after_site_deletion() {
        let existing = runtime_identity_user();

        assert_eq!(verify_identity("atlas", "atlas", &observation(Some(&existing), true, false)), Ok(()));
    }

    #[test]
    fn repeat_provisioning_refuses_an_account_that_is_not_a_runtime_identity() {
        let existing = UserInfo {
            home: Some("/home/alex".to_owned()),
            shell: Some("/bin/bash".to_owned()),
            comment: None,
            ..runtime_identity_user()
        };

        let error = rejection("atlas", "atlas", &observation(Some(&existing), true, true));

        assert!(error.contains("Refusing to adopt existing user 'atlas'"), "{error}");
    }

    #[test]
    fn repeat_provisioning_refuses_privileged_group_membership() {
        let existing = UserInfo { groups: vec!["docker".to_owned()], ..runtime_identity_user() };

        let error = rejection("atlas", "atlas", &observation(Some(&existing), true, true));

        assert!(error.contains("privileged group 'docker'"), "{error}");
    }

    #[test]
    fn repeat_provisioning_refuses_a_registered_account_with_superuser_ids() {
        let existing = UserInfo { uid: 0, gid: 0, ..runtime_identity_user() };

        let error = rejection("atlas", "atlas", &observation(Some(&existing), true, true));

        assert!(error.contains("resolves to the superuser"), "{error}");
    }
}
