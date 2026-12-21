//! Rebuilding one site in place after its tool or template inputs change.

// The shared setup harness exposes methods this scenario does not call.
#![allow(dead_code)]

use anyhow::{Context, Result, ensure};

#[path = "setup/harness.rs"]
mod harness;

use harness::Harness;

const SITE: &str = "e2erebuild";
const STALE_INGRESS_SITE: &str = "e2erebuildold";

fn plant_obsolete_unit(h: &Harness) -> Result<()> {
    h.exec(&format!(
        "printf '[Unit]\\nDescription=obsolete\\n[Service]\\nType=oneshot\\nExecStart=/bin/true\\n' > /etc/systemd/system/{SITE}-stale.service && \
         systemctl daemon-reload && \
         ln -sfn /etc/systemd/system/{SITE}-stale.service /etc/systemd/system/{SITE}.target.requires/{SITE}-stale.service"
    ))?;
    Ok(())
}

fn assert_obsolete_unit_removed(h: &Harness) -> Result<()> {
    h.exec(&format!(
        "test ! -e /etc/systemd/system/{SITE}-stale.service && \
         test ! -e /etc/systemd/system/{SITE}.target.requires/{SITE}-stale.service && \
         ! systemctl cat -- {SITE}-stale.service >/dev/null 2>&1"
    ))?;
    Ok(())
}

// Rebuilding a site must converge server configuration and remove obsolete
// project-derived units and links without deploying a new release or touching
// shared data, and a second rebuild must be a safe no-op. The planted stale
// unit and kept shared file prove that cleanup discriminates between obsolete
// managed artifacts and retained site state across repeated runs.
#[test]
#[ignore = "requires a running Incus daemon; see e2e/README.md"]
fn rebuild_converges_the_site_and_removes_obsolete_leftovers() -> Result<()> {
    let h = harness::shared_harness()?;
    let project = h.provision(SITE, "angular", &[])?;
    h.deploy(&project)?;
    h.assert_deployed(SITE)?;
    let release_before = h.current_release(SITE)?;
    h.exec(&format!("printf 'kept\\n' > /srv/sites/{SITE}/shared/e2e-kept.txt"))?;
    plant_obsolete_unit(&h)?;

    h.rebuild(&project).context("first rebuild")?;

    h.assert_site(SITE)?;
    h.assert_deployed(SITE)?;
    assert_obsolete_unit_removed(&h)?;
    ensure!(h.current_release(SITE)? == release_before, "rebuild must not deploy a new release");
    h.exec(&format!("test \"$(cat /srv/sites/{SITE}/shared/e2e-kept.txt)\" = kept"))?;

    h.rebuild(&project).context("rerunning rebuild converges forward")?;

    h.assert_site(SITE)?;
    assert_obsolete_unit_removed(&h)?;
    ensure!(h.current_release(SITE)? == release_before, "rerun must not deploy a new release");
    Ok(())
}

// Rebuild must upgrade an ingress that predates maintenance mode, report that
// upgrade rather than the old stale-ingress fallback, and avoid deadlocking on
// its own deployment lock. After removing the site's nginx config, the command
// must reinstall the maintenance-capable configuration while keeping the site
// and its deployed release healthy.
#[test]
#[ignore = "requires a running Incus daemon; see e2e/README.md"]
fn rebuild_upgrades_an_ingress_that_predates_maintenance_mode_and_guards_the_switch() -> Result<()> {
    let h = harness::shared_harness()?;
    let project = h.provision(STALE_INGRESS_SITE, "django", &[])?;
    h.deploy(&project)?;
    h.assert_deployed(STALE_INGRESS_SITE)?;

    // Simulate a site provisioned before maintenance mode existed: its
    // installed per-site nginx configuration has no maintenance block.
    h.exec(&format!("rm /srv/conf/{STALE_INGRESS_SITE}/nginx.conf"))?;

    let output = h.rebuild_output(&project).context("rebuild with a stale ingress")?;

    ensure!(
        output.contains("Installing the maintenance-capable ingress configuration..."),
        "rebuild did not upgrade the stale ingress: {output}"
    );
    ensure!(
        !output.contains("predates maintenance mode"),
        "rebuild still reported the stale-ingress fallback: {output}"
    );
    ensure!(
        !output.contains("A deployment is already running"),
        "rebuild deadlocked against its own deployment lock: {output}"
    );
    h.assert_site(STALE_INGRESS_SITE)?;
    h.assert_deployed(STALE_INGRESS_SITE)?;
    h.exec(&format!("grep -q __bonesdeploy_maintenance /srv/conf/{STALE_INGRESS_SITE}/nginx.conf"))?;
    Ok(())
}
