use anyhow::Result;
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::paths;
use bonesinfra::ProvisioningContext;
use bonesinfra::manifest::{ArtifactKind, RemoteEntry, obsolete_deletion_plan};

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

// Obsolete cleanup must recognize undeclared files and links belonging to the current project's nginx, systemd, and configuration paths, sort them into a deletion plan, mark them obsolete, and stop the old worker unit. The exact artifact list and service assertion protect stale project resources from being orphaned without sweeping in unrelated host state.
#[test]
fn obsolete_plan_reports_undeclared_project_units_and_configuration() -> Result<()> {
    let (context, _) = context()?;
    let entries = vec![
        entry("/etc/systemd/system/example-oldworker.service", ArtifactKind::File),
        entry("/etc/systemd/system/example.target.requires/example-oldworker.service", ArtifactKind::Link),
        entry("/srv/conf/example/nginx.conf.old", ArtifactKind::File),
        entry("/etc/nginx/sites-available/example-legacy.conf", ArtifactKind::Link),
    ];

    let plan = obsolete_deletion_plan(&context, &entries)?;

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

// Obsolete discovery must exclude resources still declared by the active site, including nginx and tunnel configuration, backup data and scheduling, control-plane snapshots, shared environment files, and certificate lineages. Empty artifact and service plans protect current configuration, recoverability, and other certificate consumers from deletion during stale-artifact cleanup.
#[test]
fn obsolete_plan_keeps_declared_tunnel_backup_control_plane_and_shared_material() -> Result<()> {
    let (context, _) = context()?;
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

    let plan = obsolete_deletion_plan(&context, &entries)?;

    assert!(plan.artifacts.is_empty(), "{:?}", plan.artifacts);
    assert!(plan.services.is_empty());
    Ok(())
}

// Artifacts belonging to other projects, unrelated system services and default nginx configuration, `/etc/passwd`, or ordinary web content must not enter the current site's obsolete plan. The empty result protects host-wide and neighboring-site resources from an overly broad ownership match.
#[test]
fn obsolete_plan_ignores_unrelated_host_artifacts_and_other_projects() -> Result<()> {
    let (context, _) = context()?;
    let entries = vec![
        entry(format!("{}/nginx.service", paths::ETC_SYSTEMD_SYSTEM), ArtifactKind::File),
        entry("/etc/systemd/system/other-oldworker.service", ArtifactKind::File),
        entry("/etc/nginx/sites-available/other.conf", ArtifactKind::File),
        entry("/etc/nginx/sites-enabled/default", ArtifactKind::Link),
        entry(paths::ETC_PASSWD, ArtifactKind::File),
        entry("/var/www/example/index.html", ArtifactKind::File),
    ];

    let plan = obsolete_deletion_plan(&context, &entries)?;

    assert!(plan.artifacts.is_empty(), "{:?}", plan.artifacts);
    Ok(())
}

// Even beneath a managed project configuration path, directories must never be selected for obsolete deletion. The empty plan for a legacy directory protects against recursive removal of unknown contents and limits obsolete cleanup to explicitly safe file and link entries.
#[test]
fn obsolete_plan_never_removes_directories_even_inside_a_managed_path() -> Result<()> {
    let (context, _) = context()?;
    let entries = vec![entry("/srv/conf/example/legacy-directory", ArtifactKind::Directory)];

    let plan = obsolete_deletion_plan(&context, &entries)?;

    assert!(plan.artifacts.is_empty(), "{:?}", plan.artifacts);
    Ok(())
}
