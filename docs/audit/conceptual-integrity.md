# Conceptual integrity audit

## Summary

BonesDeploy has a coherent high-level architecture: a project configuration
describes a deployable site; BonesDeploy builds an artifact locally; BonesInfra
provisions the host and site; BonesRemote owns the locked release lifecycle.
Shared paths, a typed artifact protocol, framework packages, and a single remote
mutation lock are strong examples of that model being made explicit.

The model is less consistent at its vocabulary and translation boundaries.
Several overloaded names conceal distinct concepts, and the canonical
configuration object combines committed project data with workstation-only
values. As a result, someone familiar with one layer cannot always infer what a
similarly named value means in another.

This is a focused design audit, not a claim that every translation is a defect.
Some differences are necessary at process boundaries; the issue is that their
meaning is not always evident from the names and types.

## Mental model

The system's underlying domain appears to be:

1. **Project** — the local source/configuration package: identity, selected
   framework, build settings, and release retention policy.
2. **Site** — one deployment of that project on a host, with its own runtime
   identity, filesystem, services, shared data, and release history.
3. **Local operator settings** — host, domain, email, and backup passphrase
   supplied on the workstation, not part of the committed project snapshot.
4. **Application environments** — public build-time values, encrypted
   production runtime values, and remote `shared/.env`, each with a distinct
   source and lifecycle.
5. **Framework package** — declarative framework capabilities/settings and
   optional templates/scripts; interpreted into a host runtime plan.
6. **Artifact/release** — a locally built, verified payload becomes a candidate
   release; it is prepared, sealed, activated, verified, and eventually pruned.
7. **Provisioning** — host/site desired-state operations, separate from
   deployment-time release mutations.

The architecture mostly follows these concepts, but names and representations
blur the boundaries between them.

## Findings

### Major: project and site are used as interchangeable identities

The shared configuration calls its tenant `project_name` (`Bones.app`), while
the remote CLI, lock/state store, artifact protocol, filesystem paths, and much
of the user-facing surface call the same value `site`. The control-plane
snapshot explicitly checks `parsed.project_name == site`; the artifact carries
`site`; the remote runtime also derives a Docker Compose project name from that
site. See:

- `crates/bonesdeploy-core/src/config/model.rs` (`App.project_name`,
  `Bones::for_site`)
- `crates/bonesdeploy-core/src/artifact.rs` (`ArtifactManifest.site`)
- `crates/bonesremote/src/control_plane.rs` (`parse_snapshot`)
- `crates/bonesremote/src/release/state/store.rs` (site-scoped state)

This seems to be one durable identity, not two separate entities. “Project”
describes the local source/configuration package; “site” describes its remote
installation, but the code often uses either word for the identity itself.
Engineers must learn that equivalence at every boundary, and a future
multi-site-per-project feature would have no unambiguous vocabulary to build on.

**Simplest coherent representation:** reserve *project* for the local
configuration/source package and *site* for a remote installation. Give the
remote installation an explicit `SiteName`/`SiteId` concept, even if it is
currently derived one-to-one from `project_name`; use a conversion at the
boundary rather than silently treating both strings as the same domain type.
If multi-site is explicitly out of scope, document the one-to-one invariant and
keep boundary names consistent.

### Major: framework, template, and runtime settings overlap

The configuration wire model has a `framework` definition, but
`Runtime.template` is also the framework ID. Project parsing copies
`framework.id` into `runtime.template`, and BonesInfra then exposes it in
template data under the key `"template"` while calling it `framework` in the
typed context. Separately, the framework package has optional *templates* as
files. Relevant code includes:

- `crates/bonesdeploy-core/src/config/model.rs` (`Runtime.template`,
  `Bones.framework`)
- `crates/bonesdeploy-core/src/config/project.rs` (`Config.framework`,
  `into_bones`, `Config::from`)
- `crates/bonesinfra/src/context.rs` (`ProvisioningContext.framework`,
  template data key `"template"`)
- `crates/bonesdeploy-core/src/framework/`

An engineer seeing “template” cannot tell whether it means the selected
framework, a package template file, or a generated template input. The
framework ID is also represented twice in the in-memory model (`Framework.id`
and `Runtime.template`), with conversion code maintaining the relationship.

**Simplest coherent representation:** make the selected `Framework` definition
the authoritative typed model and name its identifier `framework_id` where a
string is required. Retire `Runtime.template` as an internal field, retaining
legacy wire compatibility only in the parser if needed. Reserve *template* for
rendering inputs/files.

### Major: “environment” covers different data and authority

The system has at least four meanings under the environment vocabulary:

- local `.env`: application values plus a small set of workstation-local
  `BONES_*` settings (`config/local_env.rs`);
- encrypted production dotenv at `infra/secrets/.env.gpg`;
- remote `shared/.env`, installed atomically by BonesRemote;
- public build environment declared in `deployment.build.env` within
  `config.ron`.

These have different owners, secrecy, sources of truth, and mutation paths.
`LoadedLocal` calls a mixed structure `environment: Bones` and carries
application keys separately, while `ProductionEnvironment` is described in
documentation as a distinct role. The architecture is safe in important ways
(the remote application environment is not control-plane config; build values
are not copied to runtime), but those distinctions are easier to find in prose
than in the names of the data types and APIs.

**Simplest coherent representation:** consistently qualify these as
`LocalOperatorSettings`, `ApplicationRuntimeEnvironment`,
`BuildEnvironment`, and `ProjectConfig`/`ControlPlaneSnapshot`. Keep the
existing distinct storage and transport paths; do not merge them into one
generic environment abstraction.

### Major: `Bones` is both canonical project config and a local overlay

`Bones` is documented as canonical shared configuration and is passed directly
to provisioning. Yet its `App` includes `host`, `domain`, `email`, and
`project_root`; `load()` overlays host/domain/email and the backup passphrase
from the workstation `.env`; serialization deliberately omits them from
`config.ron`; and the remote parser reconstructs defaults for those fields.
`Bones` also exposes `App` fields through `Deref`/`DerefMut`, obscuring the
actual ownership of fields (`config.project_name` looks like a direct field,
but is nested under `app`).

See `crates/bonesdeploy-core/src/config/model.rs`,
`crates/bonesdeploy-core/src/config/project.rs`, and
`crates/bonesdeploy-core/src/config/local_env.rs`.

The behavior is intentional, but “canonical config” means different snapshots
at different call sites: committed config, local effective config, and remote
control-plane config. A consumer can accidentally assume a field is committed
or available remotely when it is only local.

**Simplest coherent representation:** separate the committed `ProjectConfig`
from `LocalOperatorSettings`, then construct a named local deployment context
where both are needed. Keep a clearly named remote `ControlPlaneSnapshot`
projection. This need not be a large hierarchy: a small number of structs
would make the existing authority boundary explicit and eliminate the
`Deref`-based flattening.

### Moderate: lifecycle terms differ by layer and blur release state vs process state

The persisted `DeploymentPhase` uses `Created`, `Received`, `Materialized`,
`Promoted`, `Prepared`, `Sealed`, `Activated`, and `Verified`, with post-commit
`Completed`/`CleanupPending`. User-facing release status instead documents
`building`, `preparing`, and `interrupted`, alongside `active` and `previous`.
The old persisted schema additionally maps `"building"` to `Created` and
`"preparing"` to `Prepared` (`release/state/record.rs`). These represent
different projections—an in-flight deployment process versus release
directories—but both are called phases/states/statuses in nearby concepts.

`DeploymentPhase::Completed` and `Verified` are both considered committed;
the code's lifecycle semantics therefore depend on knowing which names indicate
the commit point and which are historical/compatibility states.

**Simplest coherent representation:** document a single lifecycle table that
separates (a) deployment transaction phase, (b) release-directory status, and
(c) public status projection. Use distinct type names such as
`DeploymentPhase` and `ReleaseStatus`; map between them in one place. Avoid
adding new phase aliases. Preserve persisted compatibility aliases only at the
state migration/serde boundary.

### Moderate: inventory `owner` means provenance, not filesystem ownership

The manifest's `Artifact.owner` and `ManagedService.owner` contain labels such
as `"setup"`, `"deploy"`, `"runtime"`, `"framework"`, `"backup"`, and `"ssl"`.
These indicate which feature/workflow declares the resource, not the Unix user
or group that owns it. The same system places a strong emphasis on file and
service ownership, so `owner` naturally suggests a different domain fact.

See `crates/bonesinfra/src/manifest/declarations.rs`.

**Simplest coherent representation:** rename the field to `managed_by`,
`declaration_source`, or another term that denotes responsibility/provenance.
Represent Unix ownership separately only where the manifest actually needs to
report or validate it.

### Moderate: obsolete build-identity helpers disagree with current build model

`build_user_for` and `build_group_for` remain public helpers in
`crates/bonesdeploy-core/src/config/model.rs` and are re-exported from
`config/mod.rs`, but searches show no production callers. Current docs state
native build scripts run locally in Docker and production has no native build
user. Their presence implies a server-side per-project build identity that the
current product model explicitly does not have.

**Simplest coherent representation:** remove these unused helpers and exports,
or document a concrete current use if one exists outside the Rust workspace.
Do not preserve a domain concept solely because it existed in an earlier
deployment model.

### Minor: “site setup” and “site” are both noun and workflow boundary

The architecture describes a site as a deployed project, but `site setup`
contains site-base provisioning, runtime provisioning, doctor/readiness,
backups, identities, and paths. Other site commands (`site ssl`, `site
tunnel`, `site rebuild`) cover distinct host capabilities and maintenance.
The CLI grouping is reasonable UX, but “site” sometimes means the entity and
sometimes means all operations scoped to it.

**Simplest coherent representation:** retain the user-facing command grouping,
but describe internal APIs in terms of explicit site lifecycle operations
(provision, configure runtime, mutate release, inspect) rather than using
generic “site behavior” names.

## Rules and boundaries that are notably coherent

- `DeploymentPaths` centralizes product paths and is shared across provisioning
  and remote deployment.
- The artifact manifest binds a payload to a site, revision, target, kind,
  length, and digest, and validates the contract at receipt.
- BonesRemote uses one per-site mutation lock for deployment, cancellation,
  imports, and synchronized config changes.
- Provisioning and deployment-time release transitions have clear owners:
  BonesInfra and BonesRemote respectively.
- Framework definitions are declarative; privileged execution remains in
  Rust-owned capabilities.
- Local, build, and production application values are deliberately prevented
  from leaking into one another, despite vocabulary ambiguity.

These patterns are the right foundation. The recommendations above aim to make
their existing boundaries easier to infer, not introduce a new architecture.

## Overall assessment

The application has a sound operational model, but only partial conceptual
integrity at its data-model and naming boundaries. Engineers can infer the
major workflow from the architecture documents, but cannot reliably infer
whether a value is project- or site-owned, framework selection or template
content, local or committed configuration, or transaction phase versus release
status from names alone. The highest-value simplification is to clarify those
four distinctions—identity, framework selection, configuration authority, and
environment/lifecycle projections—before adding further abstractions.

No broad rewrite is warranted. Make the types and boundary conversions express
the existing model, then remove stale concepts that no longer have callers.
