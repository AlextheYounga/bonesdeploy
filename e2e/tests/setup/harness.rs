use anyhow::{Context, Result, bail};

use e2e::container::Container;
use e2e::project::SampleProject;
use e2e::session::Session;
use e2e::{build, image, incus};

use std::ops::Deref;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, OnceLock};

const E2E_NODE_VERSION: &str = "24.19.0";
const NODE_TEMPLATES: &[&str] = &["angular", "django", "laravel", "next", "nuxt", "rails", "sveltekit", "vue"];
const SERVER_SETUP_ARGS: &[&str] = &["server", "setup", "--yes"];
const SITE_SETUP_ARGS: &[&str] = &["site", "setup", "--yes"];

use dtor::dtor;

static HARNESS: OnceLock<Mutex<Option<Harness>>> = OnceLock::new();

pub struct HarnessRef {
    _guard: MutexGuard<'static, Option<Harness>>,
}

impl Deref for HarnessRef {
    type Target = Harness;

    fn deref(&self) -> &Harness {
        match self._guard.as_ref() {
            Some(h) => h,
            None => std::process::abort(),
        }
    }
}

#[dtor(unsafe)]
fn teardown_harness() {
    if let Some(mutex) = HARNESS.get() {
        let mut guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
        drop(guard.take());
    }
}

pub fn shared_harness() -> Result<HarnessRef> {
    let mutex = HARNESS.get_or_init(|| Mutex::new(None));
    let mut guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
    if guard.is_none() {
        *guard = Some(Harness::create()?);
    }
    Ok(HarnessRef { _guard: guard })
}

pub struct Harness {
    artifacts: build::Artifacts,
    container: Container,
    host: String,
    session: Session,
    server_setup_complete: Mutex<bool>,
}

pub struct NginxSabotage<'a> {
    harness: &'a Harness,
    unit: String,
    restored: bool,
}

impl NginxSabotage<'_> {
    pub fn restore(&mut self) -> Result<()> {
        if self.restored {
            return Ok(());
        }
        let mut errors = Vec::new();
        if let Err(error) = self.harness.exec(&format!("systemctl unmask --runtime -- {}", self.unit)) {
            errors.push(format!("unmask: {error:#}"));
        }
        if let Err(error) = self.harness.exec("systemctl daemon-reload") {
            errors.push(format!("daemon-reload: {error:#}"));
        }
        if let Err(error) = self.harness.exec(&format!("systemctl restart -- {}", self.unit)) {
            errors.push(format!("restart: {error:#}"));
        }
        self.restored = true;
        if errors.is_empty() { Ok(()) } else { bail!("Failed to restore {}: {}", self.unit, errors.join("; ")) }
    }
}

impl Drop for NginxSabotage<'_> {
    fn drop(&mut self) {
        if !self.restored
            && let Err(error) = self.restore()
        {
            eprintln!("Failed to restore {} after E2E sabotage: {error:#}", self.unit);
        }
    }
}

impl Harness {
    pub fn create() -> Result<Self> {
        incus::check_server()?;
        let artifacts = build::artifacts()?;
        let base = image::ensure_base()?;
        let session = Session::create()?;

        let container = Container::launch(&base)?;
        container.wait_ready()?;
        container.authorize_root_key(&session.public_key()?)?;
        container.wait_active("ssh")?;
        // Pre-seed the locally built bonesremote so bootstrap uses this working tree.
        container.push_file(&artifacts.bonesremote, "/usr/local/bin/bonesremote", "0755")?;
        let host = container.ipv4()?;

        Ok(Self { artifacts, container, host, session, server_setup_complete: Mutex::new(false) })
    }

    pub fn provision(&self, site: &str, template: &str, framework_vars: &[&str]) -> Result<SampleProject> {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(format!("{template}.md"));
        let project = SampleProject::from_fixture(&self.session, &fixture)?;
        let mut init_args = vec![
            "init",
            "--non-interactive",
            "--project-name",
            site,
            "--branch",
            "main",
            "--host",
            &self.host,
            "--template",
            template,
        ];
        for framework_var in framework_vars {
            init_args.extend(["--framework-var", *framework_var]);
        }
        if template == "next" && framework_vars.contains(&"is_static=true") {
            project.configure_next_static()?;
        }
        project.bonesdeploy(&self.session, &self.artifacts.bonesdeploy, &init_args)?;
        if template == "laravel" {
            project.generate_laravel_app_key(&self.session, &self.artifacts.bonesdeploy)?;
        }
        project.assert_infrastructure(template)?;
        if NODE_TEMPLATES.contains(&template) {
            project.pin_node_version(E2E_NODE_VERSION)?;
        }
        project.commit(&self.session, "bonesdeploy init")?;
        self.setup_server(&project)?;
        project.bonesdeploy(&self.session, &self.artifacts.bonesdeploy, SITE_SETUP_ARGS)?;
        project.bonesdeploy(&self.session, &self.artifacts.bonesdeploy, &["secrets", "push"])?;
        self.assert_site(site)?;
        let manifest = project.bonesdeploy_output(&self.session, &self.artifacts.bonesdeploy, &["site", "manifest"])?;
        eprintln!("\n--- manifest for {site} ---\n{manifest}--- end manifest for {site} ---");
        Ok(project)
    }

    pub fn provision_compose(&self, site: &str, port: u16) -> Result<SampleProject> {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/compose.md");
        let project = SampleProject::from_fixture(&self.session, &fixture)?;
        project.bonesdeploy(
            &self.session,
            &self.artifacts.bonesdeploy,
            &[
                "init",
                "--non-interactive",
                "--project-name",
                site,
                "--branch",
                "main",
                "--host",
                &self.host,
                "--template",
                "none",
                "--runtime-backend",
                "docker",
            ],
        )?;
        project.configure_compose_port(port)?;
        project.assert_infrastructure("compose")?;
        project.commit(&self.session, "bonesdeploy init")?;
        self.setup_server(&project)?;
        project.bonesdeploy(&self.session, &self.artifacts.bonesdeploy, SITE_SETUP_ARGS)?;
        project.bonesdeploy(&self.session, &self.artifacts.bonesdeploy, &["secrets", "push"])?;
        self.assert_site(site)?;
        Ok(project)
    }

    pub fn deploy(&self, project: &SampleProject) -> Result<()> {
        project.bonesdeploy(&self.session, &self.artifacts.bonesdeploy, &["deploy"])
    }

    #[allow(dead_code, reason = "used by the rebuild scenario binary")]
    pub fn rebuild(&self, project: &SampleProject) -> Result<()> {
        project.bonesdeploy(&self.session, &self.artifacts.bonesdeploy, &["site", "rebuild", "--yes"])
    }

    #[allow(dead_code, reason = "used by the rebuild scenario binary")]
    pub fn rebuild_output(&self, project: &SampleProject) -> Result<String> {
        project.bonesdeploy_output(&self.session, &self.artifacts.bonesdeploy, &["site", "rebuild", "--yes"])
    }

    #[allow(dead_code, reason = "used by the maintenance scenario binary")]
    pub fn maintenance(&self, project: &SampleProject, action: &str) -> Result<String> {
        let mut args = vec!["site", "maintenance", action];
        if action == "on" {
            args.push("--yes");
        }
        project.bonesdeploy_output(&self.session, &self.artifacts.bonesdeploy, &args)
    }

    pub fn commit(&self, project: &SampleProject, message: &str) -> Result<()> {
        project.commit(&self.session, message)
    }

    fn setup_server(&self, project: &SampleProject) -> Result<()> {
        let mut complete = self.server_setup_complete.lock().unwrap_or_else(|error| error.into_inner());
        if !*complete {
            project.bonesdeploy(&self.session, &self.artifacts.bonesdeploy, SERVER_SETUP_ARGS)?;
            *complete = true;
        }
        Ok(())
    }

    pub fn assert_site(&self, site: &str) -> Result<()> {
        self.exec("id deploy")?;
        self.exec("! id git")?;
        self.exec("bonesremote version")?;
        self.exec("systemctl is-active --quiet nginx")?;
        self.exec(&format!(
            "systemctl is-active --quiet {site}.target && systemctl is-active --quiet {site}-nginx.service && test -d /srv/sites/{site}"
        ))?;
        self.exec(&format!(
            "test \"$(stat -c '%U:%G:%a' /usr/local/bin/bonesremote)\" = 'root:root:755' && test \"$(stat -c '%U:%G:%a' /root/.config/bonesremote/sites/{site})\" = 'root:root:700'"
        ))?;
        self.exec(&format!(
            "test -f /srv/sites/{site}/shared/.env && test -d /srv/sites/{site}/releases/19700101_000000"
        ))?;
        Ok(())
    }

    pub fn assert_artifact_only(&self, site: &str) -> Result<()> {
        self.exec(&format!(
            "! find /srv/sites/{site} -type d -name .git -print -quit | grep -q . && \
             test ! -d /root/.config/bonesremote/sites/{site}/tmp && \
             ! systemctl list-unit-files --type=service --no-legend | grep -Fq -- {site}-build.service"
        ))?;
        Ok(())
    }

    pub fn prune_releases(&self, site: &str, keep: usize) -> Result<()> {
        self.exec(&format!("bonesremote release prune --site {site} --keep {keep}"))?;
        Ok(())
    }

    pub fn assert_release_removed(&self, release: &str) -> Result<()> {
        self.exec(&format!("test ! -d {release}"))?;
        Ok(())
    }

    pub fn assert_compose_release_images(&self, site: &str) -> Result<()> {
        self.exec(&format!(
            "release=$(readlink -f /srv/sites/{site}/current) && \
             test -s \"$release/.bonesdeploy-compose-images.json\" && \
             test -s \"$release/.bonesdeploy-compose.override.yaml\" && \
             for tag in $(grep -o '\"tag\"[[:space:]]*:[[:space:]]*\"[^\"]*\"' \"$release/.bonesdeploy-compose-images.json\" | sed -E 's/.*\"([^\"]*)\"$/\\1/'); do \
                 grep -Fq \"$tag\" \"$release/.bonesdeploy-compose.override.yaml\" && docker image inspect \"$tag\" >/dev/null || exit 1; \
             done"
        ))?;
        Ok(())
    }

    pub fn compose_image_tag(&self, release: &str) -> Result<String> {
        self.exec(&format!(
            "grep -o '\"tag\"[[:space:]]*:[[:space:]]*\"[^\"]*\"' {release}/.bonesdeploy-compose-images.json | sed -E 's/.*\"([^\"]*)\"$/\\1/' | sed -n '1p'"
        ))
        .map(|tag| tag.trim().to_string())
    }

    pub fn assert_image_removed(&self, tag: &str) -> Result<()> {
        self.exec(&format!("! docker image inspect {tag} >/dev/null 2>&1"))?;
        Ok(())
    }

    pub fn assert_service(&self, service: &str) -> Result<()> {
        self.exec(&format!("systemctl is-active --quiet {service}"))?;
        Ok(())
    }

    pub fn assert_service_condition_skipped(&self, service: &str) -> Result<()> {
        self.exec(&format!(
            "test \"$(systemctl show --property=LoadState --value -- {service})\" = loaded && \
             test \"$(systemctl show --property=ConditionResult --value -- {service})\" = no && \
             ! systemctl is-active --quiet {service}"
        ))?;
        Ok(())
    }

    pub fn current_release(&self, site: &str) -> Result<String> {
        Ok(self.exec(&format!("readlink -f /srv/sites/{site}/current"))?.trim().to_string())
    }

    pub fn sabotage_nginx(&self, site: &str) -> Result<NginxSabotage<'_>> {
        let unit = format!("{site}-nginx.service");
        self.exec(&format!("systemctl mask --runtime -- {unit}"))?;
        Ok(NginxSabotage { harness: self, unit, restored: false })
    }

    pub fn write_laravel_probe(&self, site: &str, marker: &str) -> Result<()> {
        self.exec(&format!(
            "printf '%s\\n' '<?php error_log(\"{marker}\"); header(\"Content-Type: text/plain\"); echo \"{marker}\";' > /srv/sites/{site}/current/public/index.php"
        ))?;
        Ok(())
    }

    pub fn assert_route(&self, site: &str, expected_content: &str) -> Result<()> {
        self.assert_route_path(site, "/", expected_content)
    }

    pub fn assert_route_path(&self, site: &str, path: &str, expected_content: &str) -> Result<()> {
        let response = self.route_response(site, path)?;
        if response.contains(expected_content) {
            Ok(())
        } else {
            bail!("Route {path} for {site} did not contain {expected_content:?}: {response}")
        }
    }

    pub fn assert_deployed(&self, site: &str) -> Result<()> {
        self.exec(&format!(
            "test \"$(readlink -f /srv/sites/{site}/current)\" != /srv/sites/{site}/releases/19700101_000000"
        ))?;
        let response = self.route_response(site, "/")?;
        if response.contains("It's Working!") {
            bail!("Route for {site} still served the placeholder: {response}")
        }
        Ok(())
    }

    pub fn assert_owner(&self, path: &str, owner: &str) -> Result<()> {
        self.exec(&format!("test \"$(stat -c '%U:%G' {path})\" = '{owner}'"))
            .with_context(|| format!("Expected {path} to be owned by {owner}"))?;
        Ok(())
    }

    pub fn exec(&self, script: &str) -> Result<String> {
        self.container.exec(script)
    }

    fn route_response(&self, site: &str, path: &str) -> Result<String> {
        let socket = format!("/run/{site}/nginx/nginx.sock");
        self.exec(&format!(
            "curl --silent --show-error --fail --max-time 10 --unix-socket {socket} http://localhost{path}"
        ))
    }
}

#[test]
fn shared_server_lifecycle_runs_baseline_once_before_each_site_setup() {
    assert_eq!(SERVER_SETUP_ARGS, ["server", "setup", "--yes"]);
    assert_eq!(SITE_SETUP_ARGS, ["site", "setup", "--yes"]);
}
