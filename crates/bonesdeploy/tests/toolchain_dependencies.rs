mod common;

use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Output};

use anyhow::{Context, Result, ensure};
use bonesdeploy_core::build_contract;
use common::TestEnv;

const PROJECT_NAME: &str = "atlas";

struct ToolchainBuild {
    output: Output,
    log: String,
}

// Node native builds must install libatomic1 only for Node versions that require it, avoiding unnecessary system package changes. Running the real build with Node 24 and 25 stubs and comparing the exact apt-get logs establishes that 25 receives update/install while 24 receives none, protecting both runtime compatibility and reproducible minimal images.
#[test]
fn node_build_installs_libatomic_only_for_node_25() -> Result<()> {
    for (version, needs_atomic) in [("24.19.0", false), ("25.9.0", true)] {
        let node_version = format!("node_version={version}");
        let result = run_scenario(
            &[
                "init",
                "--non-interactive",
                "--project-name",
                PROJECT_NAME,
                "--host",
                "deploy.example.com",
                "--branch",
                "master",
                "--runtime-backend",
                "native",
                "--template",
                "hono",
                "--framework-var",
                &node_version,
            ],
            &[("package.json", "{}"), ("package-lock.json", "{}")],
            |cache, tools| write_node_stubs(cache, tools, version),
        )?;
        ensure!(
            result.output.status.success(),
            "node {version} build failed:\n{}\n{}",
            String::from_utf8_lossy(&result.output.stdout),
            String::from_utf8_lossy(&result.output.stderr)
        );
        let apt = result.log.lines().filter(|line| line.starts_with("apt-get ")).collect::<Vec<_>>();
        if needs_atomic {
            assert_eq!(
                apt,
                ["apt-get update", "apt-get install -y --no-install-recommends libatomic1"],
                "{}",
                result.log
            );
        } else {
            assert!(apt.is_empty(), "node {version} must not install libatomic:\n{}", result.log);
        }
    }
    Ok(())
}

// Ruby gem installation hooks must be able to invoke the same managed mise binary and reshim into the build's managed installs directory. The successful Rails build plus gem-hook path and `MISE_INSTALLS_DIR` reshim log assertions verify that the build environment preserves toolchain discoverability; losing either would break native gem hooks and leave executables stale.
#[test]
fn ruby_build_keeps_managed_mise_reachable_for_gem_hooks() -> Result<()> {
    let lock = "GEM\n  specs:\n\nPLATFORMS\n  ruby\n\nDEPENDENCIES\n\nBUNDLED WITH\n   2.5.23\n";
    let result = run_scenario(
        &[
            "init",
            "--non-interactive",
            "--project-name",
            PROJECT_NAME,
            "--host",
            "deploy.example.com",
            "--branch",
            "master",
            "--runtime-backend",
            "native",
            "--template",
            "rails",
        ],
        &[("Gemfile", "source \"https://rubygems.org\"\n"), ("Gemfile.lock", lock)],
        write_ruby_stubs,
    )?;
    ensure!(
        result.output.status.success(),
        "rails build failed:\n{}\n{}",
        String::from_utf8_lossy(&result.output.stdout),
        String::from_utf8_lossy(&result.output.stderr)
    );
    assert!(
        result.log.lines().any(|line| line.starts_with("gem-hook mise=") && line.ends_with("/mise/bin/mise")),
        "{}",
        result.log
    );
    assert!(
        result
            .log
            .lines()
            .any(|line| line.starts_with("mise reshim MISE_INSTALLS_DIR=") && line.ends_with("/mise/data/installs")),
        "{}",
        result.log
    );
    Ok(())
}

fn run_scenario(
    init_args: &[&str],
    project_files: &[(&str, &str)],
    prepare: impl FnOnce(&Path, &Path) -> Result<()>,
) -> Result<ToolchainBuild> {
    let env = TestEnv::new()?;
    let init = env.run(init_args)?;
    ensure!(init.status.success(), "init failed:\n{}", String::from_utf8_lossy(&init.stderr));
    for (path, content) in project_files {
        fs::write(env.repo().join(path), content)?;
    }
    git(env.repo(), &["add", "."])?;
    git(env.repo(), &["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-m", "fixture"])?;

    let tools = tempfile::tempdir()?;
    write_fake_docker(tools.path())?;
    let cache = build_contract::cache_path(&tools.path().join("cache/bonesdeploy/build"), PROJECT_NAME);
    prepare(&cache, tools.path())?;
    let output = build_with_tools(&env, tools.path(), &cache)?;
    let log = fs::read_to_string(tools.path().join("commands.log")).unwrap_or_default();
    Ok(ToolchainBuild { output, log })
}

fn build_with_tools(env: &TestEnv, tools: &Path, cache: &Path) -> Result<Output> {
    Command::new(common::binary())
        .arg("build")
        .current_dir(env.repo())
        .env("HOME", env.home())
        .env("XDG_CONFIG_HOME", env.home().join(".config"))
        .env("XDG_DATA_HOME", env.home().join(".local/share"))
        .env("XDG_CACHE_HOME", tools.join("cache"))
        .env("XDG_STATE_HOME", env.state_home())
        .env("DOCKER_HOST", format!("unix://{}", tools.join("docker.sock").display()))
        .env("DOCKER_LOG", tools.join("docker.log"))
        .env("TOOLCHAIN_LOG", tools.join("commands.log"))
        .env("TOOLCHAIN_MISE_BIN", cache.join("mise/bin/mise"))
        .env("FAKE_DOCKER_EXECUTE_SCRIPTS", "1")
        .env("FAKE_DOCKER_CACHE_DIR", cache)
        .env("PATH", format!("{}:{}", tools.display(), env::var("PATH").unwrap_or_default()))
        .output()
        .context("failed to run bonesdeploy build")
}

fn write_node_stubs(cache: &Path, tools: &Path, version: &str) -> Result<()> {
    let bin = cache.join(format!("mise/data/installs/node/{version}/bin"));
    write_executable(&tools.join("apt-get"), "#!/bin/sh\nprintf 'apt-get %s\\n' \"$*\" >> \"$TOOLCHAIN_LOG\"\n")?;
    write_executable(&bin.join("node"), &format!("#!/bin/sh\necho v{version}\n"))?;
    write_executable(
        &bin.join("npm"),
        r#"#!/bin/sh
if [ "$1" = --version ]; then echo 10.0.0; exit 0; fi
if [ "$1" = run ] && [ "$2" = build ]; then mkdir -p dist; : > dist/index.js; fi
exit 0
"#,
    )?;
    write_executable(&bin.join("corepack"), "#!/bin/sh\n[ \"$1\" = --version ] && echo 0.34.5\nexit 0\n")
}

fn write_ruby_stubs(cache: &Path, _tools: &Path) -> Result<()> {
    let ruby = cache.join("mise/data/installs/ruby/3.3.8/bin/ruby");
    write_executable(
        &ruby,
        r#"#!/bin/sh
if [ "$1" = -e ]; then printf '3.3.8'; exit 0; fi
if [ "$1" = --version ]; then echo 'ruby 3.3.8'; exit 0; fi
if [ "$1" = -rrbconfig ]; then echo '3.3.8 0 x86_64 ruby 3.3.0'; exit 0; fi
if [ "$1" = -S ] && [ "$2" = gem ] && [ "$3" = install ]; then
    mise_path="$(command -v mise || true)"
    printf 'gem-hook mise=%s\n' "$mise_path" >> "$TOOLCHAIN_LOG"
    [ "$mise_path" = "$TOOLCHAIN_MISE_BIN" ] || exit 21
    "$mise_path" reshim || exit 22
fi
exit 0
"#,
    )?;
    write_executable(
        &cache.join("mise/bin/mise"),
        "#!/bin/sh\nprintf 'mise %s MISE_INSTALLS_DIR=%s\\n' \"$*\" \"$MISE_INSTALLS_DIR\" >> \"$TOOLCHAIN_LOG\"\n",
    )
}

fn write_executable(path: &Path, content: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(path, content)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))?;
    Ok(())
}

fn write_fake_docker(tools: &Path) -> Result<()> {
    write_executable(
        &tools.join("docker"),
        r#"#!/bin/sh
printf '%s\n' "$*" >> "$DOCKER_LOG"
if [ "$1" = info ]; then printf 'linux\n'; exit 0; fi
if [ "$1" = run ]; then
    previous=""
    for argument in "$@"; do
        [ "$previous" = --env-file ] && printf '%s\n' "$argument" > "$DOCKER_LOG.environment"
        previous="$argument"
    done
    exit 0
fi
if [ "${FAKE_DOCKER_EXECUTE_SCRIPTS:-}" = 1 ] && [ "$1" = exec ] && [ "$2" = -i ]; then
    while IFS='=' read -r key value; do
        [ -n "$key" ] && export "$key=$value"
    done < "$(cat "$DOCKER_LOG.environment")"
    export BUILD_CACHE_DIR="$FAKE_DOCKER_CACHE_DIR"
    script="$(mktemp)"
    sed -e "s|/workspace/deployment|$PWD/infra/deployment|g" \
        -e "s|/workspace/source|$PWD|g" \
        -e "s|/workspace/cache|$FAKE_DOCKER_CACHE_DIR|g" > "$script"
    bash "$script"
    status=$?
    rm -f "$script"
    exit "$status"
fi
exit 0
"#,
    )
}

fn git(repo: &Path, args: &[&str]) -> Result<()> {
    let status = Command::new("git").arg("-C").arg(repo).args(args).status()?;
    ensure!(status.success(), "git {args:?} failed");
    Ok(())
}
