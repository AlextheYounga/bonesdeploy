# Site Rebuild Command

## Idea

### Request

Add a `bonesdeploy site rebuild` command that reapplies a project's remote
runtime in place after a BonesDeploy upgrade or an `infra/` template change, so
operators no longer delete and recreate a site to pick up tool-owned changes.
The command must converge the existing site instead of staging a parallel one,
must not deploy an application release, and must be safely rerunnable.

### Problem

Today `site setup` and `site runtime` converge most runtime files, but nothing
reconciles the whole site against the current tool and template generation and
nothing removes files that the current manifest no longer declares. Operators
either leave stale systemd units and configuration behind or wipe the site and
lose availability. A rebuild also needs to run its mutation phase without racing
a release deploy, and it needs a clear failure contract because the previous
runtime generation cannot be restored cheaply.

### Definitions

**Rebuild:** Reapplying the current project configuration and managed templates
to an existing site in place, preserving application data and the active
release.

**Switch:** The maintenance-window phase where managed runtime files replace the
live ones and services restart. It begins after prepare and ends after
verification.

**Obsolete artifact:** A file or link inside a namespace BonesDeploy manages
that the current manifest declarations no longer contain. Candidates are limited
to project-derived systemd units (including their target requirement links) and
files inside the site's managed configuration paths such as the project
configuration root and the project's nginx site entries.

**Retained material:** `shared/` contents, the Borg repository, passphrase, and
backup schedule, TLS material, Docker volumes and named data, the active release
and release history, and host-wide resources.

**Deployment lock:** The per-site exclusive lock owned by BonesRemote at
`/root/.config/bonesremote/sites/.<site>.deployment.lock`. Release commands hold
it for a mutation; rebuild holds the same file while it switches the runtime.

### Desired outcome

`bonesdeploy site rebuild` runs a no-downtime preflight, prepares the site base,
switches the runtime under the deployment lock, verifies the site and manifest
before any cleanup, and then removes obsolete artifacts through a validated,
secret-free plan. It prints the same success and next-step vocabulary as
`site setup`, and it can be rerun at any point in the sequence.

### Scope

This change includes:

- Manifest obsolete-artifact discovery and a revalidated removal path in
  BonesInfra.
- A preflight that warns about uncommitted Git changes and an older remote
  BonesRemote binary without blocking.
- Holding the existing site deployment lock across the switch and verification.
- Manifest regression verification before cleanup and loud rerun guidance when
  it fails.
- Tests for obsolete plan safety, preflight gating, version comparison, and
  manifest regression detection, plus an ignored end-to-end scenario.
- User, agent, and feature documentation.

### Constraints

- Only the existing idempotent provisioning paths may change a live site.
- Deletion safety must not be weakened: obsolete removal reuses `DeletionPlan`
  validation, its retained set, and the existing deletion execution path.
- The command must not modify BonesRemote unless no CLI-side lock is possible.
- The command must not deploy, build, or roll back an application release.

### Exclusions

This change does not stage a parallel site, snapshot the previous runtime for
rollback, remove AppArmor profiles or PHP-FPM pools whose names changed, prune
release directories, or alter `deploy`, `rollback`, and `update` behavior. It
does not add a new locking scheme.

## Plan

### Current behavior

`site setup` runs server readiness, `apply_site_setup`, `apply_runtime`, and
`site doctor`. `site runtime` reapplies the runtime but performs no verification
or cleanup. Both rely on convergent provisioning, so they refresh declared files
but leave undeclared leftovers alone. Release commands serialize on the
BonesRemote deployment lock; no CLI command can hold that lock across an
external provisioning phase.

### Intended behavior

Rebuild runs five phases:

1. Preflight: local project readiness, `server doctor`, config load,
   best-effort uncommitted-change and remote-version warnings, a read-only
   manifest inspection, and the maintenance-window confirmation.
2. Prepare: `apply_site_setup`, which is convergent and leaves the current
   release serving.
3. Switch: acquire the site deployment lock, then `apply_runtime` so managed
   files, daemon reload, nginx reload, and service restarts happen through the
   existing idempotent path.
4. Verify: `site doctor` plus a second manifest inspection that fails when a
   previously present artifact or running service regressed.
5. Cleanup: discover obsolete artifacts, list them, and remove them with
   revalidation. Then release the lock and print next steps.

### Approach

Obsolete discovery lists only the candidate namespaces with read-only
RustInfra find facts, classifies entries by project-derived names, removes
declared and retained paths from the listing, and builds a `DeletionPlan` that
is validated immediately and again when the persisted JSON is executed.

The switch phase cannot hold the BonesRemote lock through an existing command:
no command exposes a hold, and adding one would modify BonesRemote. The CLI
therefore opens a dedicated privileged SSH channel whose remote guard takes the
same lock file with a non-blocking `flock`, signals readiness through a unique
`/run` marker, and holds until the channel closes. The lock is released by EOF,
so a crashed or killed CLI cannot strand it, and a running deploy causes an
immediate failure.

Runtime staging and pre-validation were considered and skipped for v1. Rendering
candidates into a separate prefix would require the provisioning context to
carry staging paths through file, systemd, nginx, and AppArmor operations;
post-apply doctor plus manifest regression verification provides the safety
without that invasive change.

### Responsibilities and boundaries

`crates/bonesinfra/src/manifest/obsolete.rs` owns candidate namespaces, listing,
classification, and obsolete plan construction. It reuses the manifest
declarations as the protected set.

`crates/bonesinfra/src/provisioning/deletion.rs` owns execution and revalidates
the persisted plan before stopping units or removing files, reusing the existing
stop and remove helpers.

`crates/bonesdeploy/src/commands/site/rebuild/` owns phase orchestration,
preflight checks, manifest regression comparison, and the deployment-lock guard.
`crates/bonesdeploy/src/infra` owns the best-effort remote version probe.

### Affected areas

- `crates/bonesinfra/src/manifest/` for discovery, classification, and tests.
- `crates/bonesinfra/src/provisioning/deletion.rs` for cleanup execution.
- `crates/bonesdeploy/src/cli/` and `commands/site/` for arguments, dispatch,
  orchestration, and prompts.
- `crates/bonesdeploy/tests/` and `e2e/tests/` for gating and end-to-end tests.
- `README.md`, `CONTEXT.md`, embedded skill docs, and this specification.

### Decisions

- Rebuild converges in place. A staging site would double resource usage and
  complicate nginx, TLS, and data wiring for no benefit.
- The deployment lock is the BonesRemote lock file, acquired with `flock` over a
  crash-safe SSH channel rather than a second locking scheme.
- Obsolete discovery is limited to project-derived systemd units, requirement
  links, project configuration files, and project nginx entries. AppArmor and
  PHP-FPM leftovers need service-specific unload or reload semantics that the
  deletion path does not own.
- Discovery lists files and links only. Directories are never removed by cleanup
  because a recursive delete could reach retained or user data.
- Verification compares regressions, not absolute health: a site may legitimately
  have missing SSL artifacts or stopped dynamic services while the placeholder
  is active.
- Runtime staging is deferred. Validation happens after the switch through
  doctor and manifest inspection, and the no-rollback contract is stated in the
  confirmation and in error messages.
- Project-prefixed nginx entries in the shared site directories become valid
  deletion paths so obsolete cleanup can remove them without weakening the
  remaining path checks.

### Risks

- A tool upgrade could change lock-file conventions. The path is derived from
  shared `paths` constants and pinned by a unit test.
- Obsolete detection could misclassify a user-created file whose name matches a
  project-derived pattern. Restricting namespaces, excluding directories, and
  listing the plan before removal keep the blast radius visible and bounded.
- The guard channel has a two-hour SSH transfer deadline; an abnormally long
  switch would release the lock early and fail the command. Rerunning converges.

### Validation

- BonesInfra tests build obsolete plans from synthetic listings covering
  declared, tunnel, backup, TLS, shared, unrelated, other-project, and directory
  entries, and round-trip the persisted plan through revalidation.
- BonesDeploy unit tests cover version comparison, manifest regression
  detection, lock path derivation, and lock command shape.
- A CLI integration test proves an unreachable host stops the rebuild before the
  switch.
- An ignored end-to-end test rebuilds a deployed site, proves the active release
  and shared data are preserved, and proves an obsolete unit and requirement
  link are removed across two consecutive runs.
- Run `cargo check -p bonesinfra -p bonesdeploy`, focused library and test
  targets, `cargo clippy -p bonesinfra -p bonesdeploy --all-targets`,
  `cargo fmt`, and `shfmt -w .`. E2E tests are not run here.

## Tasks

### Implementation

- [x] Add manifest obsolete-artifact discovery and validated plan construction.
- [x] Reuse the deletion execution path for obsolete cleanup with revalidation.
- [x] Add the `site rebuild` CLI variant, dispatch, prompt, and phase
  orchestration.
- [x] Hold the BonesRemote deployment lock across the switch with a crash-safe
  guard channel.
- [x] Add best-effort uncommitted-change and remote-version warnings.
- [x] Verify the site and manifest before cleanup with rerun guidance.

### Validation

- [x] Add obsolete-plan unit tests with synthetic remote listings.
- [x] Add preflight, version, manifest-regression, and lock unit tests.
- [x] Add a CLI preflight test and an ignored end-to-end rebuild scenario.
- [x] Run focused checks, Clippy, rustfmt, and shfmt.

### Completion

- [x] Document the command, phases, preserved data, failure contract, and the
  explicit separation from release deploys.

### Completion notes

Implemented in-place convergence with the existing BonesRemote lock file held by
a crash-safe `flock` guard over SSH. Runtime staging was deliberately deferred.
BonesRemote and the update command were not modified.
