# BonesDeploy workflows

## First-time setup, the short path

```text
bonesdeploy init
bonesdeploy setup --yes
bonesdeploy site ssl --yes --domain app.example.com --email ops@example.com
bonesdeploy deploy
```

Root setup composes server setup and site setup. Site setup performs the
readiness check, site base, runtime, and doctor sequence. Use this convenience
path for the first project on a fresh host.

## First-time setup, the explicit path

```text
bonesdeploy init
bonesdeploy server setup --yes
bonesdeploy server doctor
bonesdeploy site setup --yes
bonesdeploy site ssl --yes --domain app.example.com --email ops@example.com
bonesdeploy deploy
```

Use the explicit path when diagnosing a host or provisioning multiple sites on
one server. Server setup is performed once per host; site setup is performed
once per project.

## Additional project on a prepared host

```text
bonesdeploy init
bonesdeploy site setup --yes
bonesdeploy deploy
```

Do not repeat `bonesdeploy server setup` for each project and do not run it
concurrently from multiple projects. The existing host baseline is shared;
every project still requires its own site setup.

## The daily deploy

```text
bonesdeploy deploy
```

For a Compose site, commit exactly one conventional base Compose file and at
most one conventional override. BonesDeploy performs Compose validation, image
pull, and image build locally for `linux/amd64`, then uploads the release tree
and exact service images. Production loads those images and starts with
`--no-build --pull never`, while still waiting for declared health checks.
`shared/.env` is available for interpolation but is not injected unless the
Compose file references it. Numbered BonesDeploy build and prepare scripts are
native-only.

For a native site, `bonesdeploy deploy` builds the committed revision locally in
Docker for `linux/amd64` and uploads one complete artifact. Production receives,
prepares, and activates that artifact; it never runs native application build
scripts. `deployment.build.env` in `infra/config.ron` contains public build inputs only. Runtime
secrets require `bonesdeploy secrets push` and never enter the build.

## Secrets, end to end

```text
bonesdeploy secrets init
bonesdeploy secrets edit
bonesdeploy secrets push
bonesdeploy deploy
```

`deployment.build.env` in `infra/config.ron` holds committed, public build-time values
(e.g. `NEXT_PUBLIC_API_URL=https://api.example.com`). Runtime secrets come from
`shared/.env` via `bonesdeploy secrets push`. The explicit push atomically
replaces the complete remote environment; it does not merge any `.env` files.
The root `.env`, ambient host variables, credentials, and `shared/.env` are not
build inputs. There is no migration or server-build fallback guarantee for
earlier installations. Registry transfer, private credentials, signing, SBOMs,
and resumable upload are also deferred. That's the contract.
## Recovery

Bad deploy:

```text
bonesdeploy rollback
```

Compose rollback reconciles the previous release's Compose definition under the
same `bonesdeploy-<site>` project. Named volumes remain in place, so rollback
does not reverse database migrations, volume contents, or external side effects.

Stuck build:

```text
bonesdeploy site releases
bonesdeploy site releases kill <stuck-release>
```

Wrong runtime:

```text
bonesdeploy site runtime --yes
```

Stale runtime after a tool or template update (keeps shared data, databases,
Docker volumes, TLS, and backups; does not deploy a release):

```text
bonesdeploy site rebuild --yes
```

Wrong SSL:

```text
bonesdeploy site ssl --yes --domain app.example.com --email ops@example.com
```

Temporary public preview:

```text
bonesdeploy site tunnel start --yes
bonesdeploy site tunnel status
bonesdeploy site tunnel stop --yes
```

Planned downtime for a site (visitors see a maintenance page, the app keeps
running underneath):

```text
bonesdeploy site maintenance on --yes
bonesdeploy site maintenance off
```

## Inspecting state

```text
bonesdeploy skill next
bonesdeploy server doctor
bonesdeploy site doctor
bonesdeploy site status
bonesdeploy site releases
```
