//! Serving a maintenance page to visitors while the site stays provisioned.

// The shared setup harness exposes methods this scenario does not call.
#![allow(dead_code)]

use anyhow::Result;

#[path = "setup/harness.rs"]
mod harness;

use harness::Harness;

const SITE: &str = "e2emaint";

fn site_response(h: &Harness) -> Result<String> {
    // Query the per-site nginx socket directly so the host router and DNS are
    // not part of the assertion.
    h.exec(&format!(
        "curl --silent --output /dev/null --write-out '%{{http_code}}' --unix-socket /run/{SITE}/nginx/nginx.sock http://localhost/"
    ))
}

#[test]
#[ignore = "requires a running Incus daemon; see e2e/README.md"]
fn maintenance_mode_serves_a_503_page_and_stops_on_request() -> Result<()> {
    let h = harness::shared_harness()?;
    let project = h.provision(SITE, "angular", &[])?;
    h.deploy(&project)?;
    h.assert_site(SITE)?;
    assert_eq!(site_response(&h)?.trim(), "200");

    let enabled = h.maintenance(&project, "on")?;
    assert!(enabled.contains("maintenance mode is on"), "{enabled}");
    assert_eq!(site_response(&h)?.trim(), "503");

    h.exec(&format!(
        "curl --silent --dump-header - --output /tmp/{SITE}-maintenance.html --unix-socket /run/{SITE}/nginx/nginx.sock http://localhost/ | grep -Fi 'retry-after: 300' && grep -Fiq 'maintenance' /tmp/{SITE}-maintenance.html"
    ))?;

    let status = h.maintenance(&project, "status")?;
    assert!(status.contains("Maintenance mode: on"), "{status}");

    h.maintenance(&project, "off")?;
    assert_eq!(site_response(&h)?.trim(), "200");
    let status = h.maintenance(&project, "status")?;
    assert!(status.contains("Maintenance mode: off"), "{status}");
    Ok(())
}
