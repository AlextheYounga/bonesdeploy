//! `init` must keep the local `.env` values a developer relies on while
//! routing production values into the managed shared environment.

use std::fs;
use std::process::Command;

use crate::common::TestEnv;
use crate::support::managed_value;
use anyhow::Result;
use bonesdeploy_core::paths;

fn decrypt_production_environment(env: &TestEnv) -> Result<String> {
    let gpg_home = env.home().join(".local/share/bonesdeploy/gnupg");
    let encrypted = env.repo().join(paths::LOCAL_INFRA_ENV_SECRET);
    let output = Command::new("gpg")
        .arg("--homedir")
        .arg(gpg_home)
        .args(["--batch", "--yes", "--decrypt"])
        .arg(encrypted)
        .output()?;
    assert!(
        output.status.success(),
        "failed to decrypt production environment: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(String::from_utf8(output.stdout)?)
}

fn init_laravel_with_existing_local_environment(local: &str) -> Result<TestEnv> {
    let env = TestEnv::new()?;
    fs::write(env.repo().join(paths::DOT_ENV), local)?;
    let output = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--host",
        "deploy.example.com",
        "--template",
        "laravel",
    ])?;
    assert!(output.status.success(), "init failed: {}", String::from_utf8_lossy(&output.stderr));
    Ok(env)
}

// When a Laravel project already has a local `.env`, non-interactive `init` must retain
// developer-specific application settings rather than replace them with template defaults.
// This protects local URLs and names from being silently overwritten during setup, which would
// change the developer's running application. The assertions inspect the post-init `.env` for
// both original values and confirm that the default SQLite connection was not introduced.
#[test]
fn init_preserves_existing_application_environment_values() -> Result<()> {
    let env = TestEnv::new()?;
    fs::write(env.repo().join(paths::DOT_ENV), "APP_URL=https://local.example.test\nAPP_NAME=Existing application\n")?;

    let output = env.run(&[
        "init",
        "--non-interactive",
        "--project-name",
        "atlas",
        "--host",
        "deploy.example.com",
        "--template",
        "laravel",
    ])?;
    assert!(output.status.success(), "init failed: {}", String::from_utf8_lossy(&output.stderr));

    let dotenv = fs::read_to_string(env.repo().join(paths::DOT_ENV))?;
    assert!(dotenv.contains("APP_URL=https://local.example.test\n"));
    assert!(dotenv.contains("APP_NAME=Existing application\n"));
    assert!(!dotenv.contains("DB_CONNECTION=sqlite\n"));
    Ok(())
}

// `init` must separate developer-local Laravel paths from the managed production environment:
// existing local database and storage locations remain in `.env`, while the decrypted production
// secret points those resources at `/srv/sites/atlas/shared`. This prevents setup from breaking
// the developer's checkout while ensuring deployed workers share persistent data. The test also
// checks that production retains the database password and Redis setting, clears the local app
// key, and does not add `CACHE_PATH` or `UPLOADS_PATH`, covering both translation and filtering.
#[test]
fn existing_local_laravel_paths_stay_local_while_production_routes_them_to_shared() -> Result<()> {
    let local = "APP_ENV=local\n\
                 APP_KEY=base64:local-key\n\
                 DB_CONNECTION=sqlite\n\
                 DB_DATABASE=/home/developer/app/database/database.sqlite\n\
                 DB_PASSWORD=local-secret\n\
                 LARAVEL_STORAGE_PATH=/home/developer/app/storage\n\
                 VIEW_COMPILED_PATH=/home/developer/app/storage/framework/views\n\
                 CACHE_STORE=redis\n";
    let env = init_laravel_with_existing_local_environment(local)?;

    let local_after = fs::read_to_string(env.repo().join(paths::DOT_ENV))?;
    assert!(local_after.contains("DB_DATABASE=/home/developer/app/database/database.sqlite\n"));
    assert!(local_after.contains("LARAVEL_STORAGE_PATH=/home/developer/app/storage\n"));
    assert!(!local_after.contains("/srv/sites/atlas/shared"));

    let production = decrypt_production_environment(&env)?;
    assert!(production.contains("DB_DATABASE=/srv/sites/atlas/shared/database.sqlite\n"), "{production}");
    assert!(production.contains("LARAVEL_STORAGE_PATH=/srv/sites/atlas/shared/storage\n"), "{production}");
    assert!(
        production.contains("VIEW_COMPILED_PATH=/srv/sites/atlas/shared/storage/framework/views\n"),
        "{production}"
    );
    assert!(production.contains("DB_PASSWORD=local-secret\n"), "{production}");
    assert!(production.contains("CACHE_STORE=redis\n"), "{production}");
    assert!(production.contains("APP_KEY=\n"), "{production}");
    assert!(!production.contains("CACHE_PATH=") && !production.contains("UPLOADS_PATH="), "{production}");
    Ok(())
}

// For a Laravel app already configured with an external PostgreSQL database, `init` must carry
// the connection, host, database, username, and password into the encrypted production environment
// instead of replacing them with managed SQLite defaults. This keeps deployments connected to the
// intended external service while still allowing framework storage to use shared paths. The
// decrypted-secret assertions verify every database field and the shared storage path, and the
// absence of the shared SQLite database guards against an unintended backend switch.
#[test]
fn existing_local_laravel_external_database_is_preserved_in_production() -> Result<()> {
    let local = "APP_KEY=base64:local-key\n\
                 DB_CONNECTION=pgsql\n\
                 DB_HOST=db.example.com\n\
                 DB_DATABASE=atlas_production\n\
                 DB_USERNAME=atlas\n\
                 DB_PASSWORD=external-secret\n";
    let env = init_laravel_with_existing_local_environment(local)?;

    let production = decrypt_production_environment(&env)?;
    assert!(production.contains("DB_CONNECTION=pgsql\n"), "{production}");
    assert!(production.contains("DB_HOST=db.example.com\n"), "{production}");
    assert!(production.contains("DB_DATABASE=atlas_production\n"), "{production}");
    assert!(production.contains("DB_USERNAME=atlas\n"), "{production}");
    assert!(production.contains("DB_PASSWORD=external-secret\n"), "{production}");
    assert!(production.contains("LARAVEL_STORAGE_PATH=/srv/sites/atlas/shared/storage\n"), "{production}");
    assert!(!production.contains("/srv/sites/atlas/shared/database.sqlite"), "{production}");
    Ok(())
}

// A fresh `init` must create a backup encryption passphrase when the project has none, so later
// Borg backups and restores do not depend on a missing or manually invented secret. The test reads
// `BONES_BORG_PASSPHRASE` from the generated `.env` and checks both its 48-character length and
// hexadecimal alphabet, establishing that the expected 24-byte hex representation was persisted.
#[test]
fn init_generates_a_borg_passphrase_when_none_exists() -> Result<()> {
    let env = TestEnv::new()?;

    super::support::init_success(&env)?;

    let passphrase = managed_value(&env.repo().join(paths::DOT_ENV), "BONES_BORG_PASSPHRASE")?;
    assert_eq!(passphrase.len(), 48, "generated passphrases are 24-byte hex strings");
    assert!(passphrase.chars().all(|ch| ch.is_ascii_hexdigit()));
    Ok(())
}

// Re-running `init` over an initialized project must converge without resetting operator-managed
// backup settings. Preserving a custom Borg passphrase, retention period, and schedule matters
// because silently restoring defaults could make existing backups unreadable or change their
// lifecycle. After editing those values and running `init` again, the test reads both `.env` and
// `config.ron` and asserts that each customized value remains intact.
#[test]
fn rerun_preserves_the_existing_backup_configuration() -> Result<()> {
    let env = TestEnv::new()?;
    let passphrase = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    super::support::init_success(&env)?;

    let config_path = env.repo().join(paths::CONFIG_FILE);
    let config = fs::read_to_string(&config_path)?
        .replace("schedule: \"0 0 * * *\"", "schedule: \"30 3 * * 0\"")
        .replace("retention_days: 30", "retention_days: 14");
    fs::write(&config_path, config)?;
    let env_path = env.repo().join(paths::DOT_ENV);
    let dotenv = fs::read_to_string(&env_path)?;
    let previous = managed_value(&env_path, "BONES_BORG_PASSPHRASE")?;
    fs::write(
        &env_path,
        dotenv.replace(&format!("BONES_BORG_PASSPHRASE={previous}"), &format!("BONES_BORG_PASSPHRASE={passphrase}")),
    )?;

    super::support::init_success(&env)?;

    let dotenv = fs::read_to_string(&env_path)?;
    assert!(dotenv.contains(&format!("BONES_BORG_PASSPHRASE={passphrase}\n")), "{dotenv}");
    let config = fs::read_to_string(&config_path)?;
    assert!(config.contains("retention_days: 14"), "{config}");
    assert!(config.contains("schedule: \"30 3 * * 0\""), "{config}");
    Ok(())
}
