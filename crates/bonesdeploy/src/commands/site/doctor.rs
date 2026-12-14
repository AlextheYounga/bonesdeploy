use std::fs;
use std::path::Path;

use anyhow::Result;
use bonesdeploy_core::{build_contract::TARGET_PLATFORM_NAME, config::is_numbered_shell_script, paths};

use crate::build::native;
use crate::config;
use crate::infra::{self, git, ssh};
use crate::ui::output;

#[derive(Clone, Copy)]
enum Scope {
    /// Local and remote checks.
    All,
    /// Local checks only.
    Local,
    /// Remote checks without local build-toolchain probes.
    AfterSetup,
}

pub async fn run(local_only: bool, verbose: bool) -> Result<()> {
    let scope = if local_only { Scope::Local } else { Scope::All };
    run_with_pending(scope, verbose, true).await.map(|_| ())
}

/// Verifies the provisioned site after setup, leaving local Docker and builder
/// preparation to the just-in-time build.
pub(super) async fn run_after_setup(verbose: bool) -> Result<bool> {
    run_with_pending(Scope::AfterSetup, verbose, true).await
}

/// Verifies the site after a rebuild's switch, without synchronizing the
/// control-plane snapshot.
///
/// The rebuild already published the snapshot in its preflight, and the rebuild
/// holds the site's deployment lock until verification ends. A sync refuses to
/// run while that lock is held, so re-syncing here would make the rebuild fail
/// against its own lock.
pub(super) async fn run_after_switch(verbose: bool) -> Result<bool> {
    run_with_pending(Scope::AfterSetup, verbose, false).await
}

async fn run_with_pending(scope: Scope, verbose: bool, synchronize: bool) -> Result<bool> {
    println!("{} Checking deployment...", console::style("bonesdeploy site doctor").bold());

    let cfg = config::load(Path::new(paths::CONFIG_FILE)).ok();
    let mut issues = 0usize;
    let mut pending = false;

    issues += print_check("local project layout", check_local_layout(), Some(output::run_command("bonesdeploy init")));
    issues += print_check(
        "deployment scripts",
        check_deployment_scripts(),
        Some(String::from("rename it with a numeric prefix, like 01_build.sh")),
    );

    if cfg.is_some() && !matches!(scope, Scope::AfterSetup) {
        issues += print_check(
            "local Docker",
            check_local_docker(),
            Some(String::from("install and start Docker with Linux containers enabled")),
        );
        if cfg.as_ref().is_some_and(|config| config.runtime.backend.is_native()) {
            issues += print_check(
                "local builder image",
                check_local_builder_image(),
                Some(format!("run `docker pull --platform {TARGET_PLATFORM_NAME}` for the configured builder image")),
            );
            issues += print_check(
                "local target execution",
                check_local_target_execution(),
                Some(format!("install compatible Docker emulation for {TARGET_PLATFORM_NAME}")),
            );
            issues += print_check(
                "local build cache",
                check_local_cache(),
                Some(String::from("make the XDG cache directory writable")),
            );
        }
    }

    let local_branch_issue = cfg.as_ref().and_then(check_local_branch);
    issues +=
        print_check("deploy branch", local_branch_issue, cfg.as_ref().map(|c| format!("git checkout -b {}", c.branch)));

    if !matches!(scope, Scope::Local) {
        let (remote_issues, remote_pending) = check_remote(cfg.as_ref(), verbose, synchronize).await;
        issues += remote_issues;
        pending |= remote_pending;
    }

    if issues == 0 {
        println!();
        if pending {
            println!("{} Deployment has pending remote work.", output::pending_marker());
        } else {
            println!("{} All checks passed.", output::success_marker());
        }
        Ok(pending)
    } else {
        println!();
        let issue_word = if issues == 1 { "issue" } else { "issues" };
        anyhow::bail!("Doctor found {issues} {issue_word}.");
    }
}

async fn check_remote(cfg: Option<&config::Bones>, verbose: bool, synchronize: bool) -> (usize, bool) {
    match cfg {
        Some(cfg) => {
            let remote_ssh_issue = check_remote_ssh(cfg).await;
            let mut issues = print_check(
                "remote SSH",
                remote_ssh_issue.clone(),
                Some(String::from("check host, port, and SSH access.")),
            );
            if remote_ssh_issue.is_none() {
                let (remote_issue, pending) = check_remote_doctor(cfg, verbose, synchronize).await;
                // Remote failures carry their own findings and remediation;
                // do not add a generic command that may be wrong for the cause.
                issues += print_check("remote doctor", remote_issue, None);
                return (issues, pending);
            }
            (issues, false)
        }
        None => (
            print_failure(
                "remote SSH",
                "Missing root .env configuration",
                Some(output::run_command("bonesdeploy init")),
            ),
            false,
        ),
    }
}

fn print_check(label: &str, issue: Option<String>, next: Option<String>) -> usize {
    match issue {
        None => {
            println!("{} {label}", output::success_marker());
            0
        }
        Some(issue) => print_failure(label, &issue, next),
    }
}

fn print_failure(label: &str, issue: &str, next: Option<String>) -> usize {
    println!("{} {label}", output::failure_marker());
    let issue = issue.replace('\n', "\n  ");
    println!("  {issue}");
    if let Some(next) = next {
        println!("  Next: {next}");
    }
    1
}

fn check_local_layout() -> Option<String> {
    let old_layout = Path::new(paths::OLD_BONES_DIR);
    if fs::symlink_metadata(old_layout).is_ok() {
        return Some(String::from(
            "Old .bones layout detected; archive or remove .bones deliberately, then run `bonesdeploy init`",
        ));
    }

    let infra = Path::new(paths::LOCAL_INFRA_DIR);
    if !infra.is_dir() {
        return Some(String::from("Missing infra/ directory; run `bonesdeploy init`"));
    }

    let env_file = Path::new(paths::DOT_ENV);
    if !env_file.is_file() {
        return Some(String::from("Missing root .env; run `bonesdeploy init`"));
    }

    let config_file = Path::new(paths::CONFIG_FILE);
    if !config_file.is_file() {
        return Some(String::from("Missing infra/config.ron; run `bonesdeploy init`"));
    }

    if let Err(error) = config::load(config_file) {
        return Some(format!("Invalid project configuration: {error:#}"));
    }

    None
}

fn check_deployment_scripts() -> Option<String> {
    let deployment_dir = Path::new(paths::LOCAL_INFRA_DEPLOYMENT_DIR);
    if !deployment_dir.exists() {
        return None;
    }

    for subdir in ["build", "prepare"] {
        let scripts_dir = deployment_dir.join(subdir);
        if !scripts_dir.exists() {
            continue;
        }

        let entries = match fs::read_dir(&scripts_dir) {
            Ok(entries) => entries,
            Err(error) => return Some(format!("Cannot read {}: {error}", scripts_dir.display())),
        };
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(error) => return Some(format!("Cannot read an entry in {}: {error}", scripts_dir.display())),
            };
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if path.extension().is_none_or(|extension| extension != "sh") {
                continue;
            }
            if !is_numbered_shell_script(&name) {
                return Some(format!("Deployment script must use the NN_name.sh convention: {subdir}/{name}"));
            }
        }
    }

    None
}

fn check_local_branch(cfg: &config::Bones) -> Option<String> {
    check_local_branch_at(Path::new("."), cfg)
}

fn check_local_branch_at(repo: &Path, cfg: &config::Bones) -> Option<String> {
    if cfg.branch.is_empty() {
        return None;
    }
    git::resolve_branch_commit(repo, &cfg.branch)
        .map(|_| ())
        .err()
        .map(|error| format!("Unable to resolve local branch '{}' to an exact commit: {error}", cfg.branch))
}

fn check_local_docker() -> Option<String> {
    native::docker_available_linux().err().map(|error| error.to_string())
}

fn check_local_builder_image() -> Option<String> {
    match native::docker_image_available() {
        Ok(true) => None,
        Ok(false) => Some(String::from("Pinned local builder image is not available")),
        Err(error) => Some(error.to_string()),
    }
}

fn check_local_target_execution() -> Option<String> {
    native::probe_target_execution().err().map(|error| error.to_string())
}

fn check_local_cache() -> Option<String> {
    let cache = native::local_cache_path("doctor");
    let ancestor = cache.ancestors().find(|path| path.exists())?;
    if ancestor.is_dir() && !ancestor.metadata().is_ok_and(|metadata| metadata.permissions().readonly()) {
        None
    } else {
        Some(format!("Local build cache parent is unavailable: {}", ancestor.display()))
    }
}

async fn check_remote_ssh(cfg: &config::Bones) -> Option<String> {
    match ssh::SshTransport::connect(cfg).await {
        Ok(session) => {
            let _ = session.close().await;
            None
        }
        Err(error) => Some(format!("Cannot connect to remote\n  {error}")),
    }
}

async fn check_remote_doctor(cfg: &config::Bones, verbose: bool, synchronize: bool) -> (Option<String>, bool) {
    let session = match ssh::SshTransport::connect_privileged(cfg).await {
        Ok(session) => session,
        Err(error) => return (Some(format!("Cannot connect as privileged remote user\n  {error}")), false),
    };
    // Publishing the snapshot first lets the doctor validate the committed
    // configuration as synchronized. Callers that already synchronized skip it:
    // `config sync` refuses to run while the caller holds the site's deployment
    // lock, and the snapshot it would publish is already current.
    let outcome = async {
        if synchronize {
            infra::sync_control_plane(&session, cfg).await?;
        }
        let command = format!("bonesremote doctor --site {}", ssh::shell_quote(&cfg.project_name));
        session.run_cmd(&command).await
    };
    let result = outcome.await;
    let _ = session.close().await;

    match result {
        Ok(output) => {
            let pending = output::render_remote_doctor_output(&output, verbose);
            (None, pending)
        }
        Err(error) => (Some(format!("remote doctor failed\n  {error}")), false),
    }
}
