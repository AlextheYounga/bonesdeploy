//! Site provisioning must never adopt an existing Unix account as a runtime
//! identity unless BonesDeploy ownership is proven by the account marker or a
//! registered site with an exact runtime identity shape.

use std::sync::Arc;

use anyhow::Result;
use bonesdeploy_core::config::Bones;
use bonesinfra::provisioning::prepare_site_setup;
use bonesinfra::{ProvisioningContext, ProvisioningRuntime, TemplateResolver};
use rustinfra::connectors::Connector;
use rustinfra::operations::DeployRuntime;
use tempfile::TempDir;

mod common;

use common::{RecordingConnector, run_plan};

struct SiteRuntime {
    _project: TempDir,
    context: ProvisioningContext,
    provisioning: ProvisioningRuntime,
    templates: TemplateResolver,
}

fn site_runtime(site: &str) -> Result<SiteRuntime> {
    let project = tempfile::tempdir()?;
    let mut config = Bones::for_site(site);
    config.host = "server.example.com".into();
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    let context = ProvisioningContext::from_bones(&config)?;
    let provisioning = ProvisioningRuntime::new(&context.server)?;
    let templates = TemplateResolver::new(project.path());
    Ok(SiteRuntime { _project: project, context, provisioning, templates })
}

struct PasswdEntry<'a> {
    user: &'a str,
    uid: u64,
    gid: u64,
    comment: &'a str,
    home: &'a str,
    shell: &'a str,
    group: &'a str,
    groups: &'a str,
}

impl PasswdEntry<'_> {
    fn line(&self) -> String {
        let Self { user, uid, gid, comment, home, shell, group, groups } = self;
        format!("{user}:x:{uid}:{gid}:{comment}:{home}:{shell}|{group}|{groups}|Never logged in|!")
    }
}

/// The account marker BonesDeploy stamps onto runtime identities it creates.
const OWNERSHIP_MARKER: &str = "BonesDeploy runtime identity";

/// The passwd entry of a runtime identity BonesDeploy created itself.
fn runtime_identity() -> PasswdEntry<'static> {
    PasswdEntry {
        user: "atlas",
        uid: 997,
        gid: 997,
        comment: OWNERSHIP_MARKER,
        home: "/nonexistent",
        shell: "/usr/sbin/nologin",
        group: "atlas",
        groups: "atlas",
    }
}

async fn run_site_setup(site: &SiteRuntime, connector: &Arc<RecordingConnector>) -> Result<()> {
    let plan = prepare_site_setup(&site.context, &site.provisioning, &site.templates)?;
    let selected: Arc<dyn Connector> = connector.clone();
    let runtime = DeployRuntime::new([(site.context.server.host.clone(), selected)].into_iter().collect());
    run_plan(&plan, &runtime, site.provisioning.inventory()).await
}

#[tokio::test]
async fn site_setup_refuses_an_unrelated_existing_account_before_mutating_the_host() -> Result<()> {
    let site = site_runtime("atlas")?;
    let connector = Arc::new(RecordingConnector::default());
    connector.responses.lock().unwrap_or_else(|error| error.into_inner()).push((
        "cut -d: -f1".to_owned(),
        PasswdEntry {
            user: "atlas",
            uid: 1000,
            gid: 1000,
            comment: "",
            home: "/home/alex",
            shell: "/bin/bash",
            group: "atlas",
            groups: "atlas",
        }
        .line(),
    ));

    let Err(error) = run_site_setup(&site, &connector).await else {
        anyhow::bail!("provisioning accepted a pre-existing account as the runtime identity");
    };

    assert!(format!("{error:#}").contains("Refusing to adopt existing user 'atlas'"), "{error:#}");
    let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    for prefix in ["useradd ", "usermod ", "groupadd ", "mkdir ", "chmod ", "chown "] {
        assert!(
            !commands.iter().any(|command| command.starts_with(prefix)),
            "the host was mutated before the identity guard failed: {commands:?}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn site_setup_refuses_a_pre_existing_account_that_mere_shape_cannot_prove() -> Result<()> {
    let site = site_runtime("atlas")?;
    let connector = Arc::new(RecordingConnector::default());
    connector.responses.lock().unwrap_or_else(|error| error.into_inner()).push((
        "cut -d: -f1".to_owned(),
        PasswdEntry {
            user: "atlas",
            uid: 997,
            gid: 997,
            comment: "",
            home: "/nonexistent",
            shell: "/usr/sbin/nologin",
            group: "atlas",
            groups: "atlas",
        }
        .line(),
    ));

    let Err(error) = run_site_setup(&site, &connector).await else {
        anyhow::bail!("provisioning adopted a shaped pre-existing account without ownership proof");
    };

    assert!(format!("{error:#}").contains("Refusing to adopt existing user 'atlas'"), "{error:#}");
    let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    assert!(
        !commands.iter().any(|command| command.starts_with("usermod ") || command.starts_with("groupadd ")),
        "{commands:?}"
    );
    Ok(())
}

#[tokio::test]
async fn repeat_site_setup_reuses_the_bonesdeploy_owned_runtime_identity() -> Result<()> {
    let site = site_runtime("atlas")?;
    let connector = Arc::new(RecordingConnector::default());
    {
        let mut responses = connector.responses.lock().unwrap_or_else(|error| error.into_inner());
        responses.push((
            "cut -d: -f1".to_owned(),
            PasswdEntry {
                user: "atlas",
                uid: 997,
                gid: 997,
                comment: "",
                home: "/nonexistent",
                shell: "/usr/sbin/nologin",
                group: "atlas",
                groups: "atlas",
            }
            .line(),
        ));
        responses.push(("cat /etc/group".to_owned(), "atlas:x:997:\n".to_owned()));
        responses.push((
            site.context.paths.site_root.clone(),
            "user=root group=root mode=drwx------ atime=0 mtime=0 ctime=0 size=4096 atlas".to_owned(),
        ));
    }

    run_site_setup(&site, &connector).await?;

    let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    assert!(!commands.iter().any(|command| command.starts_with("useradd ")), "{commands:?}");
    assert!(!commands.iter().any(|command| command.starts_with("groupadd ")), "{commands:?}");
    assert!(
        commands
            .iter()
            .any(|command| command.starts_with("usermod ") && command.contains("BonesDeploy runtime identity")),
        "repeat provisioning must mark a legacy runtime account as BonesDeploy-owned: {commands:?}"
    );
    Ok(())
}

async fn site_setup_fails(site: &SiteRuntime, connector: &Arc<RecordingConnector>) -> Result<String> {
    let Err(error) = run_site_setup(site, connector).await else {
        anyhow::bail!("the identity guard accepted the host state");
    };
    let error = format!("{error:#}");
    let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    for prefix in ["useradd ", "usermod ", "groupadd ", "mkdir ", "chmod ", "chown "] {
        assert!(
            !commands.iter().any(|command| command.starts_with(prefix)),
            "the host was mutated before the identity guard failed: {commands:?}"
        );
    }
    Ok(error)
}

#[tokio::test]
async fn first_site_setup_creates_a_marked_runtime_identity() -> Result<()> {
    let site = site_runtime("atlas")?;
    let connector = Arc::new(RecordingConnector::default());

    run_site_setup(&site, &connector).await?;

    let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    assert!(commands.iter().any(|command| command.starts_with("groupadd ")), "{commands:?}");
    assert!(
        commands.iter().any(|command| command.starts_with("useradd ") && command.contains(OWNERSHIP_MARKER)),
        "first provisioning must mark the runtime identity it creates: {commands:?}"
    );
    Ok(())
}

#[tokio::test]
async fn repeat_site_setup_reuses_a_marked_runtime_identity() -> Result<()> {
    let site = site_runtime("atlas")?;
    let connector = Arc::new(RecordingConnector::default());
    {
        let mut responses = connector.responses.lock().unwrap_or_else(|error| error.into_inner());
        responses.push(("cut -d: -f1".to_owned(), runtime_identity().line()));
        responses.push(("cat /etc/group".to_owned(), "atlas:x:997:\n".to_owned()));
        responses.push((
            site.context.paths.site_root.clone(),
            "user=root group=root mode=drwx------ atime=0 mtime=0 ctime=0 size=4096 atlas".to_owned(),
        ));
    }

    run_site_setup(&site, &connector).await?;

    let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    assert!(!commands.iter().any(|command| command.starts_with("useradd ")), "{commands:?}");
    assert!(!commands.iter().any(|command| command.starts_with("groupadd ")), "{commands:?}");
    Ok(())
}

#[tokio::test]
async fn reprovisioning_reuses_a_marked_runtime_identity_after_site_registration_is_removed() -> Result<()> {
    let site = site_runtime("atlas")?;
    let connector = Arc::new(RecordingConnector::default());
    {
        let mut responses = connector.responses.lock().unwrap_or_else(|error| error.into_inner());
        responses.push(("cut -d: -f1".to_owned(), runtime_identity().line()));
        responses.push(("cat /etc/group".to_owned(), "atlas:x:997:\n".to_owned()));
        // The site registration directory is absent after site deletion, while
        // the marked runtime account remains on the host.
    }

    run_site_setup(&site, &connector).await?;

    let commands = connector.commands.lock().unwrap_or_else(|error| error.into_inner());
    assert!(!commands.iter().any(|command| command.starts_with("useradd ")), "{commands:?}");
    assert!(!commands.iter().any(|command| command.starts_with("groupadd ")), "{commands:?}");

    let site_root = site.context.paths.site_root.as_str();
    let targets_site_root = |program: &str, required: &[&str]| {
        commands.iter().any(|command| {
            let tokens = command.split_whitespace().collect::<Vec<_>>();
            tokens.first().copied() == Some(program)
                && tokens.last().copied() == Some(site_root)
                && required.iter().all(|required| tokens.contains(required))
        })
    };
    assert!(
        targets_site_root("mkdir", &["-p"]),
        "reprovisioning must recreate the site registration directory: {commands:?}"
    );
    assert!(
        targets_site_root("chown", &["root:root"]),
        "the site registration directory must remain root-owned: {commands:?}"
    );
    assert!(
        targets_site_root("chmod", &["700"]),
        "the site registration directory must be private to root: {commands:?}"
    );
    Ok(())
}

#[tokio::test]
async fn site_setup_refuses_an_existing_group_without_any_registered_site() -> Result<()> {
    let site = site_runtime("atlas")?;
    let connector = Arc::new(RecordingConnector::default());
    connector
        .responses
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .push(("cat /etc/group".to_owned(), "atlas:x:997:\n".to_owned()));

    let error = site_setup_fails(&site, &connector).await?;

    assert!(error.contains("Refusing to adopt existing group 'atlas'"), "{error}");
    Ok(())
}

#[tokio::test]
async fn site_setup_refuses_a_registered_account_that_is_not_a_runtime_identity() -> Result<()> {
    let site = site_runtime("atlas")?;
    let connector = Arc::new(RecordingConnector::default());
    {
        let mut responses = connector.responses.lock().unwrap_or_else(|error| error.into_inner());
        responses.push((
            "cut -d: -f1".to_owned(),
            PasswdEntry {
                user: "atlas",
                uid: 1001,
                gid: 1001,
                comment: "",
                home: "/home/alex",
                shell: "/bin/bash",
                group: "atlas",
                groups: "atlas",
            }
            .line(),
        ));
        responses.push(("cat /etc/group".to_owned(), "atlas:x:1001:\n".to_owned()));
        responses.push((
            site.context.paths.site_root.clone(),
            "user=root group=root mode=drwx------ atime=0 mtime=0 ctime=0 size=4096 atlas".to_owned(),
        ));
    }

    let error = site_setup_fails(&site, &connector).await?;

    assert!(error.contains("Refusing to adopt existing user 'atlas'"), "{error}");
    Ok(())
}

#[tokio::test]
async fn site_setup_refuses_a_runtime_identity_with_privileged_group_membership() -> Result<()> {
    let site = site_runtime("atlas")?;
    let connector = Arc::new(RecordingConnector::default());
    let identity = PasswdEntry { groups: "atlas docker", ..runtime_identity() };
    {
        let mut responses = connector.responses.lock().unwrap_or_else(|error| error.into_inner());
        responses.push(("cut -d: -f1".to_owned(), identity.line()));
        responses.push(("cat /etc/group".to_owned(), "atlas:x:997:\n".to_owned()));
        responses.push((
            site.context.paths.site_root.clone(),
            "user=root group=root mode=drwx------ atime=0 mtime=0 ctime=0 size=4096 atlas".to_owned(),
        ));
    }

    let error = site_setup_fails(&site, &connector).await?;

    assert!(error.contains("privileged group 'docker'"), "{error}");
    Ok(())
}

#[tokio::test]
async fn site_setup_refuses_a_registered_account_with_superuser_ids() -> Result<()> {
    let site = site_runtime("atlas")?;
    let connector = Arc::new(RecordingConnector::default());
    let identity = PasswdEntry { uid: 0, gid: 0, ..runtime_identity() };
    {
        let mut responses = connector.responses.lock().unwrap_or_else(|error| error.into_inner());
        responses.push(("cut -d: -f1".to_owned(), identity.line()));
        responses.push(("cat /etc/group".to_owned(), "root:x:0:\n".to_owned()));
        responses.push((
            site.context.paths.site_root.clone(),
            "user=root group=root mode=drwx------ atime=0 mtime=0 ctime=0 size=4096 atlas".to_owned(),
        ));
    }

    let error = site_setup_fails(&site, &connector).await?;

    assert!(error.contains("resolves to the superuser"), "{error}");
    Ok(())
}
