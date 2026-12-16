# Architecture reference

This is the concrete map of the four Rust components. See
[`docs/ARCHITECTURE.md`](../ARCHITECTURE.md) for dependency and placement rules.

## `bonesdeploy-core`

- `config/model.rs`: canonical `Bones`, `Runtime`, `Backup`, build settings,
  runtime backend, defaults, and validation.
- `config/local_env.rs`: sole parser/writer for the project `.env`.
- `config/project.rs`: parses, validates, and serializes the committed
  `config.ron` shared with BonesRemote.
- `paths.rs` and `paths/deployment.rs`: shared constants and the complete typed
  server-side `DeploymentPaths` representation.

## `bonesdeploy`

- `cli/`: Clap arguments and async dispatch.
- `commands/server/`: server setup, helpers, and server doctor orchestration.
- `commands/site/`: site setup, rebuild, runtime, manifest, deletion, SSL, Quick
  Tunnel, status, doctor, import, export, and releases.
- `commands/update/`: binary updates and managed template refresh.
- `infra/ssh.rs`: local-to-server SSH transport for BonesRemote and read-only
  command integrations. It is not used to recreate provisioning operations.
- `infra/git.rs`: local source provenance and Git operations.
- `build/`: local native/Compose artifact production.

Provisioning handlers load `Bones` and call `bonesinfra` functions directly.
There is no provisioning request JSON or child process.

## `bonesinfra`

### Foundation

- `context.rs`: validated `ServerContext` and `ProvisioningContext` derived
  directly from `Bones`, plus structured template data.
- `frameworks/mod.rs`: interpreter for the installed declarative framework
  definition; `frameworks/values.rs` resolves definition values and renders
  service commands and paths from them.
- `execution.rs`: RustInfra inventory construction, SSH execution, live
  terminal/plain-text reporting, and stable provisioning reports.
- `templates.rs`: traversal-safe resolution against project-local managed and
  package template roots.
- `lib.rs`: embedded managed template snapshot materialization and safe
  rejection of legacy `infra/custom/`; framework definition fallback lives in
  `frameworks/mod.rs` and core package lookup.

### Frameworks

`bonesdeploy-core/frameworks/<name>/` contains built-in packages and is included
in the published crate so the CLI and provisioning library embed the same files.
The shared `src/frameworks/` interpreter validates the framework
definition stored in `infra/config.ron` and returns the runtime plan used by
both runtime provisioning and manifest declarations. Initialization embeds the
selected package definition there; it does not install `framework.ron` as a
project file. The interpreter does not dispatch on a framework identifier.

Framework plans identify static roots or application services, language
runtimes, proxy shape, AppArmor execution/writable paths, and shared
directories. Site setup supplies one generic placeholder. Docker backend
selection bypasses native framework provisioning and uses the Compose plan.

Native Node, Python, and Ruby runtimes use the pinned mise installer with exact
versions declared by the selected framework configuration. Builds and hosts
install into separate caches/stores; provisioning exposes each selected host
runtime through a site-local link, and services execute that link directly.
Build artifacts record Python and Ruby interpreter identity so prepare can
reject ABI-incompatible artifacts before application checks or migrations.
Builds resolve runtime versions exactly as provisioning does: explicit
`runtime` configuration, then the installed framework definition, then the
built-in framework default, which keeps legacy snapshots building (Django
declares Python `3.14.0`). PHP/FPM and Compose runtime handling are unchanged.

### Provisioning

- `provisioning/server.rs`: supported-host fact validation, baseline packages,
  etckeeper, AppArmor, firewall, fail2ban, unattended upgrades, deploy identity,
  SSH hardening, BonesRemote installation, and sudoers.
- `provisioning/helpers.rs`: optional administrator helper packages.
- `provisioning/site.rs`: runtime identity, canonical directories, and
  placeholder release.
- `provisioning/backup.rs`: encrypted Borg repository, passphrase, and backup
  cron provisioning.
- `provisioning/operations.rs`: shared named operation registration and shell
  registration; argument quoting is the cross-crate contract in
  `bonesdeploy-core::shell_quote`.
- `provisioning/plan.rs`: ordered phases of independent provisioning chains;
  chains in one phase run concurrently and operation accounting is merged.
- `provisioning/runtime/`: native framework and Compose orchestration, language
  runtimes, AppArmor, nginx, systemd targets/services, placeholders, and
  validation.
- `provisioning/ssl.rs`: Certbot webroot issuance and staged TLS router update.
- `provisioning/tunnel.rs`: explicit Cloudflared install/start/stop lifecycle,
  independent of the normal site target.
- `provisioning/maintenance.rs`: renders the site maintenance page and toggles
  the marker that the per-site nginx configuration checks per request.
- `provisioning/deletion.rs`: validated service-first teardown.

Every mutating plan uses RustInfra operations and finishes with etckeeper where
the previous provisioning behavior did. The backup passphrase uses a
domain-specific stateful operation that uploads in-memory content without
placing the secret in a workstation file or shell argument.

RustInfra file-operation modes use `FileMode` values constructed from Unix
permission bits, such as `FileMode::from_bits(0o700)`. Raw integers are not
accepted.

Public provisioning APIs use `prepare_*` for offline plan construction and
`apply_*` for execution. Setup plans are phased `ProvisioningPlan`s: independent
chains (for example package installation and file/service configuration) run
concurrently, while a later phase waits for every chain in the previous phase.
Single-shot lifecycle plans stay one sequential chain. Shared path composition
belongs to `bonesdeploy-core::paths`; cross-process config/resource names belong
to `bonesdeploy-core::names`.

### Manifest

- `manifest/declarations.rs`: common, backend, service, and framework-derived
  artifact/service inventory.
- `manifest/inspection.rs`: read-only RustInfra filesystem, command, and
  systemd facts; typed strategy/artifact/service/Compose reports.
- `manifest/obsolete.rs`: discovery of project-derived leftovers that current
  declarations no longer contain, restricted to managed namespaces.
- `manifest.rs`: stable deletion-plan JSON and path/service validation.

Artifact states are `present`, `missing`, or `wrong-kind`. Deletion rejects
relative paths, parent traversal, retained Borg data, unrelated system paths,
and non-project service units. A persisted plan is always revalidated against
the current configuration before execution.

### Templates

- `templates/`: managed Linux templates and scripts.
- `bonesdeploy-core/frameworks/<name>/`: built-in definitions, environment examples,
  optional package templates, and deployment scripts.

Materialization copies the embedded sources to `infra/templates/` atomically and
installs framework package templates under `infra/framework/` and scripts under
`infra/deployment/`; the selected definition is embedded in `infra/config.ron`.
No Python-based BonesInfra process, wheel, pip environment, or subprocess
participates in provisioning. Framework applications may still use managed
Python or another framework runtime.

## `bonesremote`

- `control_plane.rs`: parses the synchronized `config.ron` snapshot.
- `release/`: staging, artifact verification, sealing, activation, rollback,
  pruning, persisted state, and locking.
- `runtime/`: native systemd and Compose deployment-time control.
- `shared/`: secret/environment installation and transactional shared-data
  import/export behavior.
- `commands/doctor/`: root-owned server/site security and readiness checks.

BonesRemote owns deployment-time mutation and locking. BonesInfra owns
provisioning-time desired state. BonesRemote never invokes BonesInfra.

## Main command flows

### Server setup

```text
bonesdeploy server setup
  → load Bones
  → bonesinfra::provisioning::apply_server_setup
  → validate host facts
  → RustInfra plan + SSH execution
  → server doctor
```

### Site setup/runtime

```text
bonesdeploy site setup
  → server readiness
  → bonesinfra::provisioning::apply_site_setup
  → bonesinfra::provisioning::apply_runtime
  → site doctor
```

### Manifest/delete

```text
site manifest
  → bonesinfra::manifest::inspect
  → read-only RustInfra facts
  → typed text or JSON presentation

site delete
  → resolve and display typed DeletionPlan
  → confirmation
  → serialize, parse, and revalidate plan
  → bonesinfra::provisioning::apply_site_delete
  → tear down ingress, then remove exclusively owned Certbot lineage
  → BonesRemote registration cleanup

site rebuild
  → server doctor, project readiness, manifest inspection
  → apply_site_setup (site keeps serving)
  → hold BonesRemote deployment lock over SSH flock
  → apply_runtime (switch)
  → site doctor and manifest regression verification
  → discover obsolete artifacts, revalidate plan, clean up
```

### Deploy

```text
bonesdeploy deploy
  → local build and artifact
  → sync config.ron as the control-plane snapshot
  → sudo -n bonesremote deploy --site <site>
  → BonesRemote locked release lifecycle
```
