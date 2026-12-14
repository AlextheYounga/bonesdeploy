# BonesDeploy v3

A remote release deployment tool for simple Linux servers. It produces two executables: `bonesdeploy` (local CLI for setup, provisioning, deployment, and management) and `bonesremote` (server-side release lifecycle executor, installed on the deployment host). BonesDeploy selects the configured local Git revision, builds a complete native or Compose artifact locally, and sends it over SSH for deployment. **We only handle Debian/Ubuntu machines.**

The command behavior is documented in this file and in the command examples in `README.md`.

## Deployment Methodology
We have an SSH deployment user named `deploy` that handles deployment concerns. This user has a home folder, restricted sudo ability, but no password login. We also have a per-project service user named after the project. This is not a shared `applications` user; it must be a dedicated user per project so isolation works on a shared server. This user has no home folder, no login, and no sudo ability. The project name `deploy` is reserved so the global deploy account cannot collide with a runtime identity. Names that collide with privileged or system accounts are rejected, and site setup refuses to adopt a pre-existing account unless the site's registration directory proves BonesDeploy owns that name.

The `deploy` account is a fresh-host contract. Existing hosts provisioned with the former `git` or `bonesdeploy` deploy account must be reprovisioned; no account migration or SSH fallback is provided.

### Just-in-Time Concerns
This project should prefer just-in-time mutations.

A concern should only be handled at the last responsible moment: immediately before the system would fail if that mutation did not occur. We should not widen permissions, rewrite symlinks, mutate shared state, or otherwise touch live project state early just because a later step might need it. The idea here is to limit the surface of attack time, so that potential vulnerabilities are not created by "jumping the gun" to solve a problem too early, long before it arises.

This principle exists to keep deployment behavior coherent and safe:

- the pre-deploy steps (doctor, artifact receipt, stage, wire) should validate and prepare isolated state, not mutate live state.
- build steps should operate on isolated workspace state whenever possible.
- activation concerns should happen at activation time.
- permission hardening should happen after a successful activation, not before.
- if a deploy fails, it should not leave behind broadened access or half-applied live mutations.

In practice, this means we should prefer:
- isolated staging over speculative live-state mutation
- narrow, local changes over recursive ownership changes
- exact, just-before-use fixes over broad upfront rewrites
- failure-safe sequencing over convenience

If a mutation can be delayed safely, it should be delayed.
If a mutation affects live state, it must be justified by an immediate need.

### Common Problems
- Shared groups have too many logic traps. My apps should not have 660 or 770 permissions on all files so that a deploy user can have read/write.
- I don't like ACLs; they're far too opaque.
- Setting up inotify systems are cumbersome.

### Permission Model

Permissions are a **provisioning-time contract**, not a deployment-time repair. The ownership layout is established once during `bonesdeploy server setup` and site setup, and never rewritten by deploy commands.

**Three identity classes:**

| Identity | Owner of | Scope |
|----------|----------|-------|
| `deploy` (deploy user) | Deployment SSH entry point | Artifact transport and deployment SSH entry point |
| `root` | Config and release state | Artifact receipt and control-plane import |
| `<site>` (runtime user) | Shared files, `/run/<site>`, writable paths | Mutates runtime state |
| `root` | System units, config dirs, deployment state, sealed releases | Provisions and runs the allowlisted BonesRemote lifecycle |

**Key mechanics:**

- `releases/` contains candidates owned by the runtime user while prepare runs, then sealed as `root:<site>` before activation.
- `shared/` is owned by the runtime user (`<site>:<site>`) — only the app writes here.
- Build input is temporary and disposable. Native scripts run only in local Docker against the exported committed source and upload one complete post-build artifact. Production never executes native application build scripts.
- Prepare scripts run as the runtime user after shared paths are wired and before `current` is repointed. Application dependencies and native extensions are built locally. Prepare scripts only validate the packaged dependency tree, run migrations, and collect static files (Rails and Django included) before activation.
- Local Git selects the committed source tree; production receives only the built artifact and never needs an application repository or first push.
- The `deploy` SSH session may sudo only exact config-sync and deploy commands; BonesRemote retains ownership of promotion, activation, and service restart.
- `bonesdeploy site export` is separate local administration: it connects as the configured root SSH user and streams a read-only ZIP of `shared/` directly to a private local file. It does not use the deploy identity, sudo, or BonesRemote.

### Release Visibility and Cancellation

`bonesdeploy site releases` asks `bonesremote` for the site's release state and renders the returned JSON locally; it stores no release state on the workstation. Releases are `active`, `previous`, `building`, `preparing`, or `interrupted`. The deployment phase remains available as detail, but a switched-but-unverified release is reported as `interrupted`, never `active` or `previous`. A `building` or cancellable `interrupted` release can be cancelled with `bonesdeploy site releases kill <release>`; cancellation removes its temporary build context, staged-release state, transient deployment metadata, and unreferenced Compose images. Builds run locally.

BonesRemote holds one OS-backed deployment lock per site. Deploys, cancellations, and site imports use the same stable lock, which lives outside the replaceable site dataset. A deploy or import must not stage or overwrite state while an uncommitted release is active or interrupted. Before staging, BonesRemote validates and safely receives the artifact before any release state is created.

Config sync also acquires that lock and refuses interrupted, unverified state.
Deploy loads its configuration after locking. Separate sync and deploy SSH requests
are not transactionally bound: operators must serialize the full sequence for a
site. A second sync between the first sync and deploy can replace its settings.

The previous release is recorded durably before switching `current`. `activated`
means switched but not yet verified, and blocks further mutation; only `verified`
commits the release. A post-switch state-write or service failure restores and
verifies the previous release before cleanup. Failed restoration retains recovery
evidence rather than clearing the active record.

The release each committed deployment actually replaced is retained in the
deployment state after the transient active record clears. Rollback restores
that recorded release, so `C -> rollback B -> deploy D -> rollback` returns to
`B`, not to the rejected `C`. Older state without a recorded origin keeps the
sorted-directory fallback; a recorded origin that has since been pruned makes
rollback refuse instead of silently selecting a sorted predecessor.

Deployment state (`deployment.json`, including the active deployment, staged
release pointer, and durable release origins) is written atomically (temp file,
fsync, rename, directory fsync)
so a crash or disk-full condition never leaves truncated state that status,
cancellation, or idle checks cannot parse. Previous `active-deployment.json` and
`staged-release` files are migrated on first read. If malformed state is found,
`bonesremote release recover --site <site>` quarantines it after proving no
deployment is running.

## Bones Scaffolding
```
.env                      # gitignored application environment + four local BONES_* values
infra/secrets/.env.gpg    # encrypted production application environment
infra/config.ron         # committed framework, deployment, and public build configuration
infra/deployment/
├── build/
│   ├── 01_install_build_deps.sh
│   └── 02_run_build.sh
└── prepare/
    └── 01_prepare.sh
```

BonesInfra is a native Rust provisioning library under `crates/bonesinfra/src/`. BonesDeploy calls its async entry points directly; BonesInfra derives typed context from `Bones`, builds RustInfra plans, and executes them over SSH. Managed sources under `crates/bonesinfra/templates/` are fully materialized under `infra/templates/`. No Python, wheel, subprocess request, pip environment, or virtualenv participates in provisioning. See `crates/bonesinfra/src/lib.rs`.

### Project Configuration and Environment
Rust is the sole parser of project configuration. Committed, non-secret settings
live in `infra/config.ron`; the gitignored root `.env` stores application values
plus four local `BONES_*` values: host, domain, email, and Borg passphrase.

- `infra/config.ron` owns project identity, SSH user and port, deployment branch,
  framework capabilities and answers, build settings, and backup schedule/retention.
- `LocalEnvironment` preserves application-owned `.env` content and overlays
  `BONES_HOST`, `BONES_DOMAIN`, `BONES_EMAIL`, and `BONES_BORG_PASSPHRASE`.
- `ProductionEnvironment` is the decrypted `infra/secrets/.env.gpg`, conceptually `.env.production`, published to the host as `shared/.env` by `bonesdeploy secrets push` (which `deploy` also invokes when the remote file is missing). It contains application runtime keys; the shared grammar rejects every `BONES_*` key in this environment.

Public build inputs live in `deployment.build.env` in `infra/config.ron`.
Framework runtime versions and answers live in `infra/config.ron` under
`framework.settings`. Provisioning defaults to `24.19.0`.

BonesDeploy does not select or provision built-in databases and caches. Native
sites use independently managed services. Compose sites declare supporting
services in their Compose file.

Example local `.env`:
```dotenv
# Local environment for the application.
APP_URL=http://app.example.test

BONES_HOST=deploy.example.com
BONES_DOMAIN=app.example.com
BONES_EMAIL=ops@example.com
BONES_BORG_PASSPHRASE=<generated>
```

### Build-time configuration
`deployment.build.env` in `infra/config.ron` declares non-secret values injected into
the build container at build time.

```env
Config(
    schema: 1,
    framework: Framework(...),
    deployment: Deployment(
        build: Build(env: {
            "NEXT_PUBLIC_API_URL": "https://api.example.com",
            "NEXT_PUBLIC_SITE_NAME": "Example",
        }),
    ),
)
```

Rules:
- `infra/config.ron` is committed to Git and visible in plaintext.
- The exported build tree excludes the root `.env` and `infra/config.ron`; build inputs arrive only through the build environment contract.
- Build values are never copied into runtime `shared/`.
- `BONES_*` names are reserved and cannot be used.
- Duplicate keys and invalid names fail clearly during the build.

The build environment consists of:
1. Existing generic variables (`PROJECT_NAME`, `WEB_ROOT`, etc.).
2. Values from `deployment.build.env` in `infra/config.ron`.
3. Safe derived `BONES_*` values projected directly from local `Bones`
   configuration.
4. Fixed internal values such as `BUILD_CACHE_DIR`.

Laravel builds use Composer `2.8.12` by default. Set `COMPOSER_VERSION` in
`deployment.build.env` to select another stable `x.y.z` Composer release compatible with
the selected PHP version. Builds download the pinned PHAR directly with curl,
verify its SHA-256 checksum, and use bounded network timeouts.

Derived `BONES_*` values win over build environment collisions because they represent
canonical local Bones configuration. Separately, config sync sends the committed
configuration itself as the remote control-plane snapshot, so the server never
re-derives a narrower copy and machine-local `.env` values stay local. The
encrypted `infra/secrets/.env.gpg` is
the source of truth for the complete remote `shared/.env`; `bonesdeploy secrets
push` atomically replaces that file without reading or merging another
environment file. The remote environment is application runtime data, not
BonesRemote control-plane configuration.

### Update
`bonesdeploy update` updates only the two binaries and the local managed
templates. It installs the matching crates.io `bonesdeploy` when the
workstation CLI is older, downloads the matching static `bonesremote` binary
to the server when the runner is older, and refreshes `infra/templates/`
locally. It applies no local or remote patches. The `infra/` refresh is a local
Git change the operator reviews and commits; remote changes reach a server
through `site setup` and `site runtime`, not through `update`.
`--skip-local` and `--skip-remote` skip the corresponding binary update and,
for local, the template refresh. Update does not migrate legacy Python-era
`.bones` or wheel project layouts; projects must already use the `infra/config.ron`
plus `infra/` layout.

### Scheduled Backups
Newly initialized projects get one encrypted Borg repository per site at `/var/lib/bonesdeploy/backups/<site>.borg` (`repokey-blake2`). `bonesdeploy init` generates `BONES_BORG_PASSPHRASE` in `.env`; schedule and retention live in `infra/config.ron`. Re-initializing preserves both. Server setup installs Borg. Site provisioning writes the passphrase to the root-only `/root/.config/bonesremote/sites/<site>/.borg_passphrase` (mode `0600`), creates the repository, and renders `/etc/cron.d/bonesdeploy-<site>-backup` from the configured schedule.

The cron entry runs `bonesremote backup run --site <site> --keep-days <retention>` as root, piped to journald through `systemd-cat`; there is no user-facing backup command and no other trigger. Each run archives only the site's `shared/` directory under the site lock as `<site>_<YYYYMMDD_HHMMSS>` (UTC), then prunes archives older than the configured retention (default 30 days). Projects without a passphrase (initialized before this feature) keep their previous behavior. Backups are local to the deployment server: external replication, restoration workflows, and database dumps are the user's responsibility and are not automated.

### Native Artifact Build
Every native deploy resolves the configured branch to one exact committed
revision, exports it, and runs the numbered build scripts locally in Docker with
the pinned `linux/amd64` builder. Docker is the only local build engine. The
CLI pulls the pinned builder automatically when it is not installed locally. The
configured build timeout applies independently to each local Docker build
operation; a value of `0` leaves those operations unbounded. Failed or timed-out
native builds restore mounted ownership before their temporary container state is
removed. Compose builds similarly clean up their generated release image tags.
build receives fixed public contract metadata and values explicitly declared in
`deployment.build.env`; it does not inherit ambient variables or receive the
root `.env`, runtime environment, credentials, host home, SSH agent, or Docker
socket.

The local build packages the complete post-build context as a `tar.gz` and
streams it over SSH with a manifest. The manifest declares the source revision,
which names the release; BonesRemote checks the site, runtime backend,
compressed length, and SHA-256 digest before extracting bounded relative paths
and safe relative symlinks. It does not independently compare that declared
revision with a CLI-supplied commit or verify the builder identity. It then promotes,
wires shared paths, prepares, seals, activates, restarts, prunes, or rolls back
through the one shared lifecycle. Production hosts create no native build user,
cache, rootless container state, or image store, and no failure falls back to a
server-side build.

Receipt limits are explicit: 64 KiB manifest, 2 GiB compressed payload, 100,000
archive entries, 4 KiB paths and symlink targets, and 4 GiB expanded file
content. Compose image inventories are limited to 128 services. Previous-
installation migration, registries, private credentials, signing, SBOMs, and
resumable upload are deferred; the current transport is a complete artifact
over SSH with a verified manifest and payload digest.

### Deployment Folder
This folder stores build and prepare scripts. Build scripts live in `deployment/build/`, must use the `NN_name.sh` convention (for example, `01_install_deps.sh`, `02_run_build.sh`), and run in lexical order in local Docker with `cwd=/workspace/source`. Other files, including `README.md`, are ignored. The build container receives the exported source tree, scoped local cache, fixed public contract metadata, and public values from `deployment.build.env` in `infra/config.ron`. It does not receive the root `.env`, runtime secrets, `shared/`, `current`, `releases/`, any production application repository, host home, SSH agent, credential stores, or Docker socket. Prepare scripts live in `deployment/prepare/`, use the same naming convention, run in lexical order as the site runtime user with `cwd` set to a runtime-owned candidate release, and are the right place for migrations, cache warmups, and other runtime-state work.

## Crate Structure
This Cargo workspace has four crates under `crates/`:
- `bonesdeploy` for the local CLI binary
- `bonesremote` for the server-side binary
- `bonesinfra` for native RustInfra provisioning plans, framework runtimes, manifest/deletion safety, and managed templates
- `bonesdeploy-core` for code that must be common to both binaries

### Path Centralization
All product-owned paths must live in `crates/bonesdeploy-core/src/paths.rs`.

Other modules may derive subpaths by joining values from `bonesdeploy-core::paths`, but they must not introduce their own independent path roots, filenames, or install locations.

This applies to Rust code, bonesinfra's internal operations/templates, and docs examples that describe the system layout. It covers: project layout files (including legacy layout names rejected on load), the framework package tree, Compose project and release files, managed template names (`TEMPLATE_*`), bonesinfra source assets (`ASSET_*`), host installation paths, and project-derived nginx/systemd unit names (`nginx_site_config_name`, `cloudflared_site_config_name`, `site_target_name`, `names::service_unit`).

```
bonesdeploy/
├── Cargo.toml                  # workspace root
├── crates/
│   ├── bonesdeploy/
│   │   ├── kit/                # embedded scaffolding templates
│   │   └── src/
│   │       ├── assets/         # rust-embed asset collections
│   │       ├── cli/            # clap args + dispatch
│   │       ├── commands/       # public workflow orchestration
│   │       ├── infra/          # SSH, Git, and remote integration boundaries
│   │       ├── ui/             # prompt helpers
│   │       ├── config.rs
│   │       └── main.rs
│   ├── bonesremote/
│   │   └── src/
│   │       ├── cli/            # clap args + dispatch
│   │       ├── commands/       # remote command handlers
│   │       ├── inspection/     # read-only operating-system queries
│   │       ├── privileges.rs   # privilege checks for root-only commands
│   │       ├── release/        # release lifecycle, cleanup, locking, and state
│   │       ├── runtime/        # systemd and Compose runtime control
│   │       ├── shared/         # shared-data transactions
│   │       ├── control_plane.rs
│   │       └── main.rs
│   ├── bonesinfra/
│   │   ├── src/                # native RustInfra provisioning library
│   │   └── templates/          # embedded sources for project-local templates
│   └── bonesdeploy-core/  # config schema + central paths
└── docs/
```

### Framework Packages
Built-in framework packages live under `crates/bonesdeploy-core/frameworks/<fw>/`
directories. Each package carries a validated `infra/framework/framework.ron`
source definition, optional package templates under `infra/framework/`, and
build or prepare scripts under `infra/deployment/`. Initialization embeds the
selected definition in `infra/config.ron`, materializes package templates under
`infra/framework/templates/`, and installs build or prepare scripts under
`infra/deployment/`; it does not install `framework.ron` itself. A local package
directory passed to `bonesdeploy init --template <directory>` uses the same
contract:

- `frameworks/laravel/`    → Laravel (PHP + PHP-FPM)
- `frameworks/django/`     → Django (Python + Gunicorn)
- `frameworks/hono/`       → Hono (Node.js + nginx proxy)
- `frameworks/angular/`    → Angular (static browser application)
- `frameworks/next/`       → Next.js (Node)
- `frameworks/nuxt/`       → Nuxt (Node)
- `frameworks/sveltekit/`  → SvelteKit (Node)
- `frameworks/vue/`        → Vue (Node)
- `frameworks/rails/`      → Rails (mise-managed Ruby + Puma)

Django site setup installs the exact `python_version` through mise and only the
runtime libraries the definition declares in `Apt(packages: [...])`. The bundled
definition declares none: the mise Python build bundles SQLite, FFI, and its
standard extensions. The local build installs `requirements.txt` into
`.python-packages` and packages release launchers under `.venv/bin`; remote
prepare only validates the packaged application, runs migrations, and collects
static files. Build-time headers and compilers come from the definition's
`build_packages` and run only in the build container. Deployment does not
require production package-index access, and incompatible artifacts fail before
activation.

Rails site setup installs the exact `ruby_version` through mise and only the
runtime libraries the definition declares; the bundled definition declares none
because the mise Ruby build statically links SQLite, YAML, and FFI. The local
build packages the production `vendor/bundle`; remote prepare checks that bundle
and runs migrations without installing or compiling gems. Build-time headers and
compilers come from `build_packages` and run only in the build container.
Incompatible artifacts fail before activation, and deployment does not require
production gem-source access.

Packages declare typed framework settings, runtime shape, permissions, shared
paths, services, and deployment assets. They also declare `build_packages`,
`build_php_extensions`, and `build_corepack` for the local builder. Definitions
written before those fields existed fall back to the built-in package's
declarations, so an updated BonesDeploy keeps existing projects building. The pinned
`buildpack-deps:bookworm-curl` builder installs the declared build packages
before running scripts; Node 25+ also receives `libatomic1` in the builder and
on native Node servers. Managed runtime installation needs `curl`, CA
certificates, and `flock`; mise extracts the supported runtime archives without
`xz-utils`. BonesInfra interprets the installed
definition without framework-name dispatch; Rust continues to own privileged
capabilities and system paths.

Native application services may make ordinary outbound DNS and HTTP(S)
connections over IPv4 and IPv6 independent of their ingress listener; Unix
sockets remain supported, while per-site nginx keeps its listener-driven
address-family restriction. AppArmor reads only bounded resolver state under
`/etc` and `/run` for that purpose. Nuxt SSR sites receive a writable
`shared/content` directory and permission to execute-map shipped `.node`
addons beneath the sealed release; the application owns its Nuxt Content
database file and BonesDeploy does not migrate it.

Projects materialize managed templates under `infra/templates/` and keep the
selected framework definition and answers in `infra/config.ron`; package
templates, when present, live under `infra/framework/`. Rust BonesInfra resolves
only these project-local copies. Site setup uses one generic static placeholder
instead of framework-specific placeholder applications. Custom provisioning is
temporarily unsupported: new projects do not create `infra/custom/`, and
migration/update stops without changing it when legacy custom content exists.

Static runtimes deploy from a `web_root` subdirectory of each release that nginx serves. Angular uses the current `@angular/build:application` builder with `dist` as its output base and serves `dist/browser/`. For `is_static = true`, Next.js must set `output: "export"` in `next.config.js`/`next.config.mjs`/`next.config.ts`; otherwise the first deploy fails with *"Static Next.js deployments require out/index.html"*.

### BonesDeploy CLI Commands
- **init**:
  - Loads `infra/config.ron` plus root `.env`, or collects user input via prompts.
  - Validates the project name, host, SSH port, and Git branch before writing project configuration or scaffolding.
  - For fresh init, waits until prompts complete before writing `infra/config.ron` and root `.env`.
  - Updates `.gitignore` to keep `.env` local.
  - Prints next-step guidance to run `bonesdeploy server setup --yes` and `bonesdeploy site setup --yes` before first deploy.
  - Saves public settings to `infra/config.ron` and host, domain, email, and backup passphrase to root `.env`.
  - Framework selection, definition, and answers are saved into `infra/config.ron`; package templates and scripts are installed under `infra/`.
  - `--template <name>` selects a built-in package and `--template <directory>` selects a local package. `--framework-var <key=value>` (repeated) overrides package variables; answers are validated against the package's question schema before writing `infra/config.ron`.

- **doctor**
  - Root `bonesdeploy doctor` runs both `server doctor` and `site doctor`, reporting both failures when necessary.
  - `bonesdeploy site doctor --local` checks `infra/config.ron`, local root `.env`, and numbered deployment scripts.
   - Site remote checks open a privileged SSH session, synchronize the committed `config.ron` to `/srv/conf/<site>/config.ron`, then run `bonesremote doctor --site <project>`.
    - `bonesremote doctor --site <project>` requires root and reads the synchronized `/srv/conf/<project>/config.ron` for the runtime backend and Docker ingress port (a missing or previous-format snapshot is reported as pending with guidance that names the site). It checks the host baseline (distribution, AppArmor, deploy identity, BonesRemote roots and binary, sudoers, firewall, fail2ban, unattended-upgrades, etckeeper), imported control-plane state under `/root/.config/bonesremote/sites/<project>/`, runtime user/group constraints, `shared/` and `releases/` layout, and `<project>-nginx.service`. Docker daemon and image checks run only when the synchronized configuration declares the Docker backend — never inferred from `/run/<site>`.
    - The security audit is read-only and fail-closed. It verifies site identity isolation (unique UIDs/GIDs, no login shells, no cross-site group membership, deploy not in runtime groups), runtime sudo absence, privileged configuration root-control (recursively inspecting systemd, sudoers, nginx, AppArmor, and BonesRemote state plus their parent chains without following symlink targets), and release activation (current must be a valid symlink resolving inside the site's releases directory; active release roots and activation parents must be immutable to the runtime identity). The audit never reads other sites' control-plane snapshots, and under `--site <project>` it reports only findings that implicate that site, so one site's state can never fail another site's doctor. `bonesremote doctor --site <project> --exhaustive` additionally inspects every entry in that active release for permission drift; this can take time on large releases. BonesInfra renders and validates the deploy-user sudoers policy during provisioning rather than probing with fabricated commands during doctor. POSIX ACLs on protected paths are detected through extended attributes and reported as UNVERIFIED. Supplementary groups are collected through `id -G`. Required evidence that cannot be collected is reported as UNVERIFIED and causes doctor to fail.
   - Server doctor verifies Debian 12+ or Ubuntu 24.04+ on `x86_64`, AppArmor, deploy identity, BonesRemote roots and binary, sudoers, firewall, fail2ban, unattended-upgrades, and the etckeeper installation. `--verbose` prints successful remote reports.

- **site manifest**
  - Inspects every project-specific filesystem artifact and managed systemd service expected by the effective framework, service, and SSL strategy. Shared host-wide packages, daemons, and configuration are excluded.
   - Calls native `bonesinfra::manifest::inspect`, then renders the typed report as the public text tree or stable JSON.
  - Uses typed Rust declarations, canonical `DeploymentPaths`, and read-only RustInfra facts.
   - The text tree uses colored status markers for present, missing, and wrong-kind paths and for managed-service health. `--format json` retains complete artifact and service metadata for automation and never includes file contents or secrets.

- **site delete**
  - Runs a local, read-only manifest preflight before any remote mutation and requires the exact configured project name unless `--yes` is supplied.
  - Passes that validated, secret-free inventory directly to BonesInfra, which idempotently stops declared services and removes declared artifacts. After teardown succeeds, BonesRemote removes the site's registration under the deployment lock; missing resources and registration are successful no-ops.
  - Retains local project source, Git configuration, secrets, and caches. It does not remove shared host packages or daemons.
  - Removes the scheduled-backup cron entry but preserves the Borg repository
    and passphrase. Before removing registration, it retains the root-only key
    as `/root/.config/bonesremote/sites/.<site>.borg-passphrase`, outside the
    removable site directory. A different previously retained key is never overwritten.
  - After ingress has been torn down and Nginx has reloaded, removes the site's
    certificate lineage as a whole with `certbot delete --cert-name`. It never
    unlinks individual Certbot `live` or `archive` files. Absent lineages are a
    successful no-op on rerun.
  - Only a lineage with readable and matching `fullchain.pem`/`privkey.pem`, a
    certificate whose subject alternative names are exactly the site domain,
    and a renewal configuration with `authenticator = webroot`, this site's
    exact webroot path, and this domain's exact webroot-map entry is considered
    exclusively BonesDeploy-owned.
  - Before deletion it also requires no remaining Nginx reference to the live
    or archive path, no other renewal configuration referencing it, no other
    live entry aliasing its archive, and live links that resolve inside that
    lineage's own archive. Shared or multi-domain certificates, manually managed
    lineages, aliases, and broken or ambiguous lineages are preserved rather
    than guessed at. If a safety check is unavailable or inconclusive, the
    lineage is retained.

- **site export**
  - Uses the configured root SSH identity to run a fixed `zip -q -r -y - shared` command from the canonical site root and streams the result to the workstation.
  - Includes hidden files such as `shared/.env`, stores symbolic links without following them, and writes a `0600` local ZIP atomically without overwriting an existing path.
  - Is a live best-effort view, does not acquire the deployment lock or stop services, and is not a Borg backup operation.

- **site import**
  - Accepts an export-compatible ZIP rooted beneath `shared/`, requires exact project-name confirmation unless `--yes` is supplied, and replaces rather than merges remote shared data.
  - Streams the archive to a private same-filesystem transaction, rejects unsafe paths, links, types, conflicts, permissions, and resource usage, then stops `<site>.target` only for atomic directory exchange.
  - Ignores archive `shared/.env`, preserves the existing protected remote file, normalizes imported ownership and modes, restarts and verifies registered services, and restores the previous tree after restart failure.
  - Persists root-owned transaction state and uses directory inode identities to recover a process interruption without guessing whether exchange occurred. Application-managed sessions, caches, logs, uploads, and similar files remain opaque.

- **deploy**
  - SSHes into the configured host as `deploy`, synchronizes `config.ron` as the control-plane snapshot through `sudo -n bonesremote config sync --site <project>`, then runs the existing root-required lifecycle through `sudo -n bonesremote deploy --site <project>`.
  - Pushes secrets only as a fallback: if the remote `shared/.env` is missing, it runs the same push as `bonesdeploy secrets push` before deploying. Otherwise it does not modify the remote environment; run `bonesdeploy secrets push` explicitly to replace `shared/.env` from the encrypted local source.
  - Sends the artifact built from the configured local branch; production does not resolve a source branch.

- **server setup**
  - Calls native `bonesinfra::provisioning::apply_server_setup`, which builds a phased RustInfra plan directly from `Bones`.
  - Runs packages plus the configuration that depends on them (firewall, fail2ban, unattended upgrades, BonesRemote, sudoers) in one chain while deploy identity, kernel-module, and SSH hardening operations run in a second chain; the etckeeper record waits for both.
  - Provisions shared packages, hardening (including an sshd drop-in that disables password login for root), firewall, deploy identity, BonesRemote roots and binary, and sudoers.
  - Installs etckeeper and initializes `/etc` as a Git-backed etckeeper repository using package defaults.
  - Every successful mutating BonesInfra provisioning flow (server, site, services, runtime, SSL, helpers) ends with an etckeeper commit of its resulting `/etc` changes; read-only `manifest` flows do not commit.
  - Does not read project runtime, service, framework, DNS, or release settings.

- **site setup**
  - Verifies this site's readiness before any site mutation: it synchronizes the project snapshot and runs the site-scoped remote doctor (including the host baseline), so other sites on the server cannot block it.
  - Runs site base, runtime, and site doctor in that order.
  - The local builder image is prepared just in time at deploy/build time, not during site setup.
  - Site base creates site identities, paths, root-owned control-plane state, and a placeholder release.
  - For projects with a configured Borg passphrase, site base also provisions the scheduled backup: root-only passphrase file, encrypted repository, and the `/etc/cron.d` schedule entry. Borg itself is installed during server setup.
   - Does not push Git or secrets, configure SSL, or deploy a release.
   - Can provision a site afresh after deletion because completed deletion removes the prior BonesRemote registration.

`bonesdeploy update` resolves the latest published GitHub release, validates that
its `v<version>` tag matches both package manifests, clones that exact tag for
the local managed-template refresh, installs the matching crates.io
`bonesdeploy`, and downloads the matching static `x86_64` `bonesremote` asset.
It does not apply patches or mutate remote project infrastructure. ARM hosts
fail clearly because release binaries currently support only `x86_64`
Debian/Ubuntu.

- **site runtime**:
  - Reapplies the configured runtime settings from `config.ron` to the host and provisions the selected framework's runtime.
    - Calls native `bonesinfra::provisioning::apply_runtime` against the configured host as the configured `ssh_user`.
  - Native server frameworks and Compose runtimes execute a phased plan: the slow package or language-runtime install runs beside independent filesystem, systemd, nginx, and AppArmor configuration, and service activation waits for both chains.
  - Native sites run project and framework provisioning. Compose sites configure Docker's official Debian/Ubuntu apt repository, install Docker Engine and the Compose plugin, render the generic Compose systemd unit, and optionally configure nginx for `runtime.compose_port`.
  - Configures per-site runtime assets: AppArmor profile, nginx router + per-site config + systemd service, and runs `bonesremote doctor`.
  - Does not install, configure, or start Cloudflare Quick Tunnels. Temporary public ingress is an explicit `site tunnel` lifecycle.
  - Does not handle SSL; use `site ssl` for TLS configuration.

- **site rebuild**
  - Reapplies an existing site's remote runtime in place after tool or `infra/` template updates; it never deploys an application release.
  - Preflight runs local project checks, a site-scoped remote doctor (snapshot synchronization plus site and host-baseline checks, scoped so other sites cannot fail it), a best-effort uncommitted-change warning, a best-effort remote `bonesremote version` warning, and a read-only manifest inspection, then confirms the maintenance window unless `--yes` is supplied.
  - Site base provisioning runs before the switch, so a failure there leaves the old site serving.
  - The switch holds the site's release deployment lock from BonesRemote (`/root/.config/bonesremote/sites/.<site>.deployment.lock`) through `flock` on a dedicated SSH channel, then reapplies the runtime and restarts native or Compose services through `apply_runtime`. Closing the channel releases the lock, so a crashed CLI cannot strand it.
  - Verification runs site doctor and a second manifest inspection; the doctor verifies the snapshot without re-synchronizing it, because the rebuild holds the deployment lock that `config sync` requires and preflight already published the snapshot. A previously present artifact or running managed service that disappeared fails the command with rerun guidance and the no-rollback contract.
  - Cleanup discovers project-derived systemd units, their requirement links, and files inside managed configuration paths that current declarations no longer contain, then removes them through a revalidated secret-free deletion plan. Shared data, backup repositories and passphrases, TLS material, Docker volumes, and the current release are retained.
  - A site with an application service switches behind maintenance mode: the mode is enabled under the deployment lock before `apply_runtime` and disabled after it succeeds. A site whose nginx config predates maintenance mode has its ingress upgraded and the page armed under the deployment lock before the switch. A static site or a site already in maintenance mode switches without a new window. A failure during `apply_runtime` leaves maintenance mode on so visitors see the page rather than a gateway error.
  - The previous runtime generation is not restored after the switch; rerunning `bonesdeploy site rebuild` converges forward. Application releases roll back with `bonesdeploy rollback`.

- **site maintenance**
  - `on [--yes]` renders `/srv/conf/<site>/maintenance/index.html` and creates the `/srv/conf/<site>/maintenance/enabled` marker; `off` removes only the marker; `status` reports the marker and whether the installed nginx configuration supports it.
  - The per-site nginx configuration returns `503` with `Retry-After: 300` and the maintenance page whenever the marker exists, so toggling involves no service reload or restart and the application keeps running underneath. The ACME challenge location is untouched.
  - Served by the site's own nginx process, so a broken maintenance page cannot affect other sites; the shared host router only forwards to the site socket.
  - Requires BonesDeploy-managed ingress. Enabling on a site whose nginx configuration predates maintenance mode upgrades the ingress and enables the mode in one pass; custom runtimes without managed nginx are refused. Compose stacks without `runtime.compose_port` are unsupported.
  - Maintenance state is owned by this command and is protected from `site rebuild` cleanup.

- **site ssl**
  - Calls native `bonesinfra::provisioning::apply_ssl` and executes the RustInfra plan as root.
  - Resolves the actual usable Certbot lineage before planning. A lineage is usable only when its live certificate and key are readable, belong together, cover the domain, and have not expired. OpenSSL host and expiry checks are separate because `-checkend` can mask a `-checkhost` mismatch.
  - It prefers the canonical lineage named after the domain and then verified numeric suffixes such as `<domain>-0001`; a valid suffixed lineage is used even when the canonical renewal state is broken.
  - Reuses any usable lineage without invoking `certonly`, so a shared or multi-domain certificate that already covers the site is never rewritten for this one site. When the renewal file has this site's exact webroot configuration it runs `certbot renew --cert-name`, which renews only when due and keeps the stored SAN set. Other lineages are left to Certbot's normal automated renewal.
  - Verifies the selected certificate/key pair again immediately before writing the HTTPS router; a missing, mismatched, or erroring pair aborts before the live configuration is replaced.
  - When no usable lineage exists, obtains a certificate with an explicit `--cert-name` (the canonical domain, or the next free numeric suffix, considering live, archive, and renewal names) using the webroot challenge.
  - Re-renders the per-site runtime nginx router with TLS enabled, listening on 443. The HTTP server on port 80 remains available for the ACME challenge and normal HTTP traffic.
  - Separate from `site runtime` to keep certificate management decoupled from app runtime concerns.

- **site tunnel**
  - `start [--yes]` explicitly installs Cloudflared, creates a loopback-only root-nginx route to the per-site nginx Unix socket, and enables/starts `<site>-cloudflared.service` independently of `<site>.target`.
  - `status` reports the active ephemeral `trycloudflare.com` URL from the service journal, reports startup while the URL is pending, or reports that the tunnel is stopped.
  - `stop [--yes]` stops/disables the service and removes its unit and nginx route. The server-wide Cloudflared package remains installed for other sites.
  - Native sites are supported. Compose sites require `runtime.compose_port` so nginx remains the origin; application containers are never exposed directly by this feature.

- **rollback**
  - SSHes into the configured host and runs `bonesremote release rollback --site <project>`, which acquires the site lock and repoints `current` to the release the current release actually replaced without rebuilding, then restarts `<project>.target`. Sorted directory order is only used for older state with no recorded origin; a recorded origin that is no longer retained makes rollback refuse. If the restart fails, the original release is restored and restarted.

- **secrets**
  - Subcommands: `init`, `edit`, `push`.
  - Manages the GPG-encrypted production environment at `infra/secrets/.env.gpg`.
  - First initialization seeds the production environment from the selected framework's embedded environment example and the local application values, generates framework-native settings, validates, and encrypts the result. Framework paths that route persistent state into the provisioned `shared/` tree remain framework-owned even when the local `.env` carries a different path; local secrets and explicit external backend settings are preserved. If the encrypted file already exists it is returned untouched; later additions go through `secrets edit`.
  - `secrets edit` decrypts `infra/secrets/.env.gpg` for editing and re-encrypts on save.
  - `secrets push` validates the decrypted content and sends it to the typed `bonesremote shared install-environment` operation, which atomically replaces remote `shared/.env` under the same `SiteMutation` lock used by deploy and shared import. It does not read, merge, or upload the local root `.env`.

- **skill**
  - Embedded documentation for AI agents, plus the state-aware next-step compass.
  - `bonesdeploy skill` prints the orientation doc (`SKILL.md`) baked into the binary.
  - `bonesdeploy skill list` prints the names of every embedded topic doc.
  - `bonesdeploy skill doc <name>` prints a specific topic doc (`commands`, `workflows`, `methodology`).
  - `bonesdeploy skill next [--format text|json]` inspects `.env` and the remote host, then suggests the next prompt-free command across `uninitialized`, `server_missing`, `site_missing`, `ssl_missing`, and `ready` states. A Quick Tunnel is optional and does not affect readiness.
  - Topic docs are markdown files under `crates/bonesdeploy/assets/skill/` and are embedded with `rust-embed` alongside `kit/` and `frameworks/`.
- **version**:
  - Echoes the installed `bonesdeploy` version.

### BonesRemote CLI Commands
- **Release commands** live under `bonesremote release ...`
- **Service commands** live under `bonesremote service ...`
- **Shared commands** live under `bonesremote shared ...`; `import` receives a ZIP on stdin and `install-environment` receives validated dotenv plaintext. Both derive paths from `--site`, require root, and acquire the site mutation lock.
- **config sync**:
  - `--site <name>` receives `config.ron` on stdin, parses and validates it, refuses configuration whose `project_name` differs from `--site`, and atomically installs root-owned `/srv/conf/<site>/config.ron`. BonesDeploy invokes it through sudo before deploy and before remote-only commands.
- **deploy**:
  - Runs the full deployment lifecycle as root after the `deploy` SSH identity invokes the exact allowed command through sudo. It receives the locally built artifact; Git push is not part of deployment.
   - Orchestrates one shared lifecycle: artifact receipt → candidate release → shared wiring → backend preparation → seal release → activate → restart `<site>.target` → post-deploy pruning. Native sites receive a verified local Docker artifact and run host prepare scripts. Compose sites receive a verified image artifact, load its images, and skip numbered prepare scripts.
   - Native preflight validates nginx. Compose activation reconciles the stack from `current` with `up --detach --no-build --pull never --remove-orphans --wait`. On failure before activation, automatically drops the staged release. If the service restart fails after activation,
    restores and restarts the previous release before dropping the failed release.
  - `--site <name>`: validated site identifier used to load the synchronized control-plane snapshot and existing root-owned deployment state
- **doctor**:
  - Host mode checks `bonesremote` in `PATH`, the supported Debian 12+/Ubuntu 24.04+ `x86_64` platform, AppArmor support, and the deploy-user sudoers drop-in.
  - `--site <name>` loads `/srv/conf/<name>/config.ron` for the explicit runtime backend, checks the imported site boundary, and validates `<site>.target`. Compose checks include Docker Engine/plugin availability, Compose configuration, container health, optional loopback ingress, and one reduced-guarantee warning.
- **release stage**
  - Creates one exclusively named candidate in the existing root-owned lifecycle; the candidate is sealed as `root:<site>` before activation.
- **release wire**
	- Wires shared paths into the promoted candidate release, replacing declared paths with symlinks to the shared directory.
- **release activate**
  - Atomically validates and switches `current` to the staged release, restarts services, and restores the previous release if verification fails.
- **release drop-failed**
	- Deletes a failed staged release and clears staged release state.
- **release recover**
	- Quarantines malformed `deployment.json` state (and any legacy `active-deployment.json` or `staged-release` files) into the site's `recovery/` directory. It first acquires the site deployment lock, proving no deployment process is alive, so malformed state written by a crash can never wedge status, cancellation, or idle checks while a deploy runs.
- **release rollback**
	- Acquires the site deployment lock and requires an idle site, then repoints `current` to the release the current release actually replaced (using sorted directory order only for older state with no recorded origin). It is transactional: after switching `current`, it restarts and verifies the target, and if verification fails it restores the original release and restarts it before returning an error.
- **service restart**
	- Restarts the per-site systemd lifecycle target (`<project>.target`), which restarts all registered site services. Requires root privileges.

- **backup run**
	- Cron-invoked internal operation (requires root) for scheduled backups. It acquires the site deployment lock, reads the root-only passphrase file, creates one Borg archive of the site's `shared/` directory named `<site>_<YYYYMMDD_HHMMSS>` (UTC), and prunes archives older than `--keep-days`. The passphrase is passed to Borg through its environment, never as a command argument, and is never logged. Not intended for manual use.

BonesInfra owns site service membership. BonesRemote restarts exactly `<project>.target` for deploy and rollback.
- **version**:
  - Echoes the installed `bonesremote` version.

## Security Notes
- Sudo access for the deployment user is strictly limited by the `/etc/sudoers.d/bonesdeploy` drop-in provisioned by `bonesinfra` on the host.
- No broader sudo privileges are granted — the deploy user cannot run arbitrary commands as root, read root-owned files, or write outside their owned directories.
- All release artifacts are created with the setgid bit on `releases/` so the runtime group inherits read access without needing a post-deploy chown.
- The build workspace (`build/`) is private to the deploy user (`0700`), invisible to other processes.
- Native runtime processes are sandboxed via systemd, AppArmor, and dedicated runtime identities. Compose files are trusted privileged input and may select container authority outside that model; BonesDeploy does not automatically mount the Docker socket.

## Flow
- User runs `bonesdeploy init`, and the procedures outlined above are executed.
- Users can change deployment scripts and project-local templates. Custom provisioning code under `infra/custom/` is temporarily unsupported and must be archived or removed deliberately before migration.
- `bonesdeploy site doctor` checks the local and site environment, including whether the configured deploy branch resolves locally. Root `bonesdeploy doctor` composes server and site diagnostics.
- Doctor uses exit status for actionable failures; site setup does not require a first Git push.
- User runs `bonesdeploy deploy` to perform the actual remote release deployment.

### Primary Deploy Flow

1. `bonesdeploy deploy` resolves and exports the configured committed revision, then builds a complete local artifact. Only after packaging succeeds does it check or push production secrets, SSH into the configured host as `deploy`, synchronize `config.ron` through `sudo -n bonesremote config sync --site <site>`, and run `sudo -n bonesremote deploy --site <site>` with that retained artifact.
2. `bonesremote deploy`, running as root through the exact sudoers grant, loads the synchronized snapshot and orchestrates the existing pipeline:
   - **stage_release** — Create timestamped release state
    - **artifact_receipt** — Verify the manifest, digest, and bounded archive before extracting it into a temporary context
   - **release_promote** — Copy verified artifact contents into a runtime-owned candidate release
    - **wire_shared** — Symlink declared shared paths into the candidate release
    - **release_prepare** — Native: run `deployment/prepare/*.sh` as the site runtime user. Compose: skip numbered prepare scripts; migrations belong in the stack.
    - **release_finalize** — Seal the prepared release as `root:<site>`
    - **activate_release** — Atomically repoint `current`
    - **restart_services** — Restart `<site>.target`. The Compose unit reconciles the stable `bonesdeploy-<site>` project from `current` and waits for readiness.
    - **post_deploy** — Prune old releases beyond `releases`
    - On failure: **drop_failed_release** — Clean up staged release. Activation failure restores the previous release definition; Compose named volumes persist and their data is not rolled back.
