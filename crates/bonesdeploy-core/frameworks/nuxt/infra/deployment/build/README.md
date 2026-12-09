# Build Scripts

Scripts in this directory run inside a disposable local Docker container for
the committed revision.

## Environment

- Working directory: `/workspace/source`
- No access to the root `.env`, runtime secrets, `shared/`, `releases/`, the
  database, host services, Docker socket, host home, or credentials.
- Public values in `deployment.build.env` in `infra/config.ron` are explicit build inputs.

## Contract

- Scripts run in lexical order by filename.
- Non-zero exit code fails the deploy.
- Your job: produce the deployable app layout inside `/workspace/source`.
- Install dependencies and compile the complete runtime output here. Remove
  build-only caches and dependency trees when the selected runtime does not need
  them.
- BonesRemote verifies and receives the artifact, then promotes this output into
  a sealed release.

## Adding Scripts

Name them with a numbered prefix so the order is clear:

```text
01_install_deps.sh
02_build_assets.sh
```

No secrets or runtime state. `deployment.build.env` is public build configuration only.

## Nuxt Content database

Nuxt Content v3 keeps its build-time cache at `.data/content/contents.sqlite` and
defaults the runtime SQLite database to `./contents.sqlite` relative to the app
working directory. Build-time processing uses the separate cache; the configured
runtime database is first opened by the running app. A BonesDeploy release is
read-only, so point the runtime database at the writable `shared/content`
directory in `nuxt.config.ts`:

```ts
export default defineNuxtConfig({
  content: {
    database: {
      type: 'sqlite',
      filename: '../../shared/content/contents.sqlite',
    },
  },
})
```

The relative path is resolved from the release root below `current/` at runtime.
Nuxt Content creates or restores its tables there on first query; BonesDeploy
does not create, seed, or migrate this application-owned database.

The bundled Nuxt definition declares `shared: [(path: "content")]`, a
`{shared}/content` service writable path, and the `NodeNativeAddons` capability.
Projects initialized from an older definition must add those declarations to
their installed framework definition in `infra/config.ron` before using this
path. `bonesdeploy update` refreshes managed templates but not the project-owned
framework definition. After editing the definition, run `bonesdeploy update`
then `bonesdeploy site runtime` to apply the refreshed templates and runtime.
