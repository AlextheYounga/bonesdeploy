# BonesDeploy ☠️

## Deploy a dozen modern, isolated web apps on a $5 Linux box, without ever touching the server. Docker not required.

<div style="margin:0 auto; display: block;">
  <img width="600" height="600" src="docs/images/bonesdeploy.png" alt="BonesDeploy" />
</div>

BonesDeploy is a feature-rich, yet very lightweight deployment framework for developers and vibe-coders who want to run self-hosted sites, with an emphasis on tried and true, old-school security principles. Most modern deployment systems just wrap everything in Docker. Docker is incredible, one of the best technologies ever. But I, and many others, are getting tired of running complex machinery through YAML.

> WARNING: BonesDeploy is still under active development, but is almost in a stable state. Expect sharp edges and perhaps some cool bugs.

## Why BonesDeploy Exists

Self-hosting should not require building your own miniature cloud platform.

Coolify is impressive software, and it serves developers who want a flexible, Docker-first platform capable of running almost anything. BonesDeploy makes a different bet: most web applications do not need that much machinery.

BonesDeploy is batteries included. It supports a deliberate set of modern web frameworks, makes the important decisions for you, and runs directly on the operating system wherever possible. There is less to configure, less to understand, and less sitting between your application and the machine you paid for.

Docker is remarkable technology. It is also frequently overkill for deploying a small web application. Native BonesDeploy sites avoid its daemon, container networking, volumes, port mappings, and additional security model. Compose deployments deliberately accept those tradeoffs when a project needs a container-defined stack.

Containers still have their place. Native builds run locally in a constrained Docker container, produce a complete release artifact, and then disappear. Production servers receive and activate artifacts; they never build native application source.

The application itself runs as an ordinary Linux service. Every site gets its own user, processes, permissions, and resource limits. Systemd, AppArmor, seccomp, cgroups, and the Unix permission model do the work they were designed to do.

The result is not a general-purpose platform for every imaginable workload. It is a complete deployment system for the kind of web applications most developers actually run: automatic server setup, HTTPS, encrypted secrets, isolated builds, atomic releases, rollbacks, diagnostics, and strong defaults.

All without turning a $5 Linux box into a tiny Kubernetes tribute act.

BonesDeploy deploys project releases to a remote Linux server over SSH. It scaffolds ordinary project-local deployment and infrastructure files, resolves one immutable Git revision for each deployment, and runs the release lifecycle remotely without turning a configuration repository into the control plane.

No platform.
No control plane.
No required Docker setup.
No pretending your VPS is a tiny Kubernetes cluster.

It gives you versioned releases, rollback, shared runtime state, service restarts, and per-site Linux isolation using the tools already on the box.

**It's also AI agent friendly, with dedicated commands to help your agent understand how to setup and manage your server without ever leaving your machine.**

BonesDeploy builds two binaries:

- **`bonesdeploy`** — the local CLI
- **`bonesremote`** — the remote release runner

The workspace also includes **`bonesinfra`**, a native Rust provisioning
library. `bonesdeploy` calls it directly; BonesInfra builds and executes typed
RustInfra plans over SSH. Each initialized project receives inspectable managed
templates under `infra/templates/`, refreshed by `bonesdeploy update` and
rendered from those project-local copies.

See the [architecture guide](docs/ARCHITECTURE.md) and
[architecture diagrams](docs/architecture.html). Regenerate the diagrams with
`bash scripts/generate-architecture.sh` (requires [D2](https://d2lang.com/)).

Custom provisioning is temporarily unsupported. New projects do not receive
`infra/custom/`; updates stop with an explanation if an existing project still
has that directory, so its contents are never silently deleted or ignored.

## The Point

Deploying small apps should not require a platform team.

Most apps need a few boring things done correctly:

- put each release in its own directory
- keep uploads and runtime files outside the release
- restart the right service
- keep a few old releases around
- roll back without drama
- stop one site from casually reading another site's files

That is what BonesDeploy is for.

## Site Isolation

This is the part I care about.

Native BonesDeploy sites receive isolated services via systemd. Compose sites instead use a stable, site-scoped Compose project and the security settings declared by the project.

Each site can get its own:

- Linux user
- Linux group
- writable shared paths
- systemd runtime services
- nginx config
- AppArmor policy
- Seccomp configs

The deploy user deploys.
The runtime user runs the app.
Root provisions the machine.

That is the whole model.

## Why Not Just Docker?

Docker is useful. It gives you packaging, repeatability, and another layer of isolation.

But Docker is heavy, and slow, and you see this when you try running multiple Docker sites on a machine with less than 8GB of RAM.

Docker is also where a lot of people hide from Linux.

Instead of setting up users, groups, permissions, services, sockets, nginx, PHP-FPM, AppArmor, and runtime directories correctly, we stuff the app in a container and call it done.

Sometimes that is the right trade.

BonesDeploy takes the other trade.

It assumes the server is the deployment target, and then does the annoying work of centralizing the Linux setup per site.

You can use Docker Compose as an explicit runtime backend. Docker remains optional and is not the native deployment foundation.

## Runtime Backends

BonesDeploy can run applications directly on Linux or inside Docker. Native is
the default. Select the backend during initialization or set `runtime.backend`
in `infra/config.ron`:

```ron
Config(
    schema: 1,
    // ...
    deployment: (
        // ...
        runtime: (backend: docker),
    ),
)
```

Docker mode executes one conventional project-owned Compose file from each
immutable release. Compose owns Dockerfiles, images, services, health checks,
networks, and named volumes. BonesDeploy validates, pulls, and builds the
candidate stack locally for `linux/amd64`, tags each service image by site,
service, and image content, and includes those images plus a generated override
in the artifact. Production verifies the archive's tags and image identities
before activation and reconciles the
stable `bonesdeploy-<site>` project with `docker compose up --no-build --pull
never --wait`. Numbered BonesDeploy build and prepare scripts are native-only.

Set `runtime.compose_port` when host nginx should proxy to a loopback-published
Compose port. Managed ingress supports WebSocket upgrades and forwards the
external HTTP or HTTPS scheme. Without managed ingress, the stack owns ingress
and may publish ports directly. Both modes start the site target at boot.
`runtime.compose_wait_timeout` controls readiness waiting and defaults to 120
seconds.

Use Docker Engine 28.1 or later on the workstation to select `linux/amd64` when
an image contains multiple platforms. Upgrade BonesRemote before
uploading the new Compose artifacts. Older retained releases remain runnable,
but their legacy image tags are left alone during pruning. To apply updated
units and ingress configuration to an existing site, refresh the project
templates with `bonesdeploy update` and run `bonesdeploy site runtime`. Rerun
`bonesdeploy site tunnel start` for any active Quick Tunnel to refresh its
separate nginx route.

Compose mode uses the conventional rootful Docker daemon and is a
**reduced-guarantee mode**. The project Compose file is trusted privileged
input and may select images, users, mounts, capabilities, namespaces, networks,
and public ports outside the native security model. BonesDeploy does not add a
Docker socket mount. Named volumes survive deployments, rollback, and release
pruning; rollback restores the previous Compose definition but does not reverse
volume data or external side effects.

## Framework Packages

Framework packages define the application runtime and provide its build and
prepare scripts. Built-in and local packages use the same validated RON format.

| Template | Status     | Notes                              |
| -------- | ---------- | ---------------------------------- |
| Angular  | Working    | Static frontend (`dist/browser`)   |
| Laravel  | Working    | PHP / PHP-FPM setup                |
| Next.js  | Working    | Node runtime setup                 |
| Nuxt     | Working    | Nuxt runtime setup                 |
| Vue      | Working    | Static frontend setup              |
| SvelteKit| Working    | Node runtime setup                 |
| Django   | Not tested | Python / Gunicorn not tested yet   |
| Rails    | E2E coverage | Managed Ruby / Puma setup        |

Packages declare supported runtime capabilities; Rust retains control of
privileged operations, system paths, ordering, and deletion safety.

Rails production sites run on a mise-managed Ruby selected by the configured
exact `ruby_version` in `config.ron`. Site setup installs that Ruby and the
runtime libraries the framework definition declares; it does not install a
distribution Ruby or compile Ruby from source. The local build and the server
use the same managed Ruby version, so the Rails application must support it.

The local build installs the production bundle, compiles native gems, and
includes `vendor/bundle` in the release artifact. Remote prepare verifies that
packaged bundle and runs migrations; it does not download or compile gems. An
incompatible artifact fails before activation, leaving the current release
running.

Django production sites likewise run on a mise-managed Python selected by the
configured exact `python_version`. Site setup installs that Python and the
runtime libraries the framework definition declares; it does not install a
distribution Python or compile CPython from source.

The local build installs `requirements.txt` into the release dependency tree and
includes launchers that use the site's managed Python. Remote prepare validates
the packaged application, runs migrations, and collects static files; it does not
download or compile Python packages. An incompatible artifact fails before
activation, leaving the current release running.

Native Laravel sites also receive a per-site systemd queue worker by default.
It runs `php artisan queue:work` with bounded lifetime and explicit writable
Laravel storage paths, and is restarted with the application after activation.

## Install

Install the local CLI:

```sh
cargo install --locked --git https://github.com/AlextheYounga/bonesdeploy.git bonesdeploy
```

Install the remote runner on the server:

```sh
sudo cargo install --locked --root /usr/local --git https://github.com/AlextheYounga/bonesdeploy.git bonesremote --force
```

Remote host provisioning, including sudoers policy, is handled by `bonesinfra` during `bonesdeploy server setup`.

## Start a Project

From your project repo:

```sh
bonesdeploy init
```

Native deployments always build the configured committed revision locally with
Docker for `linux/amd64`, then upload the complete artifact. Compose deployments
perform their config, pull, and image-build steps locally and upload the release
tree and exact service images. There is no server-side application build or
pull fallback. Docker is a local build dependency for native builds and a
production runtime dependency only for Compose sites. BonesDeploy automatically
pulls its pinned native builder image at build time when it is not already
installed; `site setup` does not prepare the local builder.
Build tools such as Composer and compilers run in the local builder rather than
being installed as part of the standard server setup. The server still receives
the runtime and libraries needed to run the application.

For CI or AI agents, pick a runtime template and pass variables non-interactively:

```sh
bonesdeploy init --non-interactive --project-name atlas --host deploy.example.com \
  --template laravel --framework-var php_version=8.5
```

Interactive initialization uses the local `node --version` for the selected
framework, or asks for an exact version if Node is unavailable. For
non-interactive initialization, pass `--framework-var node_version=24.19.0`
to select a version explicitly; otherwise the framework default is used.
The selected version is saved in `infra/config.ron` for builds and provisioning.

See `bonesdeploy skill doc templates` for every template and its variables.
For Hono's Node.js starter, use `bonesdeploy init --template hono` and
follow the [Hono listener setup](crates/bonesdeploy/assets/skill/templates.md#hono).

This creates:

```text
.
├── .env                    # application environment and local sensitive inputs; do not commit
└── infra/                  # committed project infrastructure
    ├── config.ron           # committed framework, deployment, and public build configuration
    ├── deployment/          # committed build and prepare scripts
    ├── framework/           # framework package templates
    ├── templates/           # committed managed templates
    └── secrets/             # encrypted project secrets
```

The files are yours.
Edit them.
Commit them.
Read them when something breaks.

`bonesdeploy site runtime` calls the Rust BonesInfra library directly. The
framework definition and selected answers are stored in `infra/config.ron`. Edit and
commit project-local package templates when needed; use
`bonesdeploy update` to refresh the managed template snapshot.

For native proxy and PHP-FPM apps, declare required server libraries in the selected
variant's `install` list. For example, a Django app with PostgreSQL can add
`"libpq5"` to its `Apt(packages: [...])` declaration. The bundled Django and
Rails definitions declare no extra runtime libraries because the mise-managed
Python and Ruby builds bundle SQLite, YAML, and FFI. Add the libraries required
by native dependencies (such as database client libraries) before provisioning.

Django and Rails declare APT build packages in the definition's `build_packages`
field. Django's default declares none because its dependencies install without
compilation. Rails defaults to `build-essential` so native gems compile. An app
using PostgreSQL or MySQL adds `libpq-dev` or `default-libmysqlclient-dev`
(with `pkg-config` when its build needs it) to `build_packages` and declares the
matching runtime library in the variant's `Apt(packages: [...])`. Laravel uses
`build_packages` for general build tools and `build_php_extensions` for its
build-time PHP extensions; change the latter independently of the PHP
extensions in its runtime `Php` declaration. Other build scripts install their
own dependencies. BonesDeploy installs the declared `build_packages` before
build scripts run. The pinned `buildpack-deps:bookworm-curl` image provides the
base tools and network support.

The bundled defaults cover common application dependencies. Declare what your app uses:
- Laravel's default build and runtime extensions include `bcmath`, `curl`, `gd`,
  `intl`, `mbstring`, `mysql`, `sqlite3`, `xml`, and `zip`. Add other extensions
  such as `pgsql` to `build_php_extensions` and the runtime `Php` extensions.
  Existing projects keep their own `infra/config.ron` and must update it explicitly.
- `build-essential` when a Django dependency builds from source, plus database
  client headers as described above.
- `build-essential` and `python3` for Node packages that compile with `node-gyp`.
  The Hono template includes both by default.
- `git` for Composer dependencies installed from version control.

When Node 25 or later is selected, BonesDeploy also installs `libatomic1`
where that Node runtime is used: in the builder and, for native Node services,
on the server.
Node builds enable Corepack by default; set `build_corepack: false` in the
framework definition if the app and its build scripts use neither pnpm nor Yarn.

Native application services may make ordinary outbound DNS and HTTP(S)
connections over IPv4 and IPv6 regardless of whether their ingress listener is
a Unix socket or loopback TCP. Unix sockets remain supported. The per-site nginx
service keeps its narrower listener-driven address-family policy.

Nuxt SSR sites receive a writable `shared/content` directory. Configuration for
`@nuxt/content` should point its application-owned SQLite database there; see
`infra/deployment/build/README.md` for the verified upstream filename setting.
BonesDeploy does not create, seed, or migrate that database.

Every initialized project stores its framework definition and selected answers
in `infra/config.ron`; build inputs and deployment policy are stored there too.
Provisioning does not uninstall packages already present on a host.

To initialize from a package on disk, pass its directory:

```sh
bonesdeploy init --template ../my-framework-package
```

The package may contain `infra/framework/framework.ron` as its source definition,
framework-owned templates under `infra/framework/`, and scripts under
`infra/deployment/`. Package files cannot target other project paths.

Deployment scripts run in filename order:

```text
01_install_deps.sh
02_build.sh
03_migrate.sh
```

## Set Up the Server

Provision the reusable server baseline once per host:

```sh
bonesdeploy server setup --yes
```

The baseline includes etckeeper: `/etc` is tracked in a root-owned Git
repository with package defaults, and every successful provisioning run ends
with an etckeeper commit recording its `/etc` changes.

Then provision each project once, including its base, runtime, and doctor:

```sh
bonesdeploy site setup --yes
```

`site setup` runs exactly server readiness, site base provisioning, runtime,
and site doctor. It does not push Git or secrets, configure SSL, or
deploy a release.

For additional projects on an already prepared host, do not repeat server setup.
Initialize the project and run only its project-scoped setup:

```sh
bonesdeploy init
bonesdeploy site setup --yes
```

Do not run server setup concurrently from multiple projects. It mutates shared
host resources such as package indexes and security configuration.

This applies native RustInfra provisioning for framework services, per-site
nginx, AppArmor, systemd, and language runtimes. Server and runtime setup run
independent provisioning chains concurrently while keeping package installs,
service activation, and the final etckeeper record ordered. Shared privileged
templates come from `infra/templates/`; optional package templates come from
`infra/framework/templates/`.

Site setup and runtime provisioning do not install or start Cloudflare. To
explicitly expose a site through an accountless Quick Tunnel, run:

```sh
bonesdeploy site tunnel start
bonesdeploy site tunnel status
```

The tunnel uses a loopback-only nginx HTTP origin, which proxies to the site's
existing nginx Unix socket. Application processes are not exposed directly, and
Cloudflared is not part of the normal site target. The service is enabled after
explicit startup and restarts on failure or host reboot until removed with:

```sh
bonesdeploy site tunnel stop
```

The `trycloudflare.com` URL can change whenever Cloudflared restarts. Quick
Tunnels are for development and review, have no uptime SLA, limit concurrent
requests, and do not support Server-Sent Events. A deterministic per-site
loopback port is used; startup fails safely during nginx validation if that port
collides with another local listener.

After editing the complete remote environment, explicitly publish it before the
first deploy or whenever it changes:

```sh
bonesdeploy secrets push
```

Native sites connect to independently managed databases and caches. Compose
sites declare databases, caches, workers, networks, and volumes directly in the
project Compose file.

Add SSL after DNS points at the server:

```sh
bonesdeploy site ssl --domain app.example.com --email ops@example.com
```

SSL is separate on purpose. Get the site working first. Add certificates after
DNS is real. A real domain uses the existing public Nginx and Certbot path. If a
Quick Tunnel is running, remove it explicitly with `bonesdeploy site tunnel
stop` after the real domain is ready.

BonesDeploy reuses any valid certificate that already covers the domain,
including a Certbot lineage with a numeric suffix such as
`app.example.com-0001` when the canonical lineage is broken. A certificate is
usable only when its live certificate and private key are readable, belong
together, cover the domain, and are unexpired. An existing multi-domain
certificate is never rewritten just to serve one site. When the renewal file
has this site's exact webroot configuration, `site ssl` runs
`certbot renew --cert-name`, which renews only when due and keeps the stored SAN
set; otherwise renewal remains with Certbot's normal automated schedule. When
no usable certificate exists, BonesDeploy issues one with an explicit Certbot
lineage name and provisions TLS without removing the HTTP ACME challenge route.
The selected certificate/key pair is rechecked before the HTTPS router is
written.

## Deploy

Verify the configured deployment branch builds locally without contacting the server:

```sh
bonesdeploy build
```

Deploy:

```sh
bonesdeploy deploy
```

Rollback:

```sh
bonesdeploy rollback
```

Inspect releases, including a release that is currently building:

```sh
bonesdeploy site releases
```

Cancel a named building or interrupted release and clean its temporary build state:

```sh
bonesdeploy site releases kill 20260715_225306
```

Check the setup:

```sh
bonesdeploy doctor
```

Check only the local site side:

```sh
bonesdeploy site doctor --local
```

`doctor` reports green healthy checks, yellow pending operational work, and red
failures that need attention. `site doctor` and every site-scoped command
concern only the site you run them from: one site's state can never fail
another site's doctor, and no remediation asks you to act as root on the
server. Site setup and deployment do not require a first Git push. For agents
and scripts, use the stable machine-readable next-step guide:

```sh
bonesdeploy skill next --format json
```

Inspect every project-specific remote artifact and managed systemd service
declared by the managed framework manifest, the configured services, and the SSL
strategy without changing the server:

```sh
bonesdeploy site manifest
bonesdeploy site manifest --format json
```

The text manifest presents paths as a tree with colored status markers. JSON
retains complete present, missing, and wrong-kind details plus active and
enabled state for project-managed services. JSON is intended for automation;
neither format prints file contents or secrets.

Remove the remote resources declared by that manifest:

```sh
bonesdeploy site delete
bonesdeploy site delete --yes
```

Deletion is irreversible. Without `--yes`, you must type the configured project
name exactly. It preserves local source, Git configuration, secrets, BonesInfra
caches, and shared host resources. The command removes the site's BonesRemote
registration after teardown succeeds and can be rerun when resources or the
registration are already absent.

When HTTPS is configured, deletion removes the certificate lineage as a whole
with Certbot only after ingress is torn down. A lineage is removed only when it
is intact and matches its certificate and key, covers exactly the site domain,
has an exact webroot renewal configuration, is not referenced by remaining
Nginx configuration or another renewal entry, and is not aliased by another live
lineage. Shared or multi-domain certificates, manually managed lineages, aliases,
and broken, ambiguous, or inconclusive cases are preserved; BonesDeploy never
unlinks individual Certbot files or guesses ownership from a directory name.

Scheduled backups are retained: deletion removes the cron entry, but preserves
the Borg repository. Before removing registration, it retains the key as the
root-only `/root/.config/bonesremote/sites/.<site>.borg-passphrase` file. A
different previously retained key is never overwritten. Removing retained backups
and keys is a separate, explicit administrative action.

Embedded documentation for AI agents lives under the `skill` command:

```sh
bonesdeploy skill                    # orientation doc
bonesdeploy skill list               # names of every embedded doc
bonesdeploy skill doc workflows      # end-to-end flows
bonesdeploy skill doc methodology    # permission model and doctrine
```

Update the workstation CLI, the remote runner, and the project's managed
templates:

```sh
bonesdeploy update
```

`update` resolves the latest published GitHub release and validates that its
`v<version>` tag matches both package manifests. It then:

- installs the matching `bonesdeploy` from crates.io when your workstation CLI is
  older than that release;
- downloads the matching static `x86_64` `bonesremote` binary to the server when
  the installed runner is older than that release;
- refreshes the managed shared template snapshot under `infra/templates/`.

The `infra/` refresh is local-only. Review the resulting changes and commit them
in Git like any other project change. `update` does not apply local or remote
patches, and it does not otherwise mutate the server: remote changes reach a
server through `bonesdeploy site setup` and `bonesdeploy site runtime`, not
through `update`. ARM hosts fail clearly because release binaries currently
support only `x86_64` Debian/Ubuntu.

## Rebuild a Site

Reapply a site's remote runtime in place after upgrading BonesDeploy or editing
`infra/` templates:

```sh
bonesdeploy site rebuild
bonesdeploy site rebuild --yes
```

Use it instead of deleting and recreating a site when the tooling or its
templates changed but the application data did not. It does not deploy a new
application release; build and activate releases with `bonesdeploy deploy`.

The rebuild preserves `shared/`, databases, Docker named volumes, TLS
certificates, Borg backups and their passphrase, and the currently active
release. It converges the server configuration in place rather than staging a
parallel site.

Phases:

1. Preflight, with no downtime: local project checks, a site-scoped remote
   doctor (snapshot synchronization plus site and host-baseline checks, scoped
   so other sites on the server cannot fail it), a warning for uncommitted Git
   changes, a best-effort remote BonesRemote version check, and a read-only
   manifest inspection captured as the before state. The command asks for
   confirmation unless `--yes` is supplied.
2. Prepare, with the site still serving: site base provisioning reapplies
   users, directories, the placeholder release, the backup schedule, and
   etckeeper state.
3. Switch, inside a short maintenance window: the site deployment lock is held
   while the runtime, systemd units, nginx configuration, and services are
   reapplied through the existing idempotent path. A release deploy cannot start
   while this lock is held.
4. Verify, before any cleanup: site doctor and a second manifest inspection fail
   loudly when an artifact or service that was healthy before the switch is now
   missing, and the error tells you to rerun the command.
5. Cleanup: project-derived systemd units, requirement links, and files inside
   the site's managed configuration paths that the current declarations no
   longer contain are listed and removed through a revalidated deletion plan.
   Shared data, backups, TLS material, Docker volumes, and the current release
   are never touched.

Failure contract: a failure before the switch leaves the old site serving. Once
the switch begins, the previous runtime generation is replaced and is not
restored automatically; rerunning `bonesdeploy site rebuild` converges forward
from any point. After success the previous generation is gone, so this command
is not a rollback mechanism. Use `bonesdeploy rollback` for application
releases.

A site with an application service runs the switch behind maintenance mode, so
visitors see the maintenance page instead of a gateway error. A site whose
installed nginx configuration predates maintenance mode gets its ingress
upgraded and the page armed under the deployment lock before the switch, so the
first rebuild after an upgrade is guarded too. A static site has no application
to hide and runs the switch without it.

## Site Maintenance Mode

Serve a maintenance page to every visitor without changing the site:

```sh
bonesdeploy site maintenance on
bonesdeploy site maintenance off
bonesdeploy site maintenance status
```

The page is served by the site's own nginx process, not the shared host router,
so a broken maintenance page cannot affect other sites on the server. Turning
maintenance mode on or off only creates or removes
`/srv/conf/<site>/maintenance/enabled`; the rendered nginx configuration checks
that marker on every request, so no service reload or restart is involved. The
ACME challenge location keeps working, so certificates can still renew.

While maintenance mode is on, the site returns `503` with a `Retry-After`
header and the page at `/srv/conf/<site>/maintenance/index.html`. The
application keeps running underneath; `off` immediately serves it again.
Sites whose nginx configuration predates maintenance mode are upgraded in the
same pass: `on` deploys the current ingress configuration, restarts the site's
nginx process, and arms the page. Compose stacks that own their own ingress (no
`runtime.compose_port`) cannot use maintenance mode.

`bonesdeploy site rebuild` turns maintenance mode on for the switch and back
off after the runtime is applied, leaving a site that was already in
maintenance alone.

## Export Shared Data

Download the configured site's complete remote `shared/` directory as a ZIP:

```sh
bonesdeploy site export
bonesdeploy site export --output ./exports
bonesdeploy site export --output ./atlas-shared.zip
```

Without `--output`, or when it names an existing directory, the archive is
written as `<site>-shared-<YYYYMMDD_HHMMSS>.zip` using UTC. An otherwise
nonexistent path is treated as the archive filename. Existing files are never
overwritten, and the local archive is created with mode `0600`.

The archive has a top-level `shared/` directory and includes hidden files such
as `shared/.env`. Treat it as sensitive. This is a live, best-effort export: it
does not stop the application, so files changed during transfer are not a
point-in-time snapshot. It uses the configured root SSH connection directly and
is separate from scheduled Borg backups.

## Import Shared Data

Replace the configured site's remote `shared/` directory from an
export-compatible ZIP archive:

```sh
bonesdeploy site import ./atlas-shared.zip
bonesdeploy site import ./atlas-shared.zip --yes
```

Without `--yes`, you must type the configured project name exactly. Import is a
replacement, not a merge: every remote shared entry absent from the archive is
removed. The archive must contain only entries rooted beneath one top-level
`shared/` directory. An archive made from a manually synchronized site directory
is accepted when it has that layout, for example by running
`zip -r -y atlas-shared.zip shared` from the directory containing `shared/`.

The archive's `shared/.env` is ignored. The existing protected remote `.env` is
carried into the replacement, and `bonesdeploy secrets push` remains its only
writer. Import stages and validates the complete ZIP while the site remains
available, then briefly stops the site target for an atomic directory exchange.
Services are restarted and verified before the previous directory is deleted. If
restart fails, BonesDeploy restores and restarts the previous directory. A later
import or secrets push recovers an interrupted cutover before changing shared
state.

The server must simultaneously hold the current shared tree, the uploaded ZIP,
the expanded replacement, and a 512 MiB safety reserve. Imported files are
re-owned by the site's runtime identity with restrictive permissions. Absolute
or traversing paths, unsafe symlinks, duplicate/conflicting paths, special files,
and excessive archives are rejected before cutover. Treat every import archive
as sensitive even though its `.env` is not installed.

Application state is restored opaquely. For Laravel this includes file sessions,
caches, compiled views, logs, and uploads under `shared/`; database or Redis state
is not coordinated. Check application consistency after import. Run commands
such as `php artisan optimize:clear` manually only when appropriate for that
application and archive.

## Scheduled Backups

Projects initialized by BonesDeploy get one encrypted Borg repository per site
at `/var/lib/bonesdeploy/backups/<site>.borg`. A root-only cron entry runs
nightly by default (configurable with `backup.schedule` in `infra/config.ron`, a five-field
crontab expression) and archives the site's `shared/` directory, then prunes
archives older than the retention window (`backup.retention_days`, 30
days by default).

- The Borg passphrase is generated during `bonesdeploy init` and stored in the
  gitignored `.env` as `BONES_BORG_PASSPHRASE`; it is provisioned to the server
  as a root-only file (`0600`) and never appears in logs or command lines.
- Archives are named `<site>_<YYYYMMDD_HHMMSS>` (UTC) and contain only
  `shared/`. Releases are reproducible from Git; application runtime secrets
  live in `shared/.env`, which is included.
- Output and failures are visible in journald:
  `journalctl -t bonesdeploy-backup`.
- There is no manual backup command. Restores use ordinary Borg tooling as root,
  for example `borg list /var/lib/bonesdeploy/backups/<site>.borg` followed by
  `borg extract`.
- Backups live on the deployment server. Copying the repository off-site is
  your responsibility; automated replication is not included.

## Config

`bonesdeploy init` creates committed, non-secret project configuration in
`infra/config.ron`:

```ron
Config(
    schema: 1,
    framework: (
        schema: 1,
        id: "custom",
        name: "Custom",
        settings: {"node_version": String("24.19.0")},
        variants: [(web_root: "public", web: Static)],
    ),
    deployment: (
        app: (project_name: "myproject", ssh_user: "root", port: "22",
              branch: "main", releases_keep: 5),
        runtime: (backend: native, compose_wait_timeout: 120),
        build: (timeout_seconds: 300, env: {
            "PUBLIC_API_URL": "https://api.example.com",
        }),
        backup: (schedule: "0 0 * * *", retention_days: 30),
    ),
)
```

Framework packages that manage file permissions write them under
`framework.permissions` in the same RON configuration:

```ron
permissions: [
    Directory(path: "*", mode: 750, recursive: false),
    Directory(path: "storage", mode: 770, recursive: true),
]
```

Projects must use the `infra/config.ron` format with a top-level `Config(...)`
value. Legacy configuration files are not read; convert settings to the new
framework/deployment structure. Keep `.env` for application values and local
host/domain/email/Borg settings.

The gitignored `.env` remains the application's local environment and stores
only sensitive or environment-specific BonesDeploy values:

```dotenv
BONES_HOST=deploy.example.com
BONES_DOMAIN=app.example.com
BONES_EMAIL=ops@example.com
BONES_BORG_PASSPHRASE=<generated>
```

Application-owned content, including comments and config-like unprefixed names
such as `HOST`, is preserved by `init`. Other `BONES_*` names are rejected;
public settings and build inputs belong in `infra/config.ron`.
Runtime secrets are edited through `bonesdeploy secrets edit`, stored encrypted
at `infra/secrets/.env.gpg`, and explicitly sent as the complete protected
remote `shared/.env` with `bonesdeploy secrets push`. The push atomically
replaces the remote file through the same site mutation lock used by shared
imports; it does not read, merge, or upload the local root
`.env`. `bonesdeploy deploy` pushes environment values only as a fallback: when
the remote `shared/.env` is missing, it runs the same secrets push before
deploying. The committed `config.ron` is also the remote control-plane
snapshot: the committed configuration is synchronized to
`/srv/conf/<site>/config.ron` before deploy and before remote-only commands, and
`bonesremote` parses it directly. Only the committed configuration is sent, so
machine-local `.env` values never leave the workstation; the encrypted file
contains only values the application needs at runtime.

## Project Structure

```text
infra/deployment/
├── build/
│   └── 01_*.sh      # build scripts (run sequentially in local Docker)
└── prepare/
    └── 01_*.sh      # prepare scripts (run as the site user before activation)
```

Deployments are explicit: `bonesdeploy deploy` does not push application
changes, synchronize a second repository, or trigger from Git hooks.

Routine deployment SSH connects as the `deploy` deploy identity, not root, for
config sync and artifact upload. That session may invoke only direct
configuration-sync and deployment BonesRemote commands through non-interactive
sudo. The remote `shared/.env` existence check and the missing-secrets fallback
push use a separate connection as the configured `ssh_user` (`root` by default);
the deploy identity's sudoers allowlist permits only `config sync` and `deploy`,
so `shared install-environment` cannot run as `deploy`. Anchored sudoers argument
rules deny other BonesRemote subcommands and extra or trailing arguments; they
require sudo 1.9.10 or newer. The lifecycle retains the existing root-owned
state, lock, and release boundaries; prepare scripts run as the site runtime
user. Hosts provisioned with the former `git` or `bonesdeploy` deploy identity
must be reprovisioned; BonesDeploy does not migrate those accounts or fall back
to them.

Build scripts in `infra/deployment/build/` must be numbered (for example `01_install_deps.sh`, `02_build.sh`) and run in order. `bonesdeploy` resolves the configured branch to its exact committed Git revision, exports that tree, and runs the native build contract in a local Docker container using the pinned `linux/amd64` builder image. Each local Docker build operation is capped at 300 seconds by default; a configured timeout of `0` disables that per-operation limit. The local cache, installed dependency trees, and build output are disposable. BonesDeploy packages the complete post-build tree as a `tar.gz` artifact and streams it over SSH. Prepare scripts in `infra/deployment/prepare/` still run in order on the host as the site runtime user after shared paths are wired and before activation. BonesRemote streams the shared functions into each prepare shell before the prepare script.

Build scripts can set runtime options such as `NODE_OPTIONS=--max-old-space-size=<MiB>` when a project needs a V8 heap limit. Node does not provide a general CPU-percentage limit; `UV_THREADPOOL_SIZE` only changes libuv's file-system, crypto, DNS, and zlib worker pool.

BonesDeploy exposes fixed public contract metadata and safe derived `BONES_*` values to the build container (for example, `BONES_RUNTIME_IS_STATIC` and `BONES_RUNTIME_TEMPLATE`). The build does not inherit ambient host variables or receive the root `.env`, decrypted production environment, backup credentials, SSH agent, credential stores, host home, or Docker socket. Runtime permissions, shared paths, service identities, server connection details, and DNS/SSL configuration are excluded. Use `deployment.build.env` in `infra/config.ron` for public build configuration; use remote `shared/.env` for runtime secrets. The exported source tree excludes the root `.env` and `infra/config.ron`; build scripts receive configuration only through the environment contract.

The runtime application user remains a separate home-less, non-login account. Production provisioning creates no native build user, build cache, image store, or local-container state.

Each deployment resolves its configured local branch to one full Git SHA, then
uses that immutable revision for source, deployment scripts, infrastructure,
and build-safe scalar inputs throughout the release lifecycle. The server
receives the resulting artifact without resolving a source branch, maintaining
an application repository, or requiring a first push. It verifies the artifact's
compressed length and SHA-256, then safely extracts only bounded relative files,
directories, and relative symlinks. Runtime plaintext secrets and decryption
keys are never included in build inputs; the local artifact excludes the root
`.env`.

After verified extraction, BonesRemote uses the same promotion, shared-path
wiring, prepare, sealing, activation, service restart, pruning, and rollback
behavior for every native deployment. Django artifacts retain their locally
installed dependency tree and release launchers; remote prepare performs
validation, migrations, and static-file collection. Rails artifacts retain
their locally installed production bundle; remote prepare checks that bundle
and runs migrations. Neither prepare path downloads or compiles application
dependencies.

Artifact receipt enforces a 64 KiB manifest, a 2 GiB compressed payload, at most
100,000 archive entries, 4 KiB paths and symlink targets, and a 4 GiB expanded
file-size budget. Compose inventories allow at most 128 services/images.

Previous-installation migration, registry-backed image transfer, private build
or registry credentials, artifact signing, SBOMs, and resumable upload are
deliberately deferred. The current contract transfers complete artifacts over
SSH and does not claim cryptographic build provenance beyond the verified
manifest and payload digest.

Production hosts are supported only on Debian 12 or newer and Ubuntu 24.04 or
newer, on `x86_64`. Older releases and other distributions fail clearly. This is
a breaking contract: BonesDeploy provides no fallback or migration guarantee for
previous server-side native build installations.

## Good Fit

BonesDeploy is for:

- one-server apps
- VPS deployments
- small production apps
- side projects that grew up
- Raspberry Pis and old servers
- developers who want to understand their deploys
- developers who want Linux isolation without making Docker mandatory

## Bad Fit

BonesDeploy is not trying to be:

- Kubernetes
- Heroku
- Nomad
- a PaaS
- a dashboard
- a managed database service
- a multi-node orchestration layer

Use those when you need those.

## Coverage

Install:

```sh
cargo install cargo-llvm-cov
```

Run:

```sh
cargo cov
```

LCOV:

```sh
cargo cov-lcov
```

HTML:

```sh
cargo cov-html
```

Reports go here:

```text
target/coverage/
```

## License

MIT
