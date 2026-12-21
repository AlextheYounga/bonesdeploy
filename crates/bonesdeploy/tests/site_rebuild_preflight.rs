mod common;

use anyhow::{Result, ensure};
use common::TestEnv;

// Rebuild must confirm that the remote baseline is ready before entering its maintenance window or applying a runtime switch. Against an unreachable host, the baseline-not-ready error, failed status, and absence of `Applying runtime` establish that provisioning stops before disruptive remote changes.
#[test]
fn rebuild_stops_before_the_maintenance_window_when_the_server_is_unreachable() -> Result<()> {
    let env = TestEnv::new()?;
    let init =
        env.run(&["init", "--non-interactive", "--project-name", "atlas", "--host", "127.0.0.1", "--port", "1"])?;
    ensure!(init.status.success(), "{}", String::from_utf8_lossy(&init.stderr));

    let output = env.run(&["site", "rebuild", "--yes"])?;

    assert!(!output.status.success(), "an unreachable host must stop rebuild before provisioning");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("This site's remote baseline is not ready"), "{stderr}");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("Applying runtime"), "rebuild must not reach the switch: {stdout}");
    Ok(())
}
