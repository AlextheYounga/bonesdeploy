use bonesdeploy_core::names;

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

use anyhow::{Context, Result};
use bonesdeploy::assets::frameworks::{FrameworkPackage, framework_asset, framework_asset_paths, framework_names};
use bonesdeploy::assets::kit::kit_asset;
use bonesdeploy::assets::skill::doc_names;
use bonesdeploy::frameworks::Framework;
use bonesdeploy_core::config::Runtime;

fn asset_text(path: &str) -> String {
    framework_asset(path).map_or_else(String::new, |bytes| String::from_utf8_lossy(&bytes).into_owned())
}

#[test]
fn framework_assets_include_expected_build_content() {
    assert!(framework_asset("angular/deployment/build/02_run_build.sh").is_some());
    assert!(framework_asset("next/deployment/build/02_run_build.sh").is_some());
    let nuxt = asset_text("nuxt/deployment/build/02_run_build.sh");
    assert!(nuxt.contains("BONES_RUNTIME_IS_STATIC"));
    assert!(nuxt.contains("corepack pnpm \"$command\""));
    assert!(nuxt.contains("npm run \"$command\""));
    assert!(
        kit_asset("deployment/functions.sh")
            .is_some_and(|functions| { !String::from_utf8_lossy(&functions).contains("BONES_RUNTIME_NODE_VERSION") })
    );
}

#[test]
fn framework_builds_keep_runtime_outputs_and_prune_build_only_content() -> Result<()> {
    let django = asset_text("django/deployment/build/02_run_build.sh");
    assert!(!django.contains("-m venv"));
    assert!(django.contains("\"$PYTHON_BIN\" -m pip install"));
    assert!(django.contains("--target \"$packages_dir\""));
    assert!(django.contains("runtimes/python/bin/python\" -m gunicorn \"$@\""));
    assert!(!django.contains("BONES_RUNTIME_PYTHON_VERSION"));
    assert!(django.contains("rm -rf deployment/build"));

    let django_prepare = asset_text("django/deployment/prepare/01_prepare_django.sh");
    assert!(!django_prepare.contains("-m venv"));
    assert!(!django_prepare.contains("pip install"));
    assert!(django_prepare.contains("$VENV_DIR/bin/python"));

    let laravel = asset_text("laravel/deployment/build/03_build_frontend.sh");
    assert!(laravel.contains("rm -rf node_modules deployment/build"));
    let rails = asset_text("rails/deployment/build/02_run_build.sh");
    assert!(rails.contains("bundle install"));
    assert!(rails.contains("BUNDLE_DEPLOYMENT=\"true\""));
    assert!(rails.contains("BUNDLE_WITHOUT=\"development:test\""));
    assert!(!rails.contains("--deployment"));
    assert!(!rails.contains("--without"));
    assert!(rails.contains("rm -rf node_modules tmp/cache deployment/build"));
    assert!(!rails.contains("rm -rf node_modules tmp/cache vendor/bundle"));

    let rails_prepare = asset_text("rails/deployment/prepare/01_prepare_rails.sh");
    let check =
        rails_prepare.find(".bundle/bin/bundle check").context("Rails prepare must check the packaged bundle")?;
    let migration_skip =
        rails_prepare.find("BONES_RAILS_SKIP_MIGRATIONS").context("Rails prepare must support skipping migrations")?;
    let migrate = rails_prepare
        .find(".bundle/bin/bundle exec rails db:migrate")
        .context("Rails prepare must run migrations through the target bundle")?;
    assert!(check < migration_skip);
    assert!(check < migrate);
    assert!(!rails_prepare.contains("bundle install"));
    assert!(rails_prepare.contains("BUNDLE_DEPLOYMENT=\"true\""));
    assert!(rails_prepare.contains("BUNDLE_PATH=\"vendor/bundle\""));
    assert!(rails_prepare.contains("BUNDLE_WITHOUT=\"development:test\""));
    assert!(!rails_prepare.contains("--deployment"));
    assert!(!rails_prepare.contains("--without"));

    let next = asset_text("next/deployment/build/02_run_build.sh");
    assert!(next.contains(names::NEXT_STANDALONE_DIR));
    assert!(next.contains("rm -rf .next/cache .next/static node_modules"));
    assert!(next.contains("rm -rf .next node_modules"));

    let nuxt = asset_text("nuxt/deployment/build/02_run_build.sh");
    assert!(nuxt.contains("rm -rf .nuxt node_modules deployment/build"));
    let sveltekit = asset_text("sveltekit/deployment/build/02_run_build.sh");
    assert!(sveltekit.contains("rm -rf .svelte-kit deployment/build"));
    let vue = asset_text("vue/deployment/build/02_run_build.sh");
    assert!(vue.contains("rm -rf .vite node_modules deployment/build"));

    let angular = asset_text("angular/deployment/build/02_run_build.sh");
    assert!(angular.contains("./node_modules/.bin/ng build --configuration production --output-path dist"));
    assert!(angular.contains("npm ci --include=optional"));
    assert!(angular.contains("[ ! -f \"dist/browser/index.html\" ]"));
    assert!(angular.contains("rm -rf .angular/cache node_modules deployment/build"));
    assert!(!angular.contains("rm -rf dist"));
    Ok(())
}

#[test]
fn django_artifact_contract_matches_the_production_runtime() -> Result<()> {
    let build = asset_text("django/deployment/build/02_run_build.sh");
    assert!(build.contains("local packages_dir=\".python-packages\""));
    assert!(build.contains("local wrapper_dir=\".venv/bin\""));
    assert!(build.contains("\"$PYTHON_BIN\" -m pip install"));
    assert!(build.contains("export PYTHONPATH=\"$release_root/.python-packages${PYTHONPATH:+:$PYTHONPATH}\""));
    assert!(build.contains("runtimes/python/bin/python\" \"$@\""));
    assert!(!build.contains("BONES_RUNTIME_PYTHON_VERSION"));
    assert!(!build.contains("production_python"));

    let prepare = asset_text("django/deployment/prepare/01_prepare_django.sh");
    let require_artifact = prepare.find("build the Django artifact first").context("missing artifact validation")?;
    let validate = prepare.find("manage.py check --deploy").context("Django prepare must validate the application")?;
    let migration_skip =
        prepare.find("BONES_DJANGO_SKIP_MIGRATIONS").context("Django prepare must support skipping migrations")?;
    assert!(prepare.contains("readonly PYTHON_BIN=\"$VENV_DIR/bin/python\""));
    assert!(require_artifact < validate);
    assert!(require_artifact < migration_skip);
    assert!(!prepare.contains("pip install"));
    assert!(!prepare.contains("-m venv"));
    Ok(())
}

#[test]
fn framework_assets_do_not_duplicate_canonical_infrastructure() {
    assert!(framework_asset_paths().iter().all(|path| !path.split('/').any(|part| part == "infra")));
}

#[test]
fn every_framework_scaffolds_deployment_assets() -> Result<()> {
    for framework in framework_names() {
        let temp = tempfile::tempdir()?;
        FrameworkPackage::built_in(&framework)?.materialize(temp.path())?;
        let deployment = temp.path().join("infra/deployment");
        assert!(deployment.join("functions.sh").is_file(), "{framework} is missing deployment functions");
        assert!(deployment.read_dir()?.count() > 1, "{framework} is missing framework deployment assets");
        assert_ne!(fs::metadata(deployment.join("build/01_install_node_deps.sh"))?.permissions().mode() & 0o111, 0);
    }
    Ok(())
}

#[test]
fn every_framework_has_a_build_environment_example() -> Result<()> {
    for framework in framework_names() {
        let selected = Framework::parse(&framework)?;
        let content = selected
            .build_environment_example(&Runtime::default())?
            .ok_or_else(|| anyhow::anyhow!("{framework} is missing .env.build"))?;
        assert!(content.contains("Committed, non-secret"), "{framework} must include build environment header");
        assert!(
            content.contains("Runtime versions are selected in bonesdeploy.json"),
            "{framework} must document runtime source"
        );
        assert!(!content.contains("NODE_VERSION="), "{framework} must not duplicate managed runtime configuration");
    }
    Ok(())
}

#[test]
fn next_and_nuxt_build_environments_do_not_duplicate_the_selected_node_version() -> Result<()> {
    let runtime = Runtime { node_version: "25.8.0".into(), ..Runtime::default() };
    for framework in ["next", "nuxt"] {
        let content = Framework::parse(framework)?
            .build_environment_example(&runtime)?
            .ok_or_else(|| anyhow::anyhow!("{framework} is missing .env.build"))?;
        assert!(!content.contains("NODE_VERSION"));
    }
    Ok(())
}

#[test]
fn framework_pnpm_installs_use_the_persistent_store() {
    for framework in framework_names() {
        let path = format!("{framework}/deployment/build/02_run_build.sh");
        let script = asset_text(&path);
        if script.contains("pnpm install") {
            assert!(script.contains("--store-dir \"$PNPM_STORE_DIR\""), "{path} must use the persistent pnpm store");
        }
    }
    let laravel = asset_text("laravel/deployment/build/03_build_frontend.sh");
    if laravel.contains("pnpm install") {
        assert!(laravel.contains("--store-dir \"$PNPM_STORE_DIR\""));
    }
}

#[test]
fn corepack_supports_modern_pnpm_package_layouts() -> Result<()> {
    let functions =
        kit_asset("deployment/functions.sh").ok_or_else(|| anyhow::anyhow!("missing deployment functions"))?;
    let functions = String::from_utf8_lossy(&functions);

    assert!(functions.contains("COREPACK_COMPAT_VERSION=\"0.31.0\""));
    assert!(functions.contains("COREPACK_MODERN_VERSION=\"0.34.5\""));
    assert!(functions.contains("[ \"$major\" -eq 18 ]"));
    assert!(functions.contains("COREPACK_HOME=\"$BUILD_CACHE_DIR/corepack/$target_version\""));
    Ok(())
}

#[test]
fn prepare_scripts_preserve_validation_and_mutation_order() -> Result<()> {
    let laravel = asset_text("laravel/deployment/prepare/01_prepare_laravel.sh");
    assert!(laravel.contains("php artisan optimize"));
    for command in ["optimize:clear", "package:discover", "queue:restart", "artisan up"] {
        assert!(!laravel.contains(command), "prepare must not run {command}");
    }
    let django = asset_text("django/deployment/prepare/01_prepare_django.sh");
    let check = django.find("manage.py check --deploy").ok_or_else(|| anyhow::anyhow!("missing deployment check"))?;
    let migrate = django.find("manage.py migrate").ok_or_else(|| anyhow::anyhow!("missing migration"))?;
    assert!(check < migrate);
    Ok(())
}

#[test]
fn framework_defaults_match_runtime_and_canonical_names() -> Result<()> {
    for framework in framework_names() {
        let defaults = Framework::parse(&framework)?.runtime_defaults()?;
        let config: Runtime = serde_json::from_value(serde_json::Value::Object(defaults))?;
        assert_eq!(config.template, framework);
    }
    for name in framework_names() {
        assert!(framework_asset_paths().iter().any(|path| path.starts_with(&format!("{name}/"))));
        Framework::parse(&name)?;
    }
    Ok(())
}

#[test]
fn framework_answers_accept_boolean_template_settings() -> Result<()> {
    let mut answers = Framework::parse("nuxt")?.runtime_defaults()?;
    answers.insert("static".into(), serde_json::Value::Bool(true));
    let config: Runtime = serde_json::from_value(serde_json::Value::Object(answers))?;
    assert_eq!(config.extra.get("static").map(ToString::to_string).as_deref(), Some("true"));
    assert!(serde_json::to_string(&config)?.contains("\"static\":true"));
    Ok(())
}

#[test]
fn skill_doc_names_cover_the_expected_topics() {
    let names = doc_names();
    assert!(names.contains(&"commands".to_string()), "missing `commands` skill doc");
    assert!(names.contains(&"workflows".to_string()), "missing `workflows` skill doc");
    assert!(names.contains(&"methodology".to_string()), "missing `methodology` skill doc");
    assert!(!names.contains(&"SKILL".to_string()), "SKILL.md must be excluded from `skill list`");
}

#[test]
fn mise_install_uses_the_pinned_binary_and_exact_runtime_version() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let fake_mise = temp.path().join("fake-mise");
    fs::write(
        &fake_mise,
        "#!/bin/sh\n[ \"${0##*/}\" = mise ] || exit 1\nif [ \"$1\" = \"--version\" ]; then echo 2026.10.0; exit 0; fi\nversion=${2#node@}\nmkdir -p \"$MISE_INSTALLS_DIR/node/$version/bin\"\nprintf '#!/bin/sh\\necho v%s\\n' \"$version\" >\"$MISE_INSTALLS_DIR/node/$version/bin/node\"\nchmod 755 \"$MISE_INSTALLS_DIR/node/$version/bin/node\"\n",
    )?;
    fs::set_permissions(&fake_mise, fs::Permissions::from_mode(0o755))?;
    let checksum = Command::new("sha256sum").arg(&fake_mise).output()?;
    assert!(checksum.status.success(), "failed to checksum Node archive fixture");
    let checksum_hash = String::from_utf8(checksum.stdout)?
        .split_whitespace()
        .next()
        .ok_or_else(|| anyhow::anyhow!("Node archive checksum fixture was empty"))?
        .to_string();
    let fake_bin = temp.path().join("bin");
    fs::create_dir(&fake_bin)?;
    let fake_curl = fake_bin.join("curl");
    fs::write(
        &fake_curl,
        "#!/bin/sh\nwhile [ \"$#\" -gt 0 ]; do\n  if [ \"$1\" = \"-o\" ]; then cp \"$FAKE_MISE\" \"$2\"; exit $?; fi\n  shift\ndone\nexit 1\n",
    )?;
    fs::set_permissions(&fake_curl, fs::Permissions::from_mode(0o755))?;
    let functions = kit_asset("deployment/functions.sh").ok_or_else(|| anyhow::anyhow!("missing functions.sh"))?;
    let mise = kit_asset("deployment/mise.sh").ok_or_else(|| anyhow::anyhow!("missing mise.sh"))?;
    let deployment = temp.path().join("deployment");
    fs::create_dir(&deployment)?;
    let functions_file = deployment.join("functions.sh");
    fs::write(&functions_file, functions)?;
    fs::write(deployment.join("mise.sh"), mise)?;
    let status = Command::new("bash")
        .current_dir(temp.path())
        .arg("-c")
        .arg("source \"$FUNCTIONS_FILE\"\nmise_install_runtime node 1.2.3\n")
        .env("FUNCTIONS_FILE", &functions_file)
        .env("BUILD_CACHE_DIR", temp.path().join("cache"))
        .env("FAKE_MISE", &fake_mise)
        .env("BONES_MISE_VERSION", "2026.10.0")
        .env("BONES_MISE_BINARY_URL", "https://example.invalid/mise")
        .env("BONES_MISE_BINARY_SHA256", checksum_hash)
        .env("PATH", format!("{}:/usr/bin:/bin", fake_bin.display()))
        .status()?;
    assert!(status.success(), "mise fixture installation failed");
    assert!(temp.path().join("cache/mise/data/installs/node/1.2.3/bin/node").is_file());
    Ok(())
}
