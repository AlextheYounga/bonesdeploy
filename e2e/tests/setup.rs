//! Full first-time setup against a fresh Incus container, covering several
//! framework sites sharing one server.

use anyhow::{Context, Result, bail};
use e2e::project::SampleProject;

#[path = "setup/angular.rs"]
mod angular;
#[path = "setup/compose.rs"]
mod compose;
#[path = "setup/django.rs"]
mod django;
#[path = "setup/harness.rs"]
mod harness;
#[path = "setup/laravel.rs"]
mod laravel;
#[path = "setup/next.rs"]
mod next;
#[path = "setup/nuxt.rs"]
mod nuxt;
#[path = "setup/rails.rs"]
mod rails;
#[path = "setup/sveltekit.rs"]
mod sveltekit;
#[path = "setup/vue.rs"]
mod vue;

use harness::Harness;

fn run_native(
    site: &str,
    provision: fn(&Harness) -> Result<SampleProject>,
    assert_running: fn(&Harness) -> Result<()>,
    deploy: fn(&Harness, &SampleProject) -> Result<()>,
) -> Result<()> {
    let h = harness::shared_harness()?;
    let project = provision(&h)?;
    h.assert_artifact_only(site)?;
    assert_running(&h)?;
    deploy(&h, &project)?;
    h.assert_artifact_only(site)?;

    let first_release = h.current_release(site)?;
    project.write("e2e-release-marker.txt", "second release\n")?;
    h.commit(&project, "second artifact release")?;
    h.deploy(&project)?;
    let second_release = h.current_release(site)?;
    if second_release == first_release {
        bail!("{site} second release did not change current");
    }

    project.write("e2e-release-marker.txt", "failed release\n")?;
    h.commit(&project, "failed artifact release")?;
    let failed_deploy = {
        let _sabotage = h.sabotage_nginx(site)?;
        h.deploy(&project)
    };
    if failed_deploy.is_ok() {
        bail!("{site} deployment with a sabotaged nginx unit unexpectedly succeeded");
    }

    let active_release =
        h.current_release(site).context("failed activation did not leave a readable current release")?;
    if active_release != second_release {
        bail!("failed {site} activation restored {active_release:?}, expected second release {second_release:?}");
    }
    h.prune_releases(site, 1)?;
    h.assert_release_removed(&first_release)?;
    h.assert_artifact_only(site)?;
    Ok(())
}

// Angular is a static SPA, so first-time provisioning must serve the
// placeholder, deploy must build and publish static assets, and nginx must
// fall back to index.html for client-side routes. The shared run_native
// scenario then proves a second deploy advances current, a sabotaged
// activation keeps the prior release active, and pruning removes the oldest
// release without leaving non-artifact state behind.
#[test]
#[ignore = "requires a running Incus daemon; see e2e/README.md"]
fn angular() -> Result<()> {
    run_native("e2eangular", angular::provision, angular::assert_running, angular::deploy)
}

// Django must provision a Gunicorn service for the configured WSGI module and
// keep serving the placeholder until a real release is deployed. The shared
// run_native flow verifies deployment activation, failed-activation rollback,
// and release pruning for a native Python service.
#[test]
#[ignore = "requires a running Incus daemon; see e2e/README.md"]
fn django() -> Result<()> {
    run_native("e2edjango", django::provision, django::assert_running, django::deploy)
}

// Docker Compose sites must deploy multi-container stacks through the generic
// systemd unit, persist volume data across releases, and route traffic to the
// new stack only after readiness passes. This scenario also checks that an
// unhealthy Compose release restores the previous route and that pruning
// removes both the old release and its unreferenced Docker image.
#[test]
#[ignore = "requires a running Incus daemon with nested Docker; see e2e/README.md"]
fn docker_compose() -> Result<()> {
    let h = harness::shared_harness()?;
    compose::run(&h)
}

// Laravel must provision PHP-FPM, keep its worker service inactive while the
// placeholder is current, and start the worker once a real release is
// activated. The checks also verify application routing and that worker logs
// are owned by the site runtime identity, alongside the shared deploy,
// rollback, and prune guarantees.
#[test]
#[ignore = "requires a running Incus daemon; see e2e/README.md"]
fn laravel() -> Result<()> {
    run_native("e2elaravel", laravel::provision, laravel::assert_running, laravel::deploy)
}

// Next.js in server mode must provision the per-site Node service and route
// requests after deployment. The shared run_native scenario confirms the
// placeholder-to-release transition, rollback on a failed activation, and
// release pruning behave the same as for other native runtimes.
#[test]
#[ignore = "requires a running Incus daemon; see e2e/README.md"]
fn next_server() -> Result<()> {
    run_native("e2enextserver", next::provision_server, next::assert_server_running, next::deploy_server)
}

// Next.js in static mode must build to static assets served directly by nginx
// without a long-running application service. The shared scenario verifies
// deployment, rollback, and pruning for this static variant.
#[test]
#[ignore = "requires a running Incus daemon; see e2e/README.md"]
fn next_static() -> Result<()> {
    run_native("e2enextstatic", next::provision_static, next::assert_static_running, next::deploy_static)
}

// Nuxt in server mode must provision the per-site Node service and route
// requests after deployment. The shared run_native scenario confirms the
// placeholder-to-release transition, rollback on a failed activation, and
// release pruning behave the same as for other native runtimes.
#[test]
#[ignore = "requires a running Incus daemon; see e2e/README.md"]
fn nuxt_server() -> Result<()> {
    run_native("e2enuxtserver", nuxt::provision_server, nuxt::assert_server_running, nuxt::deploy_server)
}

// Nuxt in static mode must build to static assets served directly by nginx
// without a long-running application service. The shared scenario verifies
// deployment, rollback, and pruning for this static variant.
#[test]
#[ignore = "requires a running Incus daemon; see e2e/README.md"]
fn nuxt_static() -> Result<()> {
    run_native("e2enuxtstatic", nuxt::provision_static, nuxt::assert_static_running, nuxt::deploy_static)
}

// Rails must provision the Puma service for the selected Ruby version and keep
// serving the placeholder until a release is deployed. The shared run_native
// flow verifies deployment activation, rollback after failed activation, and
// pruning for a native Ruby service.
#[test]
#[ignore = "requires a running Incus daemon; see e2e/README.md"]
fn rails() -> Result<()> {
    run_native("e2erails", rails::provision, rails::assert_running, rails::deploy)
}

// SvelteKit must provision the per-site Node service built with its node
// adapter and route requests after deployment. The shared run_native scenario
// confirms placeholder handling, rollback on failed activation, and pruning
// for the server-rendered variant.
#[test]
#[ignore = "requires a running Incus daemon; see e2e/README.md"]
fn sveltekit() -> Result<()> {
    run_native("e2esveltekit", sveltekit::provision, sveltekit::assert_running, sveltekit::deploy)
}

// Vue is a static SPA, so provisioning must serve the placeholder and deploy
// must publish static assets through nginx. The shared run_native scenario
// verifies deployment success, rollback after a failed activation, and release
// pruning for the static variant.
#[test]
#[ignore = "requires a running Incus daemon; see e2e/README.md"]
fn vue() -> Result<()> {
    run_native("e2evue", vue::provision, vue::assert_running, vue::deploy)
}
