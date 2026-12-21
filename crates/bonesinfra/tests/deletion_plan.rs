use anyhow::Result;
use bonesdeploy_core::config::Bones;
use bonesdeploy_core::paths;
use bonesinfra::ProvisioningContext;
use bonesinfra::manifest::{ArtifactKind, DeletionArtifact, DeletionPlan, DeletionService};

fn context() -> Result<(ProvisioningContext, tempfile::TempDir)> {
    let mut config = Bones::for_site("example");
    config.host = "server.example.com".to_owned();
    config.runtime.template = "laravel".to_owned();
    config.backup.passphrase = "retained".to_owned();
    let project = tempfile::tempdir()?;
    bonesinfra::materialize_project_artifacts(project.path(), &config.runtime)?;
    Ok((ProvisioningContext::from_bones(&config)?, project))
}

// Resolving deletion for a configured site must retain the backup repository and passphrase while removing the backup schedule and tunnel-owned artifacts and services. These inclusion and exclusion assertions protect recoverability and secrets from destructive cleanup while ensuring the site's tunnel cannot remain running or leave configuration behind.
#[test]
fn deletion_plan_keeps_backup_data_and_includes_tunnel_cleanup() -> Result<()> {
    let (context, _) = context()?;
    let plan = DeletionPlan::resolve(&context)?;

    assert!(!plan.artifacts.iter().any(|artifact| artifact.path == context.paths.backup_repository));
    assert!(!plan.artifacts.iter().any(|artifact| artifact.path == context.paths.backup_passphrase_file));
    assert!(plan.artifacts.iter().any(|artifact| artifact.path == context.paths.backup_cron_file));
    assert!(plan.artifacts.iter().any(|artifact| artifact.owner == "tunnel"));
    assert!(plan.services.iter().any(|service| service.unit == "example-cloudflared.service"));
    Ok(())
}

// Re-parsing a persisted deletion plan must reject unknown fields, artifacts outside the approved managed paths such as `/etc/passwd`, and services not owned by the site. These validation failures protect the trust boundary between stored plan data and host mutation, preventing tampered or stale plans from stopping arbitrary services or deleting sensitive files.
#[test]
fn persisted_plan_rejects_unknown_fields_unsafe_paths_and_services() -> Result<()> {
    let (context, _project) = context()?;
    let unknown = r#"{"artifacts":[],"services":[],"extra":true}"#;
    assert!(DeletionPlan::parse(unknown, &context).is_err());

    let unsafe_path = DeletionPlan {
        artifacts: vec![DeletionArtifact {
            name: "bad".to_owned(),
            path: paths::ETC_PASSWD.to_owned(),
            kind: ArtifactKind::File,
            owner: "bad".to_owned(),
        }],
        services: Vec::new(),
    };
    assert!(DeletionPlan::parse(&unsafe_path.to_json()?, &context).is_err());

    let unsafe_service = DeletionPlan {
        artifacts: Vec::new(),
        services: vec![DeletionService {
            name: "bad".to_owned(),
            unit: "nginx.service".to_owned(),
            owner: "bad".to_owned(),
        }],
    };
    assert!(DeletionPlan::parse(&unsafe_service.to_json()?, &context).is_err());
    Ok(())
}

// A resolved plan must survive JSON serialization and revalidation without changing its artifacts or services. The equality assertion protects saved deletion work from corruption or semantic drift before a later execution resumes.
#[test]
fn persisted_plan_round_trips_after_revalidation() -> Result<()> {
    let (context, _) = context()?;
    let plan = DeletionPlan::resolve(&context)?;

    assert_eq!(DeletionPlan::parse(&plan.to_json()?, &context)?, plan);
    Ok(())
}
