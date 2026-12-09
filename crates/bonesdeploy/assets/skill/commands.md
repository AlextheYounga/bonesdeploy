# BonesDeploy commands

Every command below is real. Every flag is real. If a flag is not here, it is
not real. Do not invent.

## init

`bonesdeploy init [--non-interactive] [--project-name <name>] [--branch <b>] [--remote <r>] [--host <h>] [--port <p>] [--template <t>] [--runtime-backend native|docker] [--framework-var <key=value>]...`

Initializes one project and writes the canonical `.env`. It does not provision
the server or site.

## setup

`bonesdeploy setup [--yes]`

Convenience command for a first project on a fresh host. It composes host-wide
`server setup --yes` followed by project-scoped `site setup --yes`. For an
additional project on a prepared host, run only `bonesdeploy site setup --yes`.

## doctor

`bonesdeploy doctor [--verbose]`

Runs both `server doctor` and `site doctor`, reports both results, and fails if
either check fails. Use scoped doctor commands for focused checks.

## server

`bonesdeploy server setup [--yes]`
`bonesdeploy server doctor [--verbose]`
`bonesdeploy server helpers [--yes]`

Server commands establish and inspect the reusable, once-per-host baseline:
packages, hardening, firewall, global deploy identity, BonesRemote, global
roots, and sudoers. They require Debian 12+ or Ubuntu 24.04+ on `x86_64`, do not
read site runtime or framework state, and must not run concurrently from
multiple projects.

## site

`bonesdeploy site setup [--yes]`
`bonesdeploy site delete [--yes]`
`bonesdeploy site doctor [--local] [--verbose]`
`bonesdeploy site status`
`bonesdeploy site tunnel start [--yes]`
`bonesdeploy site tunnel stop [--yes]`
`bonesdeploy site tunnel status`
`bonesdeploy site export [--output <path>]`
`bonesdeploy site import <archive> [--yes]`
`bonesdeploy site manifest [--format text|json]`
`bonesdeploy site releases [kill <release>]`
`bonesdeploy site runtime [--yes]`
`bonesdeploy site rebuild [--yes]`
`bonesdeploy site maintenance on [--yes]`
`bonesdeploy site maintenance off`
`bonesdeploy site maintenance status`
`bonesdeploy site ssl [--yes] [--domain <d>] [--email <e>]`

Site commands operate on one project. Run `site setup` once per project after
the server baseline is ready. It does not push Git or
secrets, configure SSL, or deploy a release. `site delete` permanently removes
the remote manifest inventory after exact project-name confirmation; it retains
local project files and blocks deployment until deletion finishes.
`site export` downloads the complete remote `shared/` directory as a private ZIP;
it includes `shared/.env` and is a live view rather than a consistent snapshot.
`site import` replaces non-environment shared data from an export-compatible ZIP,
preserves the current remote `.env`, briefly stops services for atomic cutover,
and rolls back the previous tree if service verification fails.
`site rebuild` reapplies the runtime in place after tool or `infra/` template
updates, holding the site deployment lock for the switch, verifying the site
before cleanup, and then removing project-derived leftovers the current manifest
no longer declares. It preserves shared data, databases, Docker volumes, TLS, and
backups, and it does not deploy an application release. A site with an
application service switches behind maintenance mode.
`site maintenance on|off|status` serves or stops serving the maintenance page
from the site's own nginx process. Toggling only creates or removes
`/srv/conf/<site>/maintenance/enabled`, so nothing reloads or restarts and the
application keeps running underneath. `on` upgrades an ingress that predates
this feature in the same pass; a custom runtime without managed nginx cannot
serve the page.
`site tunnel` explicitly manages an optional ephemeral Cloudflare preview. Site
setup and runtime do not install or start it.

## skill

`bonesdeploy skill` prints the orientation document.
`bonesdeploy skill next [--format text|json]` suggests the next prompt-free
command based on `uninitialized`, `server_missing`, `site_missing`,
`ssl_missing`, and `ready` states.
`bonesdeploy skill list` lists embedded documents.
`bonesdeploy skill doc <name>` prints one embedded document.

## deploy

`bonesdeploy deploy`

Builds the configured committed native revision locally in Docker, then sends
the artifact to BonesRemote for receipt, promote, wire, prepare, seal, activate,
restart, and prune. Compose remains a separate Docker Compose runtime pipeline.

## rollback

`bonesdeploy rollback`

Repoints `current` to the previous release and restarts the site target.

## secrets

`bonesdeploy secrets init`
`bonesdeploy secrets edit`
`bonesdeploy secrets push`

GPG-encrypted `.env` under `infra/secrets/`. `init` bootstraps. `edit`
decrypts, opens `$EDITOR`, re-encrypts on save. `push` atomically replaces
remote `shared/.env` with the decrypted complete environment. Runtime secrets
come from `shared/.env`; build-time public values come from
`deployment.build.env` in `infra/config.ron`.

## update

`bonesdeploy update [--skip-local] [--skip-remote]`

Updates the workstation CLI, the remote BonesRemote binary, and the local
managed project templates under `infra/templates/`. The template refresh is a
local Git change you review and commit. `update` applies no local or remote
patches; apply remote changes with `bonesdeploy site setup` or
`bonesdeploy site runtime`.

## version

`bonesdeploy version`

Prints the installed version.
