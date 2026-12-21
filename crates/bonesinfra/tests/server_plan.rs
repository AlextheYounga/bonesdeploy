use bonesdeploy_core::{names, paths};

use std::fs;
use std::path::Path;

use anyhow::Result;
use bonesdeploy_core::config::Bones;
use bonesinfra::provisioning::prepare_server_setup;
use bonesinfra::{ProvisioningRuntime, ServerContext, TemplateResolver};

const TEMPLATES: &[&str] = &[
    paths::TEMPLATE_MODPROBE_DISABLE_ALGIF,
    paths::TEMPLATE_FAIL2BAN_JAIL_LOCAL,
    paths::TEMPLATE_UNATTENDED_UPGRADES_20,
    paths::TEMPLATE_UNATTENDED_UPGRADES_50,
    paths::TEMPLATE_SCRIPTS_COPY_SSH_AUTHORIZED_KEYS,
    paths::TEMPLATE_SCRIPTS_INSTALL_BONESREMOTE,
    paths::TEMPLATE_SSHD_ROOT_LOGIN,
    paths::TEMPLATE_SUDOERS_BONESDEPLOY,
    names::ETCKEEPER_TEMPLATE,
];

fn write_templates(project: &Path) -> Result<()> {
    for path in TEMPLATES {
        let target = project.join(paths::LOCAL_INFRA_TEMPLATES_DIR).join(path);
        fs::create_dir_all(target.parent().ok_or_else(|| anyhow::anyhow!("template has no parent"))?)?;
        fs::write(target, "{{ ssh_port }}{{ bonesremote_version }}{{ message }}")?;
    }
    Ok(())
}

// Verifies the production server baseline from host validation through AppArmor, firewall, fail2ban, deploy-user, SSH,
// bonesremote, and sudoers setup, ending with etckeeper. Phase and chain inspections prove package and configuration
// work can run concurrently while the final record waits for both, protecting complete and correctly ordered host
// hardening.
#[test]
fn server_setup_plan_covers_the_baseline_and_finishes_with_etckeeper() -> Result<()> {
    let project = tempfile::tempdir()?;
    write_templates(project.path())?;
    let mut config = Bones::for_site("example");
    config.host = "server.example.com".to_owned();
    config.ssh_user = "root".to_owned();
    config.port = "2222".to_owned();
    let server = ServerContext::from_bones(&config)?;
    let runtime = ProvisioningRuntime::new(&server)?;

    let plan = prepare_server_setup(&server, &runtime, &TemplateResolver::new(project.path()), "1.2.3")?;
    let names = plan.operation_names();

    assert_eq!(names.first().map(String::as_str), Some("Validate supported production host"));
    assert!(names.iter().any(|name| name == "Install setup apt packages"));
    for expected in [
        "Ensure apparmor service is enabled and started",
        "Apply UFW configuration",
        "Install fail2ban jail.local",
        "Ensure deploy user exists",
        "Disable password login for root",
        "Install bonesremote binary",
        "Install BonesDeploy sudoers drop-in",
    ] {
        assert!(names.iter().any(|name| name == expected), "missing {expected}");
    }
    assert_eq!(names.last().map(String::as_str), Some(names::ETCKEEPER_RECORD_OPERATION));

    let phases = plan.phases();
    let locate = |operation_name: &str| -> Option<(usize, usize)> {
        phases.iter().enumerate().find_map(|(phase_index, chains)| {
            chains.iter().enumerate().find_map(|(chain_index, chain)| {
                let deploy = chain.deploy();
                let present = deploy
                    .plan()
                    .operations
                    .iter()
                    .filter_map(|operation| deploy.operation(&operation.id))
                    .any(|operation| operation.display_name() == operation_name);
                present.then_some((phase_index, chain_index))
            })
        })
    };
    let packages = locate("Install setup apt packages")
        .ok_or_else(|| anyhow::anyhow!("package installation operation missing from server plan"))?;
    let configuration = locate("Ensure deploy user exists")
        .ok_or_else(|| anyhow::anyhow!("configuration operation missing from server plan"))?;
    let record = locate(names::ETCKEEPER_RECORD_OPERATION)
        .ok_or_else(|| anyhow::anyhow!("etckeeper record operation missing from server plan"))?;

    assert_eq!(packages.0, configuration.0, "package and configuration chains should run concurrently");
    assert_ne!(packages.1, configuration.1, "package and configuration must be independent chains");
    assert!(
        packages.0 < record.0 && configuration.0 < record.0,
        "the etckeeper record must wait for both the package and configuration chains"
    );
    Ok(())
}
