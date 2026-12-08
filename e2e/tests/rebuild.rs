//! Rebuilding one site in place after its tool or template inputs change.

// The shared setup harness exposes methods this scenario does not call.
#![allow(dead_code)]

use anyhow::{Context, Result, ensure};

#[path = "setup/harness.rs"]
mod harness;

use harness::Harness;

const SITE: &str = "e2erebuild";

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
