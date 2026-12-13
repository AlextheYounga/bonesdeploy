use bonesdeploy_core::names;

use std::fs;

use anyhow::{Result, bail};
use bonesdeploy::config::{Bones, bootstrap_ssh_user, load, write_local_environment, write_project_config};
use bonesdeploy::frameworks::{Framework, Question, QuestionKind};
use bonesdeploy_core::config::RuntimeBackend;
use bonesdeploy_core::framework;
use bonesdeploy_core::paths;
use serde_json::{Map, Value, json};

fn sample_config(project_name: &str) -> Bones {
    let mut config = Bones::default();
    config.project_name = String::from(project_name);
    config.host = String::from("deploy.example.com");
    config.port = String::from("22");
    config.branch = String::from("master");
    config
}

fn bones_with_runtime(template: &str, extra: Map<String, Value>) -> Result<Bones> {
    let mut config = Bones::default();
    config.project_name = String::from("atlas");
    let mut runtime_vars = Map::new();
    runtime_vars.insert("template".to_string(), Value::String(template.to_string()));
    runtime_vars.insert(names::WEB_ROOT.to_string(), Value::String("public".to_string()));
    runtime_vars.extend(extra);
    config.runtime = serde_json::from_value(json!(runtime_vars))?;
    Ok(config)
}

#[test]
fn bootstrap_ssh_user_resolves_defaults_config_and_whitespace() {
    let mut config = Bones::default();
    config.ssh_user = String::new();
    assert_eq!(bootstrap_ssh_user(&config), "root");
    config.ssh_user = String::from("ubuntu");
    assert_eq!(bootstrap_ssh_user(&config), "ubuntu");
    config.ssh_user = String::from("   ");
    assert_eq!(bootstrap_ssh_user(&config), "root");
    config.ssh_user = String::from("  ubuntu  ");
    assert_eq!(bootstrap_ssh_user(&config), "ubuntu");
}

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

#[test]
fn write_local_environment_writes_flat_local_input_file() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("flat.env");
    write_local_environment(&sample_config("phoenix"), &path)?;
    assert!(fs::read_to_string(path)?.lines().all(|line| !line.starts_with('[')));
    Ok(())
}

#[test]
fn framework_wire_values_parse_and_display() -> Result<()> {
    for wire in ["angular", "django", "laravel", "next", "nuxt", "rails", "sveltekit", "vue"] {
        assert_eq!(Framework::parse(wire)?.to_string(), wire);
    }
    assert!(Framework::parse("unknown").is_err());
    assert_eq!(Framework::parse("next")?.display_name(), "Next.js");
    assert_eq!(Framework::parse("sveltekit")?.display_name(), "SvelteKit");
    Ok(())
}

#[test]
fn next_and_nuxt_default_to_node_25_without_changing_other_frameworks() -> Result<()> {
    for name in ["next", "nuxt"] {
        let defaults = Framework::parse(name)?.runtime_defaults()?;
        assert_eq!(defaults.get(names::NODE_VERSION), Some(&Value::String("25.9.0".into())));
    }

    let defaults = Framework::parse("sveltekit")?.runtime_defaults()?;
    assert_eq!(defaults.get(names::NODE_VERSION), Some(&Value::String("24.19.0".into())));
    Ok(())
}

#[test]
fn angular_defaults_to_the_static_browser_artifact() -> Result<()> {
    let angular = Framework::parse("angular")?;
    assert!(angular.questions().is_empty());
    let defaults = angular.runtime_defaults()?;

    assert_eq!(defaults.get("template"), Some(&Value::String("angular".into())));
    assert_eq!(defaults.get(names::WEB_ROOT), Some(&Value::String(names::ANGULAR_BROWSER_DIR.into())));
    assert_eq!(
        defaults.get("permissions"),
        Some(&json!([
            {"path": "*", "type": "dir", "mode": 750, "recursive": false},
            {"path": "*", "type": "file", "mode": 640, "recursive": true},
            {"path": "dist", "type": "dir", "mode": 755, "recursive": true}
        ]))
    );
    Ok(())
}

#[test]
fn environment_examples_use_the_site_shared_path() -> Result<()> {
    let project_root = paths::default_project_root_for("atlas");
    let laravel = Framework::parse("laravel")?
        .environment_example("atlas", &project_root, "example.com")?
        .ok_or_else(|| anyhow::anyhow!("missing Laravel environment defaults"))?;
    assert!(laravel.contains("LARAVEL_STORAGE_PATH=/srv/sites/atlas/shared/storage\n"));
    assert!(laravel.contains("VIEW_COMPILED_PATH=/srv/sites/atlas/shared/storage/framework/views\n"));
    assert!(laravel.contains("DB_DATABASE=/srv/sites/atlas/shared/database.sqlite\n"));
    assert!(laravel.contains("APP_URL=https://example.com"));
    assert!(!laravel.contains("CACHE_PATH=") && !laravel.contains("UPLOADS_PATH="));
    assert!(!laravel.contains("<project>"));

    let django = Framework::parse("django")?
        .environment_example("atlas", &project_root, "")?
        .ok_or_else(|| anyhow::anyhow!("missing Django environment defaults"))?;
    assert!(django.contains("/srv/sites/atlas/shared/database.sqlite"));
    let rails = Framework::parse("rails")?
        .environment_example("atlas", &project_root, "")?
        .ok_or_else(|| anyhow::anyhow!("missing Rails environment defaults"))?;
    assert!(rails.contains("/srv/sites/atlas/shared/storage/production.sqlite3"));
    Ok(())
}

#[test]
fn environment_examples_follow_the_configured_project_root() -> Result<()> {
    let laravel = Framework::parse("laravel")?
        .environment_example("atlas", "/data/apps/atlas", "")?
        .ok_or_else(|| anyhow::anyhow!("missing Laravel environment defaults"))?;
    assert!(laravel.contains("LARAVEL_STORAGE_PATH=/data/apps/atlas/shared/storage\n"));
    assert!(!laravel.contains("/srv/sites/atlas"));
    Ok(())
}

#[test]
fn framework_build_environment_defaults_are_declared_in_the_definition() -> Result<()> {
    let next = Framework::parse("next")?;
    assert_eq!(next.package().definition.build_env.get("NEXT_PUBLIC_API_URL").map(String::as_str), Some(""));
    assert!(!next.package().definition.build_env.contains_key("NODE_VERSION"));

    let django = Framework::parse("django")?;
    assert_eq!(django.runtime_defaults()?.get("python_version"), Some(&Value::String("3.14.0".to_owned())));
    assert!(django.questions().iter().any(|question| question.key == "python_version"));
    assert!(!django.package().definition.build_env.contains_key("PYTHON_VERSION"));
    Ok(())
}

#[test]
fn rails_requires_supported_exact_ruby_versions_for_new_projects() -> Result<()> {
    let mut answers = Map::new();
    let rails = Framework::parse("rails")?;
    for question in rails.questions() {
        answers.insert(question.key.clone(), framework_default(question));
    }
    answers.insert("ruby_version".to_string(), Value::String("3.4.8".to_string()));
    rails.validate_answers(&answers)?;

    answers.insert("ruby_version".to_string(), Value::String("3.4".to_string()));
    assert!(rails.validate_answers(&answers).is_err());
    Ok(())
}

#[test]
fn framework_answer_validation_preserves_all_cases() -> Result<()> {
    let mut answers = Map::new();
    answers.insert("php_verison".to_string(), Value::String("8.5".to_string()));
    let laravel = Framework::parse("laravel")?;
    let error = laravel.validate_answers(&answers).err().ok_or_else(|| anyhow::anyhow!("expected error"))?;
    assert!(error.to_string().contains("Unknown framework variable"));
    assert!(error.to_string().contains("php_verison"));

    answers.clear();
    answers.insert(names::PHP_VERSION.to_string(), Value::String("8.6".to_string()));
    assert!(laravel.validate_answers(&answers).is_err());
    answers.insert(names::PHP_VERSION.to_string(), Value::Bool(true));
    assert!(laravel.validate_answers(&answers).is_err());

    answers.clear();
    for question in laravel.questions() {
        answers.insert(question.key.clone(), framework_default(question));
    }
    laravel.validate_answers(&answers).map_err(|error| anyhow::anyhow!("defaults failed: {error}"))?;
    Ok(())
}

#[test]
fn static_framework_configuration_overrides_only_static_web_roots() -> Result<()> {
    let mut next =
        bones_with_runtime("next", [(names::IS_STATIC.to_string(), Value::Bool(true))].into_iter().collect())?;
    Framework::parse("next")?.configure(&mut next)?;
    assert_eq!(next.runtime.web_root, "out");
    let mut nuxt =
        bones_with_runtime("nuxt", [(names::IS_STATIC.to_string(), Value::Bool(true))].into_iter().collect())?;
    Framework::parse("nuxt")?.configure(&mut nuxt)?;
    assert_eq!(nuxt.runtime.web_root, names::NUXT_PUBLIC_DIR);
    let mut server =
        bones_with_runtime("next", [(names::IS_STATIC.to_string(), Value::Bool(false))].into_iter().collect())?;
    Framework::parse("next")?.configure(&mut server)?;
    if server.runtime.web_root != "public" {
        bail!("server web root changed")
    }
    Ok(())
}

fn framework_default(question: &Question) -> Value {
    match &question.kind {
        QuestionKind::Text { default } | QuestionKind::Choice { default, .. } => Value::String(default.clone()),
        QuestionKind::Bool { default } => Value::Bool(*default),
    }
}
