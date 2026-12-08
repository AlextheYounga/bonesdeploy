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
- The current `@angular/build:application` builder must produce
  `dist/browser/index.html` when invoked with `--output-path dist`.
- Install dependencies and compile the complete browser artifact here. Remove
  build-only caches and dependency trees, but preserve `dist/browser`.
- BonesRemote verifies and receives the artifact, then promotes this output into
  a sealed release.

## Adding Scripts

Name them with a numbered prefix so the order is clear:

```text
01_install_deps.sh
02_build_assets.sh
```

No secrets or runtime state. `deployment.build.env` is public build configuration only.
