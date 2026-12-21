use bonesdeploy::config::{Bones, load, write_local_environment, write_project_config};
use bonesdeploy_core::config::RuntimeBackend;
use bonesdeploy_core::framework;
use bonesdeploy_core::paths;

use std::fs;

use anyhow::Result;

fn sample_config(project_name: &str) -> Bones {
    let mut config = Bones::default();
    config.project_name = String::from(project_name);
    config.host = String::from("deploy.example.com");
    config.port = String::from("22");
    config.branch = String::from("master");
    config
}

// Writes a Next.js Docker configuration and local .env, then reloads the project through the production config path.
// Omitting SSL_ENABLED while retaining BONES_DOMAIN and BONES_EMAIL, together with the reloaded SSH, branch, framework,
// web-root, and Compose fields, establishes that environment generation and persistence preserve deployment settings.
// This prevents later commands from silently reverting to defaults or enabling SSL where it was not configured.
#[test]
fn write_local_environment_round_trips_dotenv_values() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join(paths::LEGACY_PROJECT_CONFIG_FILE);
    let env_path = temp.path().join(paths::DOT_ENV);
    let mut config = sample_config("phoenix");
    config.domain = String::from("app.example.com");
    config.email = String::from("ops@example.com");
    config.runtime.template = String::from("next");
    config.runtime.backend = RuntimeBackend::Docker;
    config.runtime.web_root = String::from("dist");
    let mut framework = framework::built_in::definition("next")?;
    framework.variants[0].web_root = "dist".into();
    config.framework = Some(framework);
    config.runtime.compose_port = Some(8080);
    config.runtime.compose_wait_timeout = 240;

    write_project_config(&config, &path)?;
    write_local_environment(&config, &env_path)?;
    let content = fs::read_to_string(&env_path)?;
    assert!(!content.contains("SSL_ENABLED"));
    assert!(content.contains("BONES_DOMAIN=app.example.com"));
    assert!(content.contains("BONES_EMAIL=ops@example.com"));
    let loaded = load(&path)?;
    assert_eq!(loaded.project_name, "phoenix");
    assert_eq!(loaded.ssh_user, "root");
    assert_eq!(loaded.host, "deploy.example.com");
    assert_eq!(loaded.port, "22");
    assert_eq!(loaded.branch, "master");
    assert_eq!(loaded.runtime.template, "next");
    assert_eq!(loaded.runtime.backend, RuntimeBackend::Docker);
    assert_eq!(loaded.runtime.web_root, "dist");
    assert_eq!(loaded.runtime.compose_port, Some(8080));
    assert_eq!(loaded.runtime.compose_wait_timeout, 240);
    Ok(())
}
