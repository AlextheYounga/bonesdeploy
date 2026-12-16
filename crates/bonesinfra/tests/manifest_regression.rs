use anyhow::{Result, anyhow};
use bonesinfra::manifest::{
    ArtifactKind, ArtifactState, ManifestReport, ManifestStrategy, ResolvedArtifact, ResolvedService,
    verify_not_regressed,
};

fn report(entries: Vec<(&str, ArtifactState)>, services: Vec<(&str, bool)>) -> ManifestReport {
    ManifestReport {
        strategy: ManifestStrategy {
            framework: "static".to_owned(),
            mode: "static".to_owned(),
            backend: "native".to_owned(),
            ssl: false,
        },
        entries: entries
            .into_iter()
            .map(|(path, state)| ResolvedArtifact {
                name: path.to_owned(),
                path: path.to_owned(),
                kind: ArtifactKind::File,
                owner: "runtime".to_owned(),
                state,
                actual_kind: None,
            })
            .collect(),
        managed_services: services
            .into_iter()
            .map(|(unit, running)| ResolvedService {
                name: unit.to_owned(),
                unit: unit.to_owned(),
                owner: "runtime".to_owned(),
                running,
                enabled: running,
            })
            .collect(),
        compose: None,
    }
}

#[test]
fn present_artifact_that_disappears_fails_verification() -> Result<()> {
    let before = report(vec![("/etc/systemd/system/atlas-nginx.service", ArtifactState::Present)], vec![]);
    let after = report(vec![("/etc/systemd/system/atlas-nginx.service", ArtifactState::Missing)], vec![]);

    let error = verify_not_regressed(&before, &after).err().ok_or_else(|| anyhow!("regression must fail"))?;

    let message = format!("{error:#}");
    assert!(message.contains("atlas-nginx.service"), "{message}");
    assert!(message.contains("rerun `bonesdeploy site rebuild`"), "{message}");
    Ok(())
}

#[test]
fn artifact_that_appears_during_the_operation_is_not_a_regression() -> Result<()> {
    let before = report(vec![("/srv/conf/atlas/nginx.conf", ArtifactState::Missing)], vec![]);
    let after = report(vec![("/srv/conf/atlas/nginx.conf", ArtifactState::Present)], vec![]);

    verify_not_regressed(&before, &after)?;
    Ok(())
}

#[test]
fn service_that_stops_fails_verification() -> Result<()> {
    let before = report(vec![], vec![("atlas-nginx.service", true)]);
    let after = report(vec![], vec![("atlas-nginx.service", false)]);

    let error = verify_not_regressed(&before, &after).err().ok_or_else(|| anyhow!("stopped service must fail"))?;

    let message = format!("{error:#}");
    assert!(message.contains("atlas-nginx.service"), "{message}");
    assert!(message.contains("not restored automatically"), "{message}");
    Ok(())
}

#[test]
fn services_that_were_already_stopped_or_newly_started_pass_verification() -> Result<()> {
    let before = report(vec![], vec![("atlas-queue.service", false)]);
    let after = report(vec![], vec![("atlas-queue.service", false), ("atlas-nginx.service", true)]);

    verify_not_regressed(&before, &after)?;
    Ok(())
}
