# Systemic coherence audit

**Repository:** `/home/alex/Work/rust/bonesdeploy`
**Date:** 2026-12-11
**Mode:** Read-only. The only file created or modified is this report.
**Scope:** The whole workspace, all five pillars (context fragmentation, conceptual
integrity, accidental complexity, sources of truth, software archaeology).
**Method:** Five parallel read-only investigators, one per pillar, each given the
same domain brief; their reports were merged by underlying issue and the
high-consequence claims re-checked against the working tree. Evidence tags:
`[verified]` = re-read directly during this audit; `[corroborated]` = concrete
file/line evidence from an investigator, not independently re-read; `[hypothesis]`
= inferred consequence that was not demonstrated.

## Coverage and limits

- Static audit only. No host was contacted and the e2e suite was not run, per the
  repository instruction. `cargo test -p cleancode` was run by one investigator
  against an external target directory; it was not re-run here.
- `rustinfra` is an external crate and was not audited; statements about its
  runtime semantics are inferences from BonesInfra's usage and the published
  source read by an investigator.
- Consequences that depend on systemd, Docker, SSH, or upgrade history are
  reasoned from code, not reproduced.
- External consumers of the published `bonesdeploy-core` crate cannot be checked
  offline; "unused" below always means unused in this workspace.
- `docs/specs/` is a mixed historical corpus and was not fully swept; only
  current documentation claims were treated as defects.
- Line numbers refer to the working tree at the time of the audit.

## Overall assessment

The macro architecture is coherent: a project config describes a deployable
site; BonesDeploy builds an artifact locally; BonesInfra provisions host and
site; BonesRemote owns the locked release lifecycle. The artifact contract, the
centralized `DeploymentPaths`, the declarative framework packages, and the
single per-site mutation lock are genuine integrity wins.

Coherence degrades in the shared vocabulary and at cross-process boundaries.
The same concepts are represented several times with subtly different rules
(runtime identity, framework selection, path containment, release status, active
release, Compose identity, lock paths). A competent engineer can usually infer
the *workflow* from one area, but cannot reliably infer *which representation is
authoritative* from names alone. Several current documents describe an earlier
system, so the written model and the enforced model disagree.

No broad rewrite is warranted. Most findings are reconciled by choosing one
owner per concept, deleting residues, and adding a shared type or helper at an
existing boundary.

---

# Findings, priority order

## M1. Project name is the Unix runtime identity, but the reserved namespace is incomplete
**Severity / confidence:** critical / high · `[verified]` for the observed facts
**Evidence:** `runtime_user_for`/`runtime_group_for` return the project name unchanged
(`crates/bonesdeploy-core/src/config/model.rs:154-161`). `RESERVED_PROJECT_NAMES`
(`crates/bonesdeploy-core/src/config/validation.rs:3-27`) lists systemd targets and
`deploy` only, so `root`, `docker`, `nginx`, or `www-data` validate. Site provisioning
creates/adopts the identity with that name (`crates/bonesinfra/src/provisioning/site.rs:68-83`)
and systemd templates inject `User=`/`Group=` from it. Doctor checks UID/GID uniqueness,
shells, and sudo, but not docker/podman group authority.
**Consequence:** A project named `root` runs application services as UID 0; a project
named `docker` joins a group that is effectively root via the daemon. Other system
accounts can be adopted as the runtime identity. The host is mutated before doctor can
object. Root cause: the project-name domain and the Unix-account namespace are never
reconciled.
**Remediation:** Namespace runtime identities (for example `bones-<project>`) or at
minimum reserve all system users/groups and refuse to adopt pre-existing accounts. Add
the runtime user's privileged groups to doctor. Preserve `deploy` as reserved.
**Verification:** `init` rejects `root`, `docker`, and an existing system user; doctor
fails when the runtime user is in the docker group.

## M2. `/srv/conf/<site>` is runtime-owned although root consumes the configuration inside it
**Severity / confidence:** critical / high · `[verified]` ownership; `[hypothesis]` root escalation
**Evidence:** `conf_root` is created through the shared `directory()` helper, which sets
user/group to the runtime identity, mode `0750`
(`crates/bonesinfra/src/provisioning/runtime/common.rs:113,299-311`). Maintenance state
is also runtime-owned (`provisioning/maintenance.rs:133-149`). `bonesremote config sync`
only sets the mode and comments that the directory is "root, runtime group"
(`crates/bonesremote/src/control_plane.rs:81-83`); `CONTEXT.md:502` calls the snapshot
root-owned. Native deploy preflight runs `nginx -t -c /srv/conf/<site>/nginx.conf` as
root (`release/lifecycle/preflight.rs:34-46`). `docs/architecture/security-model.md`
states that the runtime user must not own nginx config or BonesRemote state. `/srv/conf`
is absent from doctor's protected trees
(`crates/bonesremote/src/commands/doctor/security/mod.rs:107-118`). Ownership is not
even uniform: Compose without `compose_port` skips `common::setup`
(`runtime/compose.rs:126-170`), so the directory is created root-owned there.
**Consequence:** The application identity owns the directory entries of `nginx.conf`
and `config.ron`, both later read by root. A compromised app can replace them.
`[hypothesis]` A runtime-controlled nginx config is a credible root code-execution path
(`load_module` is parsed as root). Regardless of escalation, the documented invariant
is violated and doctor cannot detect it.
**Remediation:** Provision `conf_root` as `root:<site>` `0750`, keep only explicitly
mutable subtrees (for example `maintenance/`) runtime-owned, and add the path to
doctor's protected set. Preserve nginx group read access.
**Verification:** After setup, `/srv/conf/<site>` is `root:<site>:750`; the runtime user
cannot remove `nginx.conf`; doctor fails if it can.

## M3. Framework `permissions` are declared, persisted, and documented but never applied
**Severity / confidence:** major / high (inertness) · `[verified]`
**Evidence:** All built-in packages declare modes (e.g. Laravel `770` for `storage`,
`crates/bonesdeploy-core/frameworks/laravel/infra/framework/framework.ron:13-19`), and
`runtime.permissions` is round-tripped (`config/project.rs:51,73,88`). No consumer reads
it: the build contract only excludes it (`build_contract.rs:81-97`), and sealing
hardcodes every directory to `0750` and non-executable file to `0640`
(`crates/bonesremote/src/release/lifecycle/build/tree.rs:123-124`). README and architecture
docs claim packages manage permissions.
**Consequence:** Declared modes are advisory. Directories needing group write (for
example Laravel's `bootstrap/cache`) receive no write bit, and the security contract is
misleading. `[hypothesis]` Runtime write failures may follow on first deploy.
**Remediation:** Choose one owner: apply validated declared modes during preparation, or
remove the field from the contract, config, and docs and state the fixed sealing policy.
Do not grant runtime write access inside sealed releases; convert genuine writable needs
to shared paths. Preserve the `root:<site>` identity model.
**Verification:** A framework declaring a distinguishing mode observes it after sealing,
or the field is rejected/absent.

## M4. One dotenv grammar governs both the local operator file and the production application environment
**Severity / confidence:** major / high · `[verified]`
**Evidence:** `parse_dotenv` accepts exactly four `BONES_*` keys and rejects others
(`crates/bonesdeploy-core/src/config/local_env.rs:35-65`). The same `validate_dotenv`
guards remote `shared/.env` (`crates/bonesremote/src/shared/environment.rs:26`) and
`secrets push` (`crates/bonesdeploy/src/commands/secrets/mod.rs:24`). `CONTEXT.md:111`
says the production environment never contains `BONES_*`.
**Consequence:** `shared install-environment` accepts `BONES_HOST`, `BONES_DOMAIN`,
`BONES_EMAIL`, or `BONES_BORG_PASSPHRASE` into the application environment; the last
exposes backup encryption material to the runtime. The local/remote layering rule is
not enforced by the parser.
**Remediation:** Split the policy while keeping the lexical grammar: local operator
parsing accepts the four keys; application-environment validation rejects every
`BONES_*` key. Keep the existing storage and transport paths.
**Verification:** A remote test rejects `BONES_BORG_PASSPHRASE`; a local `.env` with it
still loads.

## M5. Local application values seed production secrets, and prepare can try to write root-owned `shared/.env`
**Severity / confidence:** major / high on code paths · `[verified]` merge and blanking; `[corroborated]` phantom file
**Evidence:** `secrets/environment.rs:8-20` starts production secrets from the framework
example, merges **all** local `.env` application values over them
(`values.extend(local.applications.clone())`), and blanks `APP_KEY`; `secrets init`
calls it (`commands/secrets/mod.rs:42-53`). `CONTEXT.md:483-485` says production
secrets are not merged from the local root `.env` (true for `push`, not for
initialization). Laravel prepare runs `php artisan key:generate --force` when `APP_KEY`
is missing (`frameworks/laravel/.../prepare/01_prepare_laravel.sh:26-28`), as the runtime
user, after `shared/.env` is linked into the release; that file is `root:<site> 0640`
(`shared/environment.rs:16-17,42-58`). The e2e harness generates `APP_KEY` out of band
(`e2e/src/project.rs:120-138`), masking this. `app.service.j2:16` and
`project.service.j2:13` read an optional `/srv/conf/<site>/runtime.env` that no command
creates.
**Consequence:** A developer's local values can silently become production secrets at
first initialization. A Laravel first deploy without `APP_KEY` fails writing a
root-owned file. `runtime.env` is a phantom environment source. Authority over
environment data is unclear across four files with different owners.
**Remediation:** Name and type the four environments (`LocalOperatorEnv`,
`ProductionSecrets`, `SharedRuntimeEnv`, `BuildEnv`). Stop seeding production secrets
from local values without an explicit flag. Generate required framework keys at
secrets initialization or provide a runtime-owned env file; prepare must not write
`shared/.env`. Remove or implement `runtime.env`. Preserve root ownership of
`shared/.env` and the separate storage paths.
**Verification:** Authority-matrix tests: local mutation does not alter production
secrets unless requested; prepare succeeds without write access to `shared/.env`; no
template references a file no producer creates.

## M6. The framework-package lifecycle is contradictory across docs, code, and update
**Severity / confidence:** major / high · `[corroborated]`
**Evidence:** `CONTEXT.md:275-281,335-337`, `docs/architecture/reference.md` and the
framework spec describe `infra/framework/framework.ron` as installed and interpreted.
Materialization deliberately skips it (`crates/bonesdeploy/src/assets/frameworks.rs:121-169`),
and loading rejects it as a previous layout (`config/project.rs:288-300`). `update`
refreshes managed templates and deployment scripts but never the embedded definition
in `config.ron` or `infra/framework/templates` (`commands/update/mod.rs:53-65`).
`secrets init` reads `infra/framework/.env.example`, which is never installed.
**Consequence:** Following the docs breaks every later load. After an update, the
binary, definition, templates, and scripts can be four different generations.
**Remediation:** Declare one lifecycle: embedded definition in `config.ron` plus
project-local templates/scripts, refreshed together or not at all. Correct the docs and
remove the dead `.env.example` read.
**Verification:** Init-then-update test asserts definition, scripts, and templates agree;
grep finds no "installed framework.ron" claim.

## M7. Framework selection and value resolution are implemented three times with divergent inputs
**Severity / confidence:** major / high · `[verified]`
**Evidence:** `Framework::selected_variant` uses `framework.settings` plus question
defaults (`crates/bonesdeploy-core/src/framework.rs:149-167`); the CLI filters a
`serde_json` map that includes `defaults.values` (`crates/bonesdeploy/src/frameworks.rs:52-70,94-107`);
BonesInfra filters its own `Values` view built from `defaults.values` plus question
defaults (`crates/bonesinfra/src/frameworks/mod.rs:95-109,251-262`).
**Consequence:** A variant condition on a key supplied only by `defaults.values` can be
selected by init and provisioning but fail or differ at config load. A new `Condition`
shape needs three coordinated edits.
**Remediation:** One core resolver over the definition and a value lookup; callers
supply their source and keep privileged plan construction in BonesInfra.
**Verification:** A synthetic package whose bool condition comes only from
`defaults.values` selects identically at init, load, and provisioning.

## M8. Framework selection and settings are represented several times inside `Bones`
**Severity / confidence:** major / high (duplication) · `[verified]` duplication, `[hypothesis]` node-pin loss
**Evidence:** `Bones` holds `framework: Option<Framework>` and `Runtime.template`,
`Runtime.extra`, `Runtime.permissions` (`config/model.rs:86-95,173-191`).
`config/project.rs:147-232` converts settings to `extra` when writing and back when
loading, derives `template`/`web_root`/`node_version`, and `init/scaffold.rs:19-40`
re-synchronizes definition settings by hand. Readers use different copies:
`framework.rs` reads `settings`; `bonesinfra/context.rs:75-80` reads `extra`. Re-init
does not carry `framework` forward (`init/config.rs:203-216`).
**Consequence:** Two in-memory sources of truth kept in sync manually. Which wins
depends on call direction. `[hypothesis]` Mutating `framework.settings` directly is
overwritten from `runtime.extra`/`runtime.node_version` on save, so pinning a
non-default Node version in the e2e harness is silently discarded. `[hypothesis]`
Re-running `init` on a framework project can write `Framework::custom()` with the old
settings and make the next load reject them.
**Remediation:** Make the typed definition plus settings canonical in memory and
project to `extra` only at build/template boundaries; carry the framework through
re-init. Preserve the on-disk shape and `BONES_*` exports.
**Verification:** Repeat the e2e pin with a non-default version and assert the loaded
value; run `init --template laravel` twice and load; `extra` contains no undeclared key.

## M9. Framework path and interpolation policy is validated twice with different allowlists
**Severity / confidence:** moderate / high · `[verified]`
**Evidence:** Definition-time validation allows template placeholders and roots such as
`{current}/`, `{shared}/`, `{node}` (`framework/validation.rs:116-140`). Render-time
validation checks concrete roots and allows `?` but not `{}`
(`bonesinfra/src/frameworks/mod.rs:226-249`). Substitution vocabulary lives in
`frameworks/mod.rs:341-374`.
**Consequence:** A package accepted at init can be rejected at `site runtime`; two
allowlists and one placeholder vocabulary must be edited together.
**Remediation:** One shared policy parameterized by the root table: definition
validation checks the template form, BonesInfra checks the rendered form.
**Verification:** Property test: definition acceptance implies render acceptance for
built-in and synthetic packages.

## M10. Artifact receipt verification exists twice; the production path does not check revision
**Severity / confidence:** moderate / high · `[verified]`
**Evidence:** `artifact::receive` verifies site **and** revision plus the full stream
(`crates/bonesremote/src/release/lifecycle/artifact.rs:25-61`), but its only callers are
tests (`crates/bonesremote/tests/artifact_receipt.rs`). Production uses
`request::receive` (site and backend only, `release/lifecycle/request.rs:11-22`) then
`artifact::receive_payload` (site, digest, length; `commands/deploy/coordinator.rs:116`).
The artifact's self-declared revision names the release
(`lifecycle/stage.rs:29,74-81`). `CONTEXT.md:210-217` claims the exact branch commit and
builder identity are checked.
**Consequence:** The remote side trusts the artifact for revision, so a stale or
wrong-branch artifact cannot be detected. The tested path is not the deployed path.
**Remediation:** Either carry an authenticated expected revision from the CLI and verify
it before staging, or delete `receive` and correct the documentation. Keep the streaming
receipt, length bound, and SHA-256 verification.
**Verification:** A coordinator test with a mismatched revision must fail; otherwise the
docs must match enforced behavior.

## M11. Relative-path containment is reimplemented at five boundaries with different rules
**Severity / confidence:** moderate / high · `[corroborated]`
**Evidence:** `build/artifact.rs:142-160`, `release/lifecycle/artifact.rs:191-239`,
`shared/archive.rs:204-279`, `release/lifecycle/build/tree.rs:76-105`,
`framework/validation.rs:10-20`, and `bonesinfra/src/templates.rs:71-85` each implement a
variant. `CurDir` is accepted in some and rejected in others; limits differ.
**Consequence:** A symlink such as `foo -> ./bar` can package locally but fail at
receipt; a fix to one trust boundary does not reach the others.
**Remediation:** One core containment helper with explicit options; keep format-specific
parsing and error messages.
**Verification:** Table-driven cases (`./bar`, `.`, `""`, `../bar`, `a/../../b`, `/abs`)
agree between producer and each consumer.

## M12. Tar and ZIP extraction share one algorithm implemented twice
**Severity / confidence:** moderate / high · `[corroborated]`
**Evidence:** `release/lifecycle/artifact.rs:123-189` and `shared/archive.rs:71-202`
both implement entry limits, duplicate/ancestor registration, expanded-size accounting,
deferred directory modes, and deferred symlinks; their limit sets differ.
**Consequence:** A security fix in one extractor can miss the other.
**Remediation:** A shared extraction core over the entry source; keep per-format metadata
and intentionally different limits.
**Verification:** Existing suites plus one adversarial corpus applied to both.

## M13. Release status has several vocabularies; documented statuses are unreachable
**Severity / confidence:** moderate / high · `[verified]`
**Evidence:** The server emits `active`, `previous`, `interrupted`, or a raw
`DeploymentPhase` name (`crates/bonesremote/src/commands/release/list.rs:43-79`). The CLI
styles `building`/`preparing` (`crates/bonesdeploy/src/commands/site/releases.rs:55-70`)
and `CONTEXT.md:62-64` documents those, but the server never emits them; the legacy
migration maps them to `Created`/`Prepared` (`state/record.rs:156-180`). A `failed`
phase renders with a pending marker. Consumers re-declare the JSON DTOs
(`site/releases.rs:13-24`, `site/status.rs:10-50`).
**Consequence:** In-flight releases display as phase names, the documented statuses are
dead, and a field rename becomes a runtime parse failure.
**Remediation:** One shared public `ReleaseStatus` projection in core mapping
directory/current state plus `DeploymentPhase`; keep the phase internal. Share the
status/release DTOs between producer and consumers.
**Verification:** A `Promoted` active record yields the documented public status; the CLI
has no unreachable arm.

## M14. "Active release" has several authorities; the durable previous release is ignored by rollback
**Severity / confidence:** moderate / high · `[verified]` rollback logic, `[hypothesis]` concrete wrong target
**Evidence:** `release list` trusts the `current` symlink first and hides an uncommitted
record (`commands/release/list.rs:43-63`); idleness/cancellation trust the record
(`release/site_mutation.rs:64-84`, `commands/release/kill.rs`). The record's
`previous_release` is written (`release/state/record.rs:73,125-127`; deploy coordinator)
but rollback recomputes "previous" as the lexicographically preceding directory
(`commands/deploy/rollback.rs:22-38`).
**Consequence:** After a crash between switch and verification, `site releases` can show
a release active while every mutation refuses. `[hypothesis]` After `C → rollback B →
deploy D`, rolling back `D` selects `C`, a release that was previously rejected, not
`B`, the release `D` replaced.
**Remediation:** One `ActiveRelease` query returning an explicit enum (serving,
switching, interrupted) used by list/rollback/cancel/doctor; either use durable history
for rollback or document sorted-directory semantics and drop the field.
**Verification:** Crash-state test (current switched, phase `activated`) and the
`C→B→D→rollback` sequence test.

## M15. "Release" names both a directory/artifact and a deployment transaction
**Severity / confidence:** moderate / high · `[verified]`
**Evidence:** Release directories are timestamped candidates
(`release/lifecycle/stage.rs:74-81`, `state/releases.rs:46-67`) while `DeploymentRecord`
is a transaction with phase, pid, context, and error (`state/record.rs:60-87`). CLI
commands mix them (`release rollback` moves a directory, `release kill` cancels a
transaction).
**Consequence:** "Release status", "kill a release", and `release list` rows mix two
entities; the model is learned only by experience.
**Remediation:** Use *deployment* for the transaction (the phase type already is) and
*release* for the artifact/directory; align CLI/report names and docs.
**Verification:** Glossary review; no behavior change required.

## M16. Framework shared paths are provisioned but never wired into releases
**Severity / confidence:** major / high (mismatch) · `[verified]` absence, `[corroborated]` contract evidence
**Evidence:** `wire_shared::run` takes `_snapshot` and links only `shared/.env`
(`crates/bonesremote/src/release/lifecycle/wire_shared.rs:11,28-35`). `CONTEXT.md:555`
and README claim declared shared paths are wired. Frameworks declare shared directories
and BonesInfra creates them `0770` (`provisioning/runtime/native.rs:198-213`); systemd
and AppArmor grant write access to them. Laravel prepare documentation assumes the
symlinks. History: commit `0803e18f` removed the `framework.shared` loop from
`wire_shared`.
**Consequence:** If release-relative paths are meant to be shared, they are lost on
prune/rollback while the shared directory stays empty; applications either fail writing
a sealed release or silently depend on framework-specific absolute paths. If
absolute-path use is intended, the prepare contract and docs are wrong.
**Remediation:** Decide and document: wire each declared relative path to
`shared/<path>` before prepare (validated, skipping `.env`), or remove `shared` from the
framework contract, drop `{shared}` writable paths, and stop creating the directories.
Preserve `.env` handling and sealing.
**Verification:** Deploy twice, write through each declared shared path, assert the value
survives and the release tree stays root-owned.

## M17. Compose project identity and Compose-file discovery are duplicated across three crates
**Severity / confidence:** moderate / high · `[verified]`
**Evidence:** `bonesdeploy-<site>` is built in `build/compose.rs:115`, in
`runtime/docker/command.rs:165-168`, and hardcoded in `manifest/inspection.rs:289`.
Discovery differs: local build uses `symlink_metadata` and rejects symlinks
(`build/compose.rs:323-341`); remote runtime follows symlinks via `fs::metadata`
(`runtime/docker/command.rs:314-328`).
**Consequence:** One prefix change can orphan stacks, misreport manifests, or produce
wrong image sources. The remote check is more permissive on files that control
`docker compose up`.
**Remediation:** One core Compose convention helper (project name, default image,
discovery policy with explicit options).
**Verification:** Cross-crate test asserts the same identity and the same acceptance for
a symlinked Compose file.

## M18. The deployment lock path is derived in two crates and the sites-root override is split
**Severity / confidence:** moderate / high · `[verified]`
**Evidence:** BonesRemote derives `<sites-root>/.<site>.deployment.lock` from its
thread-local override (`release/state/mod.rs:47-61`); the CLI rebuild guard rebuilds the
same format from `paths::bonesremote_sites_root()` and pins a literal in a test
(`commands/site/rebuild/lock.rs:77-79,125-127`). The env-var override in
`paths.rs:297-305` is unused.
**Consequence:** Mutual exclusion between rebuild and deploy holds only while both
literals and roots agree; a one-sided change silently enables concurrent mutation.
**Remediation:** Expose `paths::deployment_lock_path(site)` in core and use it in both
crates; remove the dead override or unify on one mechanism.
**Verification:** Core test plus both callers compare the resolved path; concurrency test.

## M19. The administrative SSH identity is resolved four ways and sudo use is inconsistent
**Severity / confidence:** moderate / high · `[verified]` call sites, `[hypothesis]` non-root failures
**Evidence:** `connect` uses `deploy`, `connect_privileged` uses `config.ssh_user`
(`infra/ssh.rs:66-72`). `bootstrap_ssh_user` adds a `BONES_BOOTSTRAP_SSH_USER` override
but only secrets uses it (`config.rs:7-19`, `commands/secrets/mod.rs:163,176`). `update`
hardcodes `connect_as("root", ...)` (`commands/update/release.rs:60`). Provisioning
connects as `ssh_user` and lets RustInfra sudo (`bonesinfra/execution.rs:28-38`).
Management commands differ: `rollback.rs:24` and `site/doctor.rs:287` run
`bonesremote` directly, while `site/releases.rs` and `site/delete.rs` prepend
`sudo -n`, and `deploy` uses the deploy user plus sudo.
**Consequence:** On a host managed through a non-root `ssh_user` (the reason the field
exists), provisioning and deploy work but rollback, doctor, and update fail; the
bootstrap override changes only secrets. The identity model is not transferable across
commands.
**Remediation:** One `admin_ssh_user(&Bones)` resolver and one remote-root-command
helper used everywhere. Either support non-root admin users consistently (sudo
everywhere, documented policy) or require `ssh_user == "root"` at load and delete the
bootstrap override. Preserve the separate `deploy` identity.
**Verification:** Fake-transport test with a non-root sudo-capable user; every admin
command uses the same identity; no hardcoded `"root"` connection except deploy-user creation.

## M20. The `ssh_user` "root" default is declared three times and applied inconsistently
**Severity / confidence:** moderate / high · `[corroborated]`
**Evidence:** `App::default` (`config/model.rs:70-84`), `apply_derived_defaults`
(`:307-311`, called only by secrets initialization), and `bootstrap_ssh_user`
(`bonesdeploy/src/config.rs:7-19`). Other callers use `config.ssh_user` verbatim
(`infra/ssh.rs:70-72`, `bonesinfra/context.rs:83`).
**Consequence:** An explicit empty `ssh_user` makes secrets commands connect as root
while doctor/export/import/provisioning attempt an empty user.
**Remediation:** One `effective_ssh_user()` in core applied at load/validation, used
everywhere (merged with M19's resolver).
**Verification:** Loading an empty `ssh_user` resolves identically on every path.

## M21. Host-support policy is implemented twice with two parsers
**Severity / confidence:** moderate / high · `[corroborated]`
**Evidence:** `bonesremote/src/inspection/platform.rs:8-30` and
`commands/doctor/system.rs:7-18` parse `/etc/os-release`; server setup validates the
same Debian 12+/Ubuntu 24.04+/x86_64 rule from RustInfra facts
(`bonesinfra/src/provisioning/server.rs:139-180`).
**Consequence:** Doctor and setup can disagree after a policy change.
**Remediation:** One core predicate over `(id, version, arch)` and one message; each
adapter keeps its own parsing.
**Verification:** Shared matrix tests.

## M22. Native→Compose transition cleanup uses a hardcoded framework inventory and may leave stale requirements
**Severity / confidence:** moderate / medium · `[verified]` inventory, `[hypothesis]` requirement consequence
**Evidence:** `provisioning/runtime/compose.rs:204-234` stops/removes a fixed list of
service names and an old PHP socket path, contrary to the no-framework-name-dispatch
rule. `common::setup` (which resets `<site>.target.requires`) runs only when
`compose_port` is set (`:133-144`), while `require_service` runs in both branches.
**Consequence:** Custom or future services survive the switch; without ingress,
requirement links may point at removed units.
**Remediation:** Derive the stale inventory from previous declarations/obsolete
inspection; always reconcile the requirements directory.
**Verification:** Plan test switching a custom-service native site to Compose.

## M23. The manifest reconstructs the application socket instead of reusing the runtime plan
**Severity / confidence:** moderate / high · `[corroborated]`
**Evidence:** The interpreter derives the socket from the declared Unix listener name
and stores `ServerPlan.socket_path` (`frameworks/mod.rs:125-129`, `frameworks/model.rs:14`);
the manifest ignores it and declares `<service>.sock` via `runtime_service_socket`
(`manifest/declarations.rs:187-194`, `paths/deployment.rs:187-190`). All built-ins happen
to use `<service>.sock`.
**Consequence:** A package with a different socket name provisions one path while
manifest/delete inspect and remove another.
**Remediation:** Use the plan's socket path in manifest and deletion.
**Verification:** Runtime-plan/manifest test with a listener name differing from the service.

## M24. PHP-FPM socket has two contradictory representations; cleanup targets the unused one
**Severity / confidence:** moderate / high · `[corroborated]`
**Evidence:** `DeploymentPaths.runtime_php_fpm_socket` is `/run/<project>/php-fpm.sock`
with no consumer (`paths/deployment.rs:60,147`); the real socket is
`/run/php/php<version>-fpm-<project>.sock` from `names::php_socket`
(`names.rs:74-77`, `php_fpm.rs:34,83`). Compose cleanup removes the unused path
(`runtime/compose.rs:230`).
**Consequence:** The path model advertises a nonexistent socket, and migration cleanup
misses the real versioned ones.
**Remediation:** Keep one derivation; use it everywhere and update cleanup.
**Verification:** Grep-level uniqueness test; migration test removes pool and socket.

## M25. `DeploymentPaths` is not the single path model, and `paths.rs` retains dead vocabulary
**Severity / confidence:** moderate / high · `[verified]` dead entries, `[corroborated]` overlaps
**Evidence:** `DeploymentPaths` is declared authoritative (`paths/deployment.rs:17-20`,
`docs/ARCHITECTURE.md`), but free functions in `paths.rs:246-305` derive the site root,
passphrase, logs, backup repository, and staged release; several overlap
`deployment.rs:92,151-157`. BonesRemote does not use `DeploymentPaths`. Dead
constants/functions include `DEFAULT_GROUP`, `BONES_DIR`, `GIT_HEAD`,
`DEPLOYMENT_BUILD_DIR`, `BUILD_DIR`, `WORKSPACE_DIR`, `SUDOERS_FILE`,
`BONESDEPLOY_USERS_ROOT`, `IMAGE_STORE_*`, `HOOKS_DIR`, `ETC_APT_SOURCES_LIST_D`,
`bonesremote_sites_root_resolved`, `bones_projects_root`, `bones_state_root`, and
`bonesremote_tmp_builds_root` (which points where production never builds).
`IMAGE_STORE_BASE_IMAGE*` now alias the builder image.
**Consequence:** A maintainer trusting `paths.rs` can pick a stale helper that no longer
matches the live layout; layout changes need a repo-wide search.
**Remediation:** Keep one authority; make the other delegate or delete it. Rename the
builder-image constants and remove dead entries after checking published-crate consumers.
**Verification:** Test each helper against the corresponding `DeploymentPaths` field;
dead-code script.

## M26. Product paths are hardcoded in templates and shell assets
**Severity / confidence:** moderate / high · `[corroborated]`
**Evidence:** `/usr/local/bin/bonesremote` in `templates/scripts/install-bonesremote.sh.j2:4`;
`/var/log/bonesdeploy/<project>` in `php-fpm-pool.conf.j2:16-18` and `app.service.j2:38`;
apt keyring paths in `cloudflared.list.j2`/`docker.sources.j2`; `/etc/starship.toml`;
`/etc/xdg/nvim`; `/srv/sites/{project_name}` in framework `.env.example` files.
**Consequence:** Changing a constant splits writers and readers; provisioning can
succeed partially and runtime fail later.
**Remediation:** Pass values as template data or assert each literal equals its constant.
**Verification:** Render every template with sentinel roots and assert no literal product
root appears.

## M27. Obsolete runtime keys are still accepted silently; `Runtime.permissions` is dead; one error names a rejected location
**Severity / confidence:** moderate / high · `[verified]` attributes and dead field, `[corroborated]` message
**Evidence:** `ProjectRuntime` keeps `template`, `web_root`, `node_version`,
`permissions`, `extra` with `#[serde(skip_serializing)]` (`config/project.rs:42-57`);
`into_bones` overwrites all but `permissions` (`:188-211`). `Runtime.permissions` has no
consumer. The Python-installer error says "set runtime.python_version in config.ron"
(`bonesinfra/frameworks/mod.rs:181`), which `deny_unknown_fields` rejects.
**Consequence:** Hand-edited old configs parse but are ignored, and a user following the
error edits a rejected location.
**Remediation:** Use `#[serde(skip)]`/remove obsolete fields with a migration message;
delete or type `permissions`; correct the message to `framework.settings`.
**Verification:** Old-key config is rejected with guidance; error-message test.

## M28. `.bones` guidance directs users to an `update` that cannot migrate them
**Severity / confidence:** moderate / high · `[verified]`
**Evidence:** `init` and `site doctor` say "Old .bones layout detected. Run
`bonesdeploy update` first." (`commands/init/mod.rs:46-47`, `commands/site/doctor.rs:158-160`),
while `CONTEXT.md:187-189` says update does not migrate legacy layouts and update never
inspects `.bones`.
**Consequence:** The user is trapped in a loop: init/doctor refuse, update does nothing,
init/doctor refuse again.
**Remediation:** State the real contract: archive/remove `.bones` deliberately, then run
`init`, mirroring the `infra/custom/` message.
**Verification:** Temp project with empty `.bones/`; both messages describe a reachable path.

## M29. The `cleancode` quality gate is red and no longer expresses current standards
**Severity / confidence:** moderate / high · `[corroborated]` (investigator ran `cargo test -p cleancode`: 3 passed, 4 failed)
**Evidence:** Failures in `no_legacy_terms` (30+ deliberate "legacy" names),
`test_placement` (four production files with inline tests), `file_too_long` (two test
files over 400 lines), and `no_duplicated_state` (including the real deployment-lock path
duplication). No CI workflow enforces it.
**Consequence:** `cargo test --workspace` fails, and genuine regressions inside the gate
are indistinguishable from accepted noise.
**Remediation:** Decide each rule explicitly: narrow `no_legacy_terms`, move or allow the
inline tests, split the files, centralize the lock path. Do not delete the gate wholesale.
**Verification:** `cargo test -p cleancode` green; one lock-path owner.

## M30. Identity and root strings are untyped and reused for different concepts
**Severity / confidence:** moderate / high · `[verified]` for the core meanings, `[corroborated]` for build/doctor details
**Evidence:** `Bones.project_root` is the remote site root (`config/model.rs:63,104`);
the same parameter name means the local checkout in `bonesinfra/lib.rs:33`,
`templates.rs:16-17`, `update/mod.rs:55` (called with `Path::new(".")`), and the build
workspace in build scripts (`build/native.rs:180` sets `PROJECT_ROOT=/workspace`).
`site_root` means the BonesRemote registration directory (`paths/deployment.rs:26,92`,
`paths.rs:251-253`), while `default_project_root_for` is the application data root
(`paths.rs:204-206`); `commands/doctor/site.rs:47,52` uses both meanings in one file.
`ComposeReport.project_name` is actually `bonesdeploy-<site>`
(`runtime/docker/command.rs:165-168`, `manifest/inspection.rs:289`). `project_name` and
`site` are the same identity, and `validate_site_name` is `validate_project_name` with a
different error prefix (`config/validation.rs:29-46`).
**Consequence:** Swapping arguments still compiles: `release_dir(project_root, release)`,
`compose_image_tag(site, service, image_id)`, and
`DeploymentPaths::new(project_name, project_root, web_root)` are all `&str`. A local root
can be passed where a remote root is expected. Current call sites happen to be correct,
so this is latent, not observed corruption.
**Remediation:** Introduce small newtypes (`SiteName`, `LocalProjectDir`,
`RemoteSiteRoot`, `RegistrationRoot`, `ReleaseId`) or at minimum rename the parameters
(`project_dir`, `registration_root`, `compose_project_name`). `Bones.project_root` is
not serialized; `DeploymentPaths` field names appear in template data and must be
updated with templates.
**Verification:** Compile-time newtypes, or a test asserting paths are derived only from
`DeploymentPaths`/`default_project_root_for`.

## M31. `SiteMutation` is documented as the universal mutation guard but is optional in practice and can carry fabricated defaults
**Severity / confidence:** moderate / high · `[verified]` constructors, `[corroborated]` command list
**Evidence:** `release/site_mutation.rs:9-27` says every per-site mutation takes it, but
`acquire` builds `Bones::for_site(site)` with defaults (`branch=main`,
`backend=Native`, `releases_keep=5`, `ssh_user=root`, no backup) at `:32-37`;
`acquire_for_deploy` loads the snapshot; `adopt` accepts any config. `site runtime`,
`site ssl`, `site tunnel start/stop`, `site maintenance on/off`, and the teardown half
of `site delete` do not take it; `site rebuild` holds the lock externally via `flock`.
`release kill` loads config before acquiring the lock and then adopts it.
**Consequence:** A new command reading `mutation.config()` can silently behave as a
fresh native site with five releases, or mutate without serializing against deploy.
Current paths use only `project_root` from the default config, so no corruption is
observed; the abstraction is misleading.
**Remediation:** Split an identity-only guard from a full snapshot guard and require the
lock at the BonesRemote boundary for all mutating subcommands (documented exception:
systemd runtime start/stop). Rename `SiteMutation` if it is not universal. Preserve
rebuild's external `flock` and deploy's lock-before-config ordering.
**Verification:** Enumerate every mutating subcommand and assert it takes the lock;
`config()` is reachable only after a snapshot load.

## M32. `bonesdeploy update` overwrites `infra/deployment` scripts that the product calls project-changeable
**Severity / confidence:** moderate / high · `[verified]`
**Evidence:** `commands/update/sync.rs:8-29,46-68` copies the selected built-in
framework's `infra/deployment` tree over the project tree with `fs::copy`,
unconditionally. A test pins the overwrite (`tests/update_sync.rs:60-86`), while only
`custom` is asserted preserved. `CONTEXT.md:543` says users can change deployment
scripts; `CONTEXT.md:178-185` describes a reviewed local refresh.
**Consequence:** Uncommitted user edits to build/prepare scripts are destroyed by
update; committed edits are silently replaced in the working tree. The product
simultaneously treats scripts as user-owned and framework-managed.
**Remediation:** Choose one owner: stop syncing `infra/deployment` on update, or treat it
as managed and refuse to overwrite modified files (surface a conflict). Keep refreshing
shared `functions.sh`/`mise.sh` helpers.
**Verification:** Modify a prepare script, run update, assert it survives or update
refuses with a conflict message.

## M33. "SSL enabled" has two unrelated definitions
**Severity / confidence:** moderate / high · `[corroborated]`
**Evidence:** `site status` derives SSL from nginx router text
(`commands/status.rs:160-171`); `skill next` derives it from a usable Certbot lineage
(`commands/skill.rs:231-243`).
**Consequence:** A valid lineage with a stale router reports disabled; a router with an
expired/mismatched lineage reports enabled. The two commands contradict each other.
**Remediation:** One shared SSL-state resolver (lineage usable, router enabled, expiry)
rendered by both.
**Verification:** Scenario tests for lineage-only, router-only, and both.

## M34. Doctor "pending" state is classified by matching English prose
**Severity / confidence:** minor / high · `[verified]`
**Evidence:** `ui/output.rs:118-132` checks for the literal
`"Run 'bonesdeploy secrets push' first."` produced by
`bonesremote/src/commands/doctor/site.rs:59-64`.
**Consequence:** Editing the message silently changes classification and display.
**Remediation:** Emit a stable machine-readable pending signal; render prose separately.
**Verification:** Changing message text does not change the classified state.

## M35. `Bones` flattens `App` through `Deref`/`DerefMut`
**Severity / confidence:** minor / high · `[verified]`
**Evidence:** `config/model.rs:109-121`.
**Consequence:** `config.project_name` looks like a direct field, hiding composition and
ownership; field changes become less obvious.
**Remediation:** Remove the impls and use `config.app.project_name` or accessors.
**Verification:** Compiles with unchanged behavior.

## M36. "Manifest", "artifact kind", and "owner" collide across two subsystems
**Severity / confidence:** minor / high · `[verified]`
**Evidence:** `bonesdeploy_core::artifact::ArtifactKind` is
`NativeTree | ComposeImages` (`artifact.rs:59-66`), while
`bonesinfra::manifest::ArtifactKind` is `File | Directory | Link | Socket`
(`manifest.rs:24-31`). "Manifest" means the artifact envelope (`ArtifactManifest`), the
site inventory (`ManifestReport`, `site manifest`), and the deletion plan
(`DeletionPlan`). `Artifact.owner`/`ManagedService.owner` hold declaration provenance
(`"setup"`, `"runtime"`, `"framework"`, `"backup"`, `"ssl"`, `"docker"`;
`manifest/declarations.rs:14-26,247-253`) and drive deletion branches
(`provisioning/deletion.rs:28,117`), while the rest of the codebase uses "owner" for
Unix ownership.
**Consequence:** An engineer can import the wrong `ArtifactKind`, read `"owner":
"runtime"` as a Unix identity, or confuse the upload manifest with the site inventory.
The types live in different crates so most mistakes fail to compile, but JSON and docs
do not disambiguate.
**Remediation:** Rename to domain-specific terms: `ArtifactPayloadKind`,
`SiteInventory`, `ManagedBy`/`DeclaredBy` (enum if it stays a selector), and
`ComposeProjectName`. Preserve JSON compatibility only where a consumer exists.
**Verification:** Exhaustive match at compile time; update docs and tests together.

## M37. Persisted deployment state carries speculative and legacy fields without a support horizon
**Severity / confidence:** minor / medium · `[corroborated]`
**Evidence:** `config_revision`, `protocol_version`, `image_digest` are reserved but never
set or read (`state/record.rs:78-86,149-151`); `schema_version` is never validated
(`state/store.rs:19-26,60-67`); phase aliases (`source_exported`, `built`) and the pre-1.0
`active-deployment.json` migration remain (`record.rs:19-22,156-192`).
**Consequence:** The schema implies negotiation that does not exist; compatibility code
has no documented removal criterion and one migration is destructive.
**Remediation:** Validate or remove speculative fields; document a supported upgrade
window, test the aliases, and remove the migration when it closes.
**Verification:** Round-trip tests with old JSON and a documented policy.

## M38. Current documentation and generated architecture diagrams describe removed modules and old vocabularies
**Severity / confidence:** minor / high · `[corroborated]`
**Evidence:** `.d2` sources and generated HTML still show deleted `config/transport.rs`;
`docs/architecture/reference.md` credits `lib.rs` with a fallback that moved;
`CONTEXT.md:521` says recovery quarantines `active-deployment.json` while the current
store primarily quarantines `deployment.json`; release-status docs repeat
`building`/`preparing`; `SKILL.md` mentions a nonexistent build container and a removed
`init --remote`; README shows a JSON runtime snippet instead of the RON shape;
`docs/security/invariants.md` calls the deploy identity `bonesdeploy` while code uses
`deploy`; `.agents/skills/code-placement/SKILL.md` mentions Python and `transport.rs`;
`.vscode/settings.json` points at a removed Rails template path; a spec and e2e code use
the rejected `BONES_COMPOSE_PORT`.
**Consequence:** Operators and agents receive several incompatible mental models, and a
removed flag/renamed key can cause retries or config-load failures.
**Remediation:** Update the specific lines, regenerate the HTML from the `.d2` sources,
and derive embedded docs from clap/status types where possible.
**Verification:** `grep transport.rs docs .agents` is empty; regenerated page; docs match
`release list`.

## M39. `tests/ASSERTIONS.md` is a stale generated inventory
**Severity / confidence:** minor / high · `[corroborated]`
**Evidence:** 127 of 395 documented test names no longer exist in source, including tests
from removed Python-era and transport modules; the generator `cargo assertions` is not
configured.
**Consequence:** It cannot be trusted for coverage review and hides lost behaviors.
**Remediation:** Regenerate with the current tool if it exists, or delete/mark historical.
**Verification:** Every documented name exists in source, or the file is gone.

## M40. Small dead API and no-op plumbing remain from recent migrations
**Severity / confidence:** minor / high · `[verified]` for the listed items
**Evidence:** `--continue-update` is plumbed (`cli/args.rs:90`, `cli/dispatch.rs:41-45`,
`update/mod.rs:24,91`) but never read. `materialize_project_artifacts(_, _runtime)`
(`bonesinfra/lib.rs:33`), `build_contract::environment(_, _source_context)`
(`build_contract.rs:105`), and `wire_shared::run(_, _snapshot)` (`:11`) accept ignored
parameters. `RuntimePlan::Custom` has no constructor yet branches in
`runtime/mod.rs:48,132`, `native.rs:48,100`, and `declarations.rs:124`;
`Assets::Custom` likewise. `chown_tree_to_user` and `ensure_builder_image` have no
callers. `build_user_for`/`build_group_for`, `LARAVEL_TEMPLATE`,
`RUNTIME_PYTHON_VERSION`/`RUNTIME_RUBY_VERSION`, and `ParsedDotEnv::needs_rewrite` are
unused. `geteuid` is hand-declared despite `libc`. `site-nginx.conf.j2` is an orphan
template describing a different socket posture.
**Consequence:** The API suggests capabilities that do not exist and makes call sites
noisier; orphan assets suggest security postures that are not deployed.
**Remediation:** Remove the flag, ignored parameters, unreachable variants, dead helpers,
and orphan asset after checking published-crate consumers; use `libc::geteuid`.
**Verification:** Workspace compiles and tests pass; grep finds no references.

## M41. Four atomic-write variants and two file-lock variants coexist
**Severity / confidence:** minor / high · `[verified]` writers, `[corroborated]` locks
**Evidence:** `config/file.rs:11-36` (create_new, preserves mode, cleans temp),
`bonesremote/control_plane.rs:74-101`, `shared/environment.rs:42-58`,
`release/state/atomic.rs:16-44` (File::create, sets mode after write, leaks temp on
error). Locks: `bonesdeploy/build/local_lock.rs:13-48` and
`bonesremote/release/state/mod.rs:63-96`.
**Consequence:** Durability and permission behavior differ; a fix must be repeated and
can be missed.
**Remediation:** One core atomic-write helper with explicit mode/owner policy and one
lock type; keep caller-specific messages.
**Verification:** Crash/replace tests and lock-contention tests.

## M42. Shell quoting has two implementations with different output
**Severity / confidence:** minor / high · `[verified]`
**Evidence:** `bonesdeploy/src/infra/ssh.rs:235-237` hand-escapes single quotes;
`bonesinfra/src/shell_quote.rs:5-7` delegates to `shlex` (quotes only when needed).
**Consequence:** Two security-sensitive encoders disagree; commands cannot be reused
verbatim across crates.
**Remediation:** One shared implementation in core.
**Verification:** Property test: both outputs round-trip through a shell.

## Additional minor residue (not separately numbered)

| Item | Evidence | Note |
|---|---|---|
| `ManifestFormat` degraded to a string | `cli/dispatch.rs:91-97`, `commands/site/manifest.rs:10-18` | Pass the enum through instead of re-parsing `"json"`. |
| `prompt_free_command` duplicates `command` | `commands/skill.rs:26-31,174-176` | Drop the field or give it distinct semantics. |
| Infallible `Result` kept "for the boundary" | `config/local_env.rs:85-91` | Return the map; callers stop adding `?`. |
| Non-Unix branch in a Linux-only product | `config/file.rs:38-45` | Dead portability code. |
| `mise::VERSION` embedded in `BINARY_URL` | `bonesdeploy-core/src/mise.rs:6-8` | Derive the URL from the version or assert consistency. |
| Builder image digest duplicated inside the image string | `paths.rs:84-86`, `build_contract.rs:15-16,222` | Assert `image.ends_with(digest)`; a stale pair can mix toolchains in the cache. |

---

# Hypotheses requiring confirmation

These are plausible but were not demonstrated by a test or runtime trace. They are kept
separate so they are not mistaken for verified defects.

1. **Re-init corrupts framework settings** (M8): `init` on an existing framework project
   writes `Framework::custom()` with settings it does not declare. Confirm by running
   init twice and loading.
2. **Compose-without-ingress leaves stale requirement links** (M22): the target's
   `.requires` directory is not reset unless `compose_port` is set. Confirm with a
   systemd transaction.
3. **Declared framework permissions cause runtime write failures** (M3): sealed
   directories are `0750`. Confirm with a Laravel worker writing to `bootstrap/cache`.
4. **Laravel first deploy fails on `APP_KEY`** (M5): `secrets init` blanks it, then
   prepare tries to write the root-owned shared `.env` as the runtime user.
5. **A non-default Node pin in the e2e harness is silently discarded** (M8): saving
   rebuilds settings from `runtime.extra`/`runtime.node_version`.
6. **Rollback after a rollback selects a rejected release** (M14): the `C→B→D→rollback`
   sequence, because rollback uses sorted directory order.
7. **Shared paths are meant to be release-wired** (M16): the code never wires them;
   whether applications should use absolute shared paths is undocumented.
8. **Host-support duplication can already disagree** (M21): not exercised; both parsers
   currently accept the same inputs.
9. **`BUILDER_IMAGE` alias can silently mix toolchains** (M25): the cache key uses the
   digest while Docker uses the composite string.

# Investigated without consequential findings

- `SiteMutation` as a lock-plus-config invariant is real even though its universality is
  overstated (M31).
- `DeployOperations` and `SiteLifecycle` traits: both have real test implementations.
- Framework definition → `RuntimePlan` pipeline: distinct layers; the interpreter does
  not dispatch on framework name apart from the transition cleanup in M22.
- Manifest declarations vs inspection vs deletion validation: deliberate
  defense-in-depth at a trust boundary; persisted plans are revalidated before execution.
- `ProvisioningPlan` phased concurrency and the `prepare_*`/`apply_*` split: essential to
  host-mutation ordering.
- `SupportedHost` validation in both server-setup chains: deliberate.
- Doctor security collection/evaluator split: clean separation.
- Dependency direction in `docs/ARCHITECTURE.md` matches the observed crate layout.
- Artifact manifest binding of site, target, kind, length, and digest (revision is the
  exception in M10); the single site mutation lock; centralized `DeploymentPaths`
  (despite M25's overlaps); declarative framework packages with Rust-owned privileged
  capabilities.

# Deliberate translations that are not defects by themselves

- `project_name` ↔ `site`: a site is one BonesDeploy project, and the control plane
  refuses a mismatched identity (`control_plane.rs:57-63`). The problem is the untyped
  strings and the `project_root` overload (M30), not that two entities exist.
- `ArtifactManifest.site`: the same identity crossing a process boundary, checked
  against `--site` (`request.rs:15-17`).
- `bonesdeploy-<site>` as a Docker Compose project name: a legitimate namespaced
  derivation, though exposing it as `project_name` is confusing (M17, M36).
- `DeploymentPhase` → public status: the projection is necessary; the inconsistency and
  undocumented mapping are the finding (M13), not the existence of a projection.

# Limitations

- No dynamic verification was possible in this read-only pass; runtime consequences are
  labeled hypotheses where they were not directly observable.
- Some findings rely on investigator evidence rather than independent re-reads; those
  are tagged `[corroborated]` and carry the investigator's confidence, not proof.
- Published-crate external consumers could not be checked, so dead-API removals need a
  semver decision.
- The prior focused audit at `docs/audit/conceptual-integrity.md` covers overlapping
  vocabulary issues; this report re-derived them independently and adds the systemic and
  sources-of-truth evidence.

# Quick-win follow-up

A focused remediation pass on branch `fix/quality-quick-wins` addressed the selected
findings without widening scope. Status:

| Finding | Status | Change |
|---|---|---|
| M4 | Fixed | The local `.env` grammar still accepts the four operator keys. `validate_dotenv` now rejects every `BONES_*` key, so `secrets push` and remote `shared/.env` installation cannot carry operator material such as the Borg passphrase. |
| M6 | Docs fixed; code follow-up remains | Current docs now state that `init` embeds the selected definition in `infra/config.ron`, does not install `framework.ron`, and materializes package templates/scripts separately. The dead `infra/framework/.env.example` read and update-refresh ownership remain open. |
| M10 | Docs fixed; duplicate removed | Docs now describe the enforced receipt checks: site, backend, length, digest, paths, and entry types; the manifest-declared revision is used as release identity, not compared with a separate CLI-supplied commit. Tests now exercise the production `receive_payload` path, and the test-only `receive` duplicate was deleted. |
| M18 | Fixed | `paths::deployment_lock_path` owns the derivation; BonesRemote passes its thread-local sites root and the CLI rebuild guard passes the product sites root, preserving both behaviors. |
| M24 | Fixed | Removed the unused `runtime_php_fpm_socket` path field and updated Compose-transition cleanup to remove the real `/run/php/php<version>-fpm-<site>.sock` sockets. |
| M27 | Guidance fixed; compatibility retained | The Python-installer error now names `framework.settings.python_version` in `infra/config.ron` instead of the rejected `runtime.python_version`. Obsolete runtime fields and `Runtime.permissions` were left in place to avoid gratuitous config breakage. |
| M28 | Fixed | `init` and local doctor now direct the operator to archive or remove `.bones` deliberately, then run `init`; they no longer point at an `update` that cannot migrate the layout. |
| M38 | Current docs fixed | Removed stale transport identities, release-status terms, deploy identity naming, the removed `init --remote` flag, JSON-shaped RON examples, the Rails Python-editor setting, and the stale e2e `BONES_COMPOSE_PORT` mutation; regenerated the architecture page from its D2 sources. Historical design specs were left as history except where they were directly misleading about the current contract. |
| M39 | Removed | Deleted the stale generated `tests/ASSERTIONS.md` inventory; no configured generator exists to refresh it. |
| M40 | Skipped | `--continue-update` is hidden and passed by an older binary to the installed binary after self-update. Removing it would break upgrade chains from older releases, so compatibility does not permit the cleanup yet. |
| M32 | Intentionally unchanged | Update still owns `infra/deployment` refresh; the ownership decision needs a product choice and was outside this pass. |
