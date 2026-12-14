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
    home: &'a str,
    shell: &'a str,
    group: &'a str,
}

impl PasswdEntry<'_> {
    fn line(&self) -> String {
        let Self { user, uid, gid, home, shell, group } = self;
        format!("{user}:x:{uid}:{gid}::{home}:{shell}|{group}|{group}|Never logged in|!")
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
        PasswdEntry { user: "atlas", uid: 1000, gid: 1000, home: "/home/alex", shell: "/bin/bash", group: "atlas" }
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
            home: "/nonexistent",
            shell: "/usr/sbin/nologin",
            group: "atlas",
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
                home: "/nonexistent",
                shell: "/usr/sbin/nologin",
                group: "atlas",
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
