use anyhow::Result;
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::paths;
use bonesinfra::ProvisioningContext;
use bonesinfra::manifest::{ArtifactKind, DeletionPlan, RemoteEntry, obsolete_deletion_plan};

fn context() -> Result<(ProvisioningContext, tempfile::TempDir)> {
    let mut config = Bones::for_site("example");
    config.host = "server.example.com".to_owned();
    config.runtime.template = "laravel".to_owned();
    config.backup.passphrase = "retained".to_owned();
    let project = tempfile::tempdir()?;
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    Ok((ProvisioningContext::from_bones(&config)?, project))
}

fn entry(path: impl Into<String>, kind: ArtifactKind) -> RemoteEntry {
    RemoteEntry { path: path.into(), kind }
}

#[test]
fn obsolete_plan_reports_undeclared_project_units_and_configuration() -> Result<()> {
    let (context, project) = context()?;
    let entries = vec![
        entry("/etc/systemd/system/example-oldworker.service", ArtifactKind::File),
        entry("/etc/systemd/system/example.target.requires/example-oldworker.service", ArtifactKind::Link),
        entry("/srv/conf/example/nginx.conf.old", ArtifactKind::File),
        entry("/etc/nginx/sites-available/example-legacy.conf", ArtifactKind::Link),
    ];

    let plan = obsolete_deletion_plan(&context, project.path(), &entries)?;

    let paths = plan.artifacts.iter().map(|artifact| artifact.path.as_str()).collect::<Vec<_>>();
    assert_eq!(
        paths,
        vec![
            "/etc/nginx/sites-available/example-legacy.conf",
            "/etc/systemd/system/example-oldworker.service",
            "/etc/systemd/system/example.target.requires/example-oldworker.service",
            "/srv/conf/example/nginx.conf.old",
        ]
    );
    assert!(plan.artifacts.iter().all(|artifact| artifact.owner == "obsolete"));
    assert!(plan.services.iter().any(|service| service.unit == "example-oldworker.service"));
    Ok(())
}

#[test]
fn obsolete_plan_keeps_declared_tunnel_backup_control_plane_and_shared_material() -> Result<()> {
    let (context, project) = context()?;
    let entries = vec![
        entry(context.paths.nginx_site_available.clone(), ArtifactKind::File),
        entry(context.paths.nginx_site_enabled.clone(), ArtifactKind::Link),
        entry(context.paths.systemd_cloudflared_service.clone(), ArtifactKind::File),
        entry(context.paths.nginx_cloudflared_site_available.clone(), ArtifactKind::File),
        entry(context.paths.backup_repository.clone(), ArtifactKind::Directory),
        entry(context.paths.backup_passphrase_file.clone(), ArtifactKind::File),
        entry(context.paths.backup_cron_file.clone(), ArtifactKind::File),
        entry(format!("{}/config.ron", context.paths.conf_root), ArtifactKind::File),
        entry(format!("{}/{}", context.paths.conf_root, paths::CONTROL_PLANE_PREVIOUS_SNAPSHOT), ArtifactKind::File),
        entry(format!("{}/.env", context.paths.shared), ArtifactKind::File),
        entry(format!("/etc/letsencrypt/live/{}/fullchain.pem", context.domain), ArtifactKind::Link),
    ];

    let plan = obsolete_deletion_plan(&context, project.path(), &entries)?;

    assert!(plan.artifacts.is_empty(), "{:?}", plan.artifacts);
    assert!(plan.services.is_empty());
    Ok(())
}

#[test]
fn obsolete_plan_ignores_unrelated_host_artifacts_and_other_projects() -> Result<()> {
    let (context, project) = context()?;
    let entries = vec![
        entry(format!("{}/nginx.service", paths::ETC_SYSTEMD_SYSTEM), ArtifactKind::File),
        entry("/etc/systemd/system/other-oldworker.service", ArtifactKind::File),
        entry("/etc/nginx/sites-available/other.conf", ArtifactKind::File),
        entry("/etc/nginx/sites-enabled/default", ArtifactKind::Link),
        entry(paths::ETC_PASSWD, ArtifactKind::File),
        entry("/var/www/example/index.html", ArtifactKind::File),
    ];

    let plan = obsolete_deletion_plan(&context, project.path(), &entries)?;

    assert!(plan.artifacts.is_empty(), "{:?}", plan.artifacts);
    Ok(())
}

#[test]
fn obsolete_plan_never_removes_directories_even_inside_a_managed_path() -> Result<()> {
    let (context, project) = context()?;
    let entries = vec![entry("/srv/conf/example/legacy-directory", ArtifactKind::Directory)];

    let plan = obsolete_deletion_plan(&context, project.path(), &entries)?;

    assert!(plan.artifacts.is_empty(), "{:?}", plan.artifacts);
    Ok(())
}

#[test]
fn obsolete_plan_round_trips_through_persisted_json() -> Result<()> {
    let (context, project) = context()?;
    let entries = vec![entry("/etc/systemd/system/example-oldworker.service", ArtifactKind::File)];

    let plan = obsolete_deletion_plan(&context, project.path(), &entries)?;

    assert_eq!(DeletionPlan::parse(&plan.to_json()?, &context)?, plan);
    Ok(())
}
