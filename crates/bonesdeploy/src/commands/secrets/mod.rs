use std::env;
use std::fs::{self, OpenOptions, Permissions};
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};
use bonesdeploy_core::framework::render_environment_example;
use bonesdeploy_core::names;

use crate::assets::frameworks::FrameworkPackage;
use crate::config;
use crate::infra::{self, ssh};
use crate::ui::output;
use bonesdeploy_core::config as shared_config;
use bonesdeploy_core::config::parse_port;
use bonesdeploy_core::paths;

mod environment;
pub mod gpg;

fn environment_to_push(plaintext: &str) -> Result<&str> {
    shared_config::validate_dotenv(plaintext)?;
    Ok(plaintext)
}

pub fn init() -> Result<()> {
    if !Path::new(paths::LOCAL_INFRA_DIR).is_dir() {
        bail!("Missing infra/ directory\n\n{}", output::next_step("bonesdeploy init"));
    }

    let cfg = config::load(Path::new(paths::CONFIG_FILE))?;
    initialize_defaults(&cfg)?;

    println!("{} Secrets initialized.", output::success_marker());
    println!();
    println!("{}", output::next_step("bonesdeploy secrets edit"));
    Ok(())
}

pub fn initialize_defaults(cfg: &config::Bones) -> Result<()> {
    let encrypted_path = Path::new(paths::LOCAL_INFRA_ENV_SECRET);
    if encrypted_path.is_file() {
        return Ok(());
    }

    let mut effective_config = cfg.clone();
    shared_config::apply_derived_defaults(&mut effective_config);
    let loaded = config::load_local(Path::new(paths::CONFIG_FILE))?;
    let framework_environment = installed_framework_environment(&effective_config)?;
    let shared = paths::joined(&config::project_root(&effective_config), paths::SHARED_DIR);
    let local_env_path = framework_environment.merge_missing_keys_into_local.then_some(Path::new(paths::DOT_ENV));
    let plaintext = environment::prepare(local_env_path, &framework_environment.content, &loaded, &shared)?;

    gpg::ensure_installed()?;
    let key_fingerprint = gpg::ensure_project_key(&cfg.project_name)?;
    fs::create_dir_all(paths::LOCAL_INFRA_SECRETS_DIR)
        .with_context(|| format!("Failed to create {}", paths::LOCAL_INFRA_SECRETS_DIR))?;

    let temp_path = create_temp_edit_path()?;
    fs::write(&temp_path, plaintext)
        .with_context(|| format!("Failed to write default secrets to {}", temp_path.display()))?;
    fs::set_permissions(&temp_path, Permissions::from_mode(0o600))?;

    let encrypted_result = gpg::run(&[
        "--batch",
        "--yes",
        "--output",
        encrypted_path.to_str().ok_or_else(|| anyhow::anyhow!("Invalid encrypted path"))?,
        "--encrypt",
        "--recipient",
        &key_fingerprint,
        temp_path.to_str().ok_or_else(|| anyhow::anyhow!("Invalid temp path"))?,
    ]);
    let cleanup_result = fs::remove_file(&temp_path);
    encrypted_result?;
    cleanup_result.with_context(|| format!("Failed to remove temporary secrets file {}", temp_path.display()))?;
    fs::set_permissions(encrypted_path, Permissions::from_mode(0o640))?;
    Ok(())
}

struct FrameworkEnvironment {
    content: String,
    merge_missing_keys_into_local: bool,
}

fn installed_framework_environment(config: &config::Bones) -> Result<FrameworkEnvironment> {
    let framework_id =
        config.framework.as_ref().map_or(config.runtime.template.as_str(), |framework| framework.id.as_str());
    // Laravel uses its embedded example as the production source of truth, so
    // existing local paths are not copied into the local `.env`. Other
    // frameworks keep the previous installed-example behavior.
    let (content, merge_missing_keys_into_local) = if framework_id == shared_config::LARAVEL_TEMPLATE {
        let content = FrameworkPackage::built_in(framework_id)?.asset_text(names::ENV_EXAMPLE)?.unwrap_or_default();
        (content, false)
    } else {
        let path = Path::new(paths::LOCAL_INFRA_FRAMEWORK_ENV_EXAMPLE);
        let content = if path.is_file() {
            fs::read_to_string(path).with_context(|| format!("Failed to read {}", path.display()))?
        } else {
            String::new()
        };
        (content, true)
    };
    let site_url =
        if config.domain.is_empty() { String::new() } else { format!("{}{}", names::HTTPS_PREFIX, config.domain) };
    let shared = paths::joined(&config::project_root(config), paths::SHARED_DIR);
    Ok(FrameworkEnvironment {
        content: render_environment_example(&content, &config.project_name, &shared, &site_url),
        merge_missing_keys_into_local,
    })
}

pub fn edit() -> Result<()> {
    gpg::ensure_installed()?;

    let cfg = config::load(Path::new(paths::CONFIG_FILE))?;
    let key_fingerprint = gpg::ensure_project_key(&cfg.project_name)?;

    let encrypted_path = Path::new(paths::LOCAL_INFRA_ENV_SECRET);

    if let Some(parent) = encrypted_path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("Failed to create {}", parent.display()))?;
    }

    let temp_path = create_temp_edit_path()?;

    if encrypted_path.is_file() {
        gpg::run(&[
            "--batch",
            "--yes",
            "--decrypt",
            "--output",
            temp_path.to_str().ok_or_else(|| anyhow::anyhow!("Invalid temp path"))?,
            encrypted_path.to_str().ok_or_else(|| anyhow::anyhow!("Invalid encrypted path"))?,
        ])?;
    }

    let edit_result = open_editor(&temp_path);
    let encrypt_result = if edit_result.is_ok() {
        gpg::run(&[
            "--batch",
            "--yes",
            "--output",
            encrypted_path.to_str().ok_or_else(|| anyhow::anyhow!("Invalid encrypted path"))?,
            "--encrypt",
            "--recipient",
            &key_fingerprint,
            temp_path.to_str().ok_or_else(|| anyhow::anyhow!("Invalid temp path"))?,
        ])
    } else {
        Ok(())
    };

    let cleanup_result = fs::remove_file(&temp_path);

    edit_result?;
    encrypt_result?;
    if let Err(error) = cleanup_result
        && error.kind() != ErrorKind::NotFound
    {
        eprintln!("Warning: could not remove temporary secret file: {}", temp_path.display());
    }

    println!("{} Secrets updated.", output::success_marker());
    println!();
    println!("{}", output::next_step("bonesdeploy secrets push"));
    Ok(())
}

pub async fn push() -> Result<()> {
    gpg::ensure_installed()?;

    let cfg = config::load(Path::new(paths::CONFIG_FILE))?;
    let encrypted_path = Path::new(paths::LOCAL_INFRA_ENV_SECRET);
    if !encrypted_path.is_file() {
        bail!("Missing encrypted secrets\n\n{}", output::next_step("bonesdeploy secrets edit"));
    }

    let plaintext =
        String::from_utf8(gpg::decrypt(encrypted_path)?).context("Decrypted secrets are not valid UTF-8")?;
    let environment = environment_to_push(&plaintext)?;

    let ssh_user = config::bootstrap_ssh_user(&cfg);
    let port = parse_port(&cfg.port)?;
    let session = ssh::SshTransport::connect_as(&ssh_user, &cfg.host, port).await?;
    let command = infra::shared_install_environment_command(&cfg.project_name);
    let push_result = session.run_cmd_with_stdin(&command, environment.as_bytes()).await;
    let close_result = session.close().await;
    push_result?;
    close_result.context("Failed to close the SSH session")?;
    println!("{} Secrets pushed.", output::success_marker());
    Ok(())
}

pub async fn production_secrets_exist(cfg: &config::Bones) -> Result<bool> {
    let ssh_user = config::bootstrap_ssh_user(cfg);
    let port = parse_port(&cfg.port)?;
    let session = ssh::SshTransport::connect_as(&ssh_user, &cfg.host, port).await?;
    let target = Path::new(&cfg.project_root).join(paths::SHARED_DIR).join(paths::DOT_ENV);
    let command = format!(
        "if test -f {}; then printf present; else printf missing; fi",
        ssh::shell_quote(&target.display().to_string())
    );
    let result = session.run_cmd(&command).await;
    session.close().await?;
    Ok(result?.trim() == "present")
}

fn open_editor(path: &Path) -> Result<()> {
    let editor = env::var("EDITOR")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| anyhow::anyhow!("$EDITOR is not set. Set it before running `bonesdeploy secrets edit`."))?;

    let status = Command::new("sh")
        .arg("-c")
        .arg("${EDITOR:?EDITOR is not set} \"$1\"")
        .arg("sh")
        .arg(path)
        .env("EDITOR", editor)
        .status()
        .context("Failed to launch editor")?;

    if !status.success() {
        bail!("Editor exited with status {status}");
    }

    Ok(())
}

fn create_temp_edit_path() -> Result<PathBuf> {
    let nonce = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |duration| duration.as_nanos());
    let path = env::temp_dir().join(format!("bonesdeploy-env-{}-{nonce}", process::id()));

    OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .with_context(|| format!("Failed to create temp file {}", path.display()))?;

    Ok(path)
}
