use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::Command;

use anyhow::{Result, ensure};
use bonesremote::release::lifecycle::prepare::PrepareScript;

// `prepare::run` is the production entry point, but it requires effective uid 0
// and writes logs under fixed `/root/.config/bonesremote` paths. Exercise the
// public PrepareScript boundary with a real runuser stand-in to verify the
// runtime context and privilege/umask contract without root-only state.
#[test]
fn prepare_script_receives_generic_site_context_without_framework_version_projection() -> Result<()> {
    let root = tempfile::tempdir()?;
    let bin = root.path().join("bin");
    fs::create_dir(&bin)?;
    let runuser = bin.join("runuser");
    fs::write(&runuser, "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"$BONES_TEST_RUNUSER_ARGS\"\nshift 3\nexec \"$@\"\n")?;
    fs::set_permissions(&runuser, fs::Permissions::from_mode(0o755))?;
    let output = Command::new(env::current_exe()?)
        .args(["--exact", "run_prepare_with_recording_runuser", "--nocapture"])
        .env("BONES_PREPARE_TEST_ROOT", root.path())
        .env("BONES_TEST_RUNUSER_ARGS", root.path().join("arguments"))
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .env_remove("BONES_RUNTIME_RUBY_VERSION")
        .env_remove("BONES_RUNTIME_PYTHON_VERSION")
        .output()?;
    ensure!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    Ok(())
}

#[test]
fn run_prepare_with_recording_runuser() -> Result<()> {
    let Some(root) = env::var_os("BONES_PREPARE_TEST_ROOT") else { return Ok(()) };
    let root = PathBuf::from(root);
    let functions = root.join("functions.sh");
    let script = root.join("01_prepare.sh");
    let log = root.join("prepare.log");
    let release = root.join("release");
    fs::create_dir(&release)?;
    fs::write(&functions, "#!/bin/bash\n")?;
    fs::write(
        &script,
        "printf '%s\\n' \"$PROJECT_NAME\" \"$PROJECT_ROOT\" \"$REPO_PATH\" \"$WEB_ROOT\" \"$SERVICE_USER\" \"${BONES_RUNTIME_RUBY_VERSION+set}\" \"${BONES_RUNTIME_PYTHON_VERSION+set}\" \"$PWD\" \"$(umask)\"\n: > prepared-file\n",
    )?;
    let prepare = PrepareScript {
        project_name: "atlas",
        project_root: "/srv/sites/atlas",
        runtime_user: "atlas",
        web_root: "public",
        shared_functions: &functions,
    };
    assert!(prepare.run(&script, &release, &log)?.success());
    let expected_log = format!("atlas\n/srv/sites/atlas\n\npublic\natlas\n\n\n{}\n0002\n", release.display());
    assert_eq!(fs::read_to_string(&log)?, expected_log);
    let created = fs::metadata(release.join("prepared-file"))?;
    assert_eq!(created.permissions().mode() & 0o777, 0o664, "prepare scripts must create files under umask 0002");
    let arguments = fs::read_to_string(root.join("arguments"))?;
    let mut invocation = arguments.lines();
    assert_eq!(
        (invocation.next(), invocation.next(), invocation.next()),
        (Some("-u"), Some("atlas"), Some("--")),
        "prepare must drop privileges through runuser for the site runtime user: {arguments}"
    );
    Ok(())
}
