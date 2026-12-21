//! Serving a maintenance page to visitors while the site stays provisioned.

// The shared setup harness exposes methods this scenario does not call.
#![allow(dead_code)]

use anyhow::Result;

#[path = "setup/harness.rs"]
mod harness;

use harness::Harness;

const SITE: &str = "e2emaint";
const STALE_INGRESS_SITE: &str = "e2emaintold";

fn site_response(h: &Harness, site: &str) -> Result<String> {
    // Query the per-site nginx socket directly so the host router and DNS are
    // not part of the assertion.
    h.exec(&format!(
        "curl --silent --output /dev/null --write-out '%{{http_code}}' --unix-socket /run/{site}/nginx/nginx.sock http://localhost/"
    ))
}

// Enabling maintenance mode must switch a deployed site from its normal
// response to a 503 page with a retry hint while reporting the state, and
// disabling it must restore the live application. This verifies the operator's
// maintenance toggle end to end through nginx and the CLI status output rather
// than only checking that a configuration flag was written.
#[test]
#[ignore = "requires a running Incus daemon; see e2e/README.md"]
fn maintenance_mode_serves_a_503_page_and_stops_on_request() -> Result<()> {
    let h = harness::shared_harness()?;
    let project = h.provision(SITE, "angular", &[])?;
    h.deploy(&project)?;
    h.assert_site(SITE)?;
    assert_eq!(site_response(&h, SITE)?.trim(), "200");

    let enabled = h.maintenance(&project, "on")?;
    assert!(enabled.contains("maintenance mode is on"), "{enabled}");
    assert_eq!(site_response(&h, SITE)?.trim(), "503");

    h.exec(&format!(
        "response=\"$(curl --silent --dump-header - --unix-socket /run/{SITE}/nginx/nginx.sock http://localhost/)\" && printf '%s' \"$response\" | grep -Fi 'retry-after: 300' && printf '%s' \"$response\" | grep -Fiq 'maintenance'"
    ))?;

    let status = h.maintenance(&project, "status")?;
    assert!(status.contains("Maintenance mode: on"), "{status}");

    h.maintenance(&project, "off")?;
    assert_eq!(site_response(&h, SITE)?.trim(), "200");
    let status = h.maintenance(&project, "status")?;
    assert!(status.contains("Maintenance mode: off"), "{status}");
    Ok(())
}

// Sites provisioned before maintenance mode existed have an nginx config
// without the maintenance block; turning maintenance on must install that
// capability instead of silently leaving the site unguarded. The test removes
// the installed ingress config first, then confirms the 503 response and the
// managed block are present and that turning maintenance off restores service.
#[test]
#[ignore = "requires a running Incus daemon; see e2e/README.md"]
fn maintenance_on_adopts_an_ingress_that_predates_maintenance_mode() -> Result<()> {
    let h = harness::shared_harness()?;
    let project = h.provision(STALE_INGRESS_SITE, "angular", &[])?;
    h.deploy(&project)?;
    h.assert_site(STALE_INGRESS_SITE)?;

    // Simulate a site provisioned before maintenance mode existed: the
    // installed per-site nginx configuration has no maintenance block.
    h.exec(&format!("rm /srv/conf/{STALE_INGRESS_SITE}/nginx.conf"))?;

    let enabled = h.maintenance(&project, "on")?;
    assert!(enabled.contains("maintenance mode is on"), "{enabled}");
    assert_eq!(site_response(&h, STALE_INGRESS_SITE)?.trim(), "503");
    h.exec(&format!("grep -q __bonesdeploy_maintenance /srv/conf/{STALE_INGRESS_SITE}/nginx.conf"))?;

    h.maintenance(&project, "off")?;
    assert_eq!(site_response(&h, STALE_INGRESS_SITE)?.trim(), "200");
    Ok(())
}
