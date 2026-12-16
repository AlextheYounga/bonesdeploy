# Architecture

The exhaustive module inventory lives in
[`docs/architecture/reference.md`](architecture/reference.md). This document
answers the more important question: where does behavior belong?

## Architecture diagrams

Open [`architecture.html`](architecture.html) in a browser for self-contained,
offline diagrams of system boundaries, crate dependencies, provisioning, the
release lifecycle, and per-site isolation.

The diagram sources live in `docs/architecture/*.d2`; the page layout lives in
`docs/architecture/page.html`. Install [D2](https://d2lang.com/tour/install/)
(tested with 0.10.1), then regenerate the committed HTML from the repository root:

```bash
bash scripts/generate-architecture.sh
```

The script resolves paths relative to its own location. No browser, JavaScript
runtime, or network access is
required to generate or view the page once D2 is installed. Keep the D2 sources
and generated HTML in sync when architecture changes.

## System shape

```text
bonesdeploy-core                 bonesdeploy
  Bones configuration             local CLI and orchestration
  DeploymentPaths                 prompts, Git, GPG, SSH
  shared validation                      │
          ▲                              ▼ direct Rust calls
          │                          bonesinfra
          │                            provisioning plans
          │                            RustInfra SSH execution
          │                            framework and Linux services
          │                              │
          └──────────────────────────────┤ shared types
                                         ▼
                                    target host

bonesdeploy ──SSH exact commands──> bonesremote
                                    release lifecycle, locking,
                                    activation, rollback, shared data
```

- `bonesdeploy-core` owns the vocabulary shared by every Rust component:
  `Bones`, validation, the synchronized server snapshot, and `DeploymentPaths`.
- `bonesdeploy` owns user interaction and orchestration. Provisioning command
  handlers are thin: load `Bones`, call a typed BonesInfra entry point, and
  present the result.
- `bonesinfra` is a Rust library. It derives a `ProvisioningContext` directly
  from `Bones`, prepares RustInfra operations, and executes them over SSH. It
  has no subprocess, JSON request, Python, wheel, pip, or virtualenv boundary.
- `bonesremote` owns deployment-time state changes. It never calls BonesInfra.

## Dependency direction

`bonesdeploy-core` is the shared leaf. `bonesinfra`, `bonesdeploy`, and
`bonesremote` depend on it. `bonesdeploy` depends on `bonesinfra` and invokes it
directly. BonesInfra must not depend on CLI presentation or BonesRemote release
internals.

RustInfra is the generic provisioning engine. Generic facts and operations
belong there. BonesInfra operations should represent BonesDeploy domain
behavior such as installing a backup passphrase or resolving a site manifest.

## Ownership map

| Responsibility | Canonical owner |
| --- | --- |
| Project configuration and validation | `bonesdeploy-core::config` |
| Runtime backend predicates and artifact/backend compatibility | `bonesdeploy-core` (`RuntimeBackend`, `ArtifactKind::matches_backend`) |
| Product-owned filesystem layout | `bonesdeploy-core::paths::DeploymentPaths` |
| CLI prompts and command composition | `crates/bonesdeploy/src/commands` |
| SSH/Git/GPG integrations | `crates/bonesdeploy/src/infra` and `commands/secrets` |
| Provisioning inventory and execution | `crates/bonesinfra/src/execution.rs` |
| Phased concurrent provisioning plans | `crates/bonesinfra/src/provisioning/plan.rs` |
| Framework package contract | `bonesdeploy-core::framework` |
| Framework package selection and installation | `crates/bonesdeploy/src/assets/frameworks.rs` |
| Installed framework interpretation | `crates/bonesinfra/src/frameworks/` |
| Server/site/runtime/SSL/tunnel plans | `crates/bonesinfra/src/provisioning/` |
| Shared operation registration and quoting | `crates/bonesinfra/src/provisioning/operations.rs` and `bonesdeploy-core::shell_quote` |
| Cross-process config/resource names | `crates/bonesdeploy-core/src/names.rs` |
| Manifest declarations, inspection, deletion safety | `crates/bonesinfra/src/manifest/` |
| Release lifecycle and site mutation locks | `crates/bonesremote/src/release` |
| Managed template sources | `crates/bonesinfra/templates/` |
| Project-authoritative template snapshot | `infra/templates/` |

## Project-owned infrastructure

Initialized projects contain:

```text
infra/
├── deployment/  # framework build and prepare scripts
├── framework/   # optional package templates
├── templates/   # managed privileged rendering inputs
└── secrets/     # encrypted project secrets
```

BonesDeploy embeds managed privileged templates from `crates/bonesinfra/templates/`
and atomically refreshes `infra/templates/`. The framework definition and
selected answers live in `infra/config.ron`; the source `framework.ron` is not
installed as a project file. Package templates, when present, are installed
under `infra/framework/` and resolved only within that directory.

`infra/custom/` is temporarily unsupported. New projects do not create it. Any
command that could provision or refresh infrastructure rejects an existing
directory before changing managed files, leaving the project-owned content
untouched for deliberate archival or removal.

## Frameworks

Built-in packages live under `crates/bonesdeploy-core/frameworks/`, which is
embedded by the shared core crate and included in published Cargo packages.
Local packages selected with `bonesdeploy init --template <directory>` have the
same layout and contract. Their source `infra/framework/framework.ron` declares
variants, installers, web shape, services, permissions, shared directories,
and build capabilities; init embeds that definition in `infra/config.ron`
alongside the selected answers and does not install the RON file itself. The
shared interpreter in `bonesinfra/src/frameworks/mod.rs` resolves those facts
into runtime plans without matching framework identifiers.

`provisioning/runtime/` interprets runtime plans using Rust-owned privileged
capabilities. Packages cannot add arbitrary privileged hooks or choose system
paths. Path joining remains in `bonesdeploy-core::paths`, and shared
configuration/resource names live in `bonesdeploy-core::names`.

Site setup always creates one generic static placeholder. Dynamic application
services remain stopped while `current` points at that placeholder and start
after a real release is activated.

Native frameworks use host systemd, nginx, and AppArmor. Docker-backed sites
install Docker Engine and the Compose plugin, run the project stack through a
generic systemd unit, and add managed nginx ingress only when a Compose port is
configured. BonesRemote remains responsible for release-time Compose commands.

## Provisioning flow

1. A command loads and validates `Bones`.
2. BonesInfra derives `ProvisioningContext` and canonical `DeploymentPaths`.
3. `TemplateResolver` resolves managed templates from committed
   `infra/templates/` and optional package templates from
   `infra/framework/templates/`, without permitting traversal.
4. A focused provisioning module builds a phased `ProvisioningPlan` of typed
   `PreparedDeploy` chains.
5. `ProvisioningRuntime` executes every phase through RustInfra and merges
   stable operation accounting from each chain.

Server setup also validates Debian 12+ or Ubuntu 24.04+ on x86_64 before
mutation. Trust-boundary values such as project names, hosts, ports, domains,
emails, framework booleans, versions, and internal ports are validated before
they enter paths or commands.

## Provisioning concurrency

A `ProvisioningPlan` groups independent chains into ordered phases. Chains
inside one phase run concurrently over separate SSH connections, while each
chain keeps its operations in registration order. A phase starts only after
every chain in the previous phase succeeded, so a failure lets in-flight chains
finish but stops later phases.

Server setup installs packages and the configuration that depends on them
(firewall, fail2ban, unattended upgrades, BonesRemote, sudoers) in one chain
while deploy identity, kernel-module, and SSH hardening operations run in
another; a final etckeeper phase records both. Runtime setup runs the slow
package or language-runtime install beside independent filesystem, systemd,
nginx, and AppArmor configuration, and activates services only after both
chains finish.

Concurrency is bounded by host mutation contracts:

- every APT operation stays in one chain because dpkg accepts a single writer;
- systemd, AppArmor, and nginx validation/reload operations stay ordered within
  one chain;
- site activation and the final etckeeper record run after every earlier chain.

Single-shot lifecycle plans (`ssl`, `tunnel`, helpers, deletion) remain one
sequential chain.

## Manifest and deletion

The typed manifest combines common, service, backend, and framework
declarations. Read-only RustInfra facts resolve artifact kind/state and systemd
health. JSON output contains metadata only, never file contents or secrets.

Deletion resolves a secret-free plan locally, displays it for confirmation,
serializes it, and re-parses/revalidates it immediately before execution.
Validation permits only site-owned or precisely derived system paths and
services. The Borg repository and passphrase are retained; the scheduled cron
entry is removed. Services stop before artifacts are removed, and nested paths
are removed before their parents.

`site rebuild` discovers obsolete leftovers through the same declaration and
validation model. Only project-derived systemd units, their requirement links,
and files in the site's managed configuration paths are candidates; retained
backup, TLS, shared, Docker, and release data are never reported. Cleanup
revalidates the persisted plan before removal and reuses the deletion
execution path.

## Adding behavior

- Add a global setting or validation rule in `bonesdeploy-core`.
- Add a product-owned path to `DeploymentPaths`.
- Add a built-in framework package under `crates/bonesdeploy-core/frameworks/<name>/`, or initialize a
  project from a local package directory. Extend the shared contract and
  interpreter only when a genuinely new privileged capability is required.
- Add shared host behavior to the focused BonesInfra provisioning module.
- Add a generic reusable fact or operation to RustInfra rather than wrapping a
  private command abstraction.
- Add deployment-time state changes to the existing BonesRemote lifecycle and
  acquire its site mutation lock.

Do not add a second configuration model, provisioning transport, release
lifecycle, path vocabulary, or SSH implementation.
