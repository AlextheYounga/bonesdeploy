# BonesDeploy framework templates

Eight templates ship in the binary. Each one provisions the matching native
runtime, such as a static nginx site or an isolated application service and
language runtime. You pick one at `init` time.

## Picking a template

Interactive:

```
bonesdeploy init
```

You'll get a menu. Pick one.

Non-interactive (agents, CI):

```
bonesdeploy init --non-interactive --project-name atlas --host deploy.example.com \
  --template laravel --framework-var php_version=8.5
```

`--template none` or omitting the flag means "build from scratch" — no
runtime is provisioned; you wire your own. Most projects pick a template.

## The templates

### angular

Angular browser application. Static export from `dist/browser`. No framework
vars. This template supports a single application using the current
`@angular/build:application` builder; it does not run Angular SSR.

```
bonesdeploy init --non-interactive --project-name atlas --host deploy.example.com \
  --template angular
```

### laravel

PHP + PHP-FPM. Provisions a Laravel `queue:work` systemd service that consumes
the application's configured queue.

| Key | Type | Choices | Default |
|-----|------|---------|---------|
| `php_version` | choice | 8.2, 8.3, 8.4, 8.5 | 8.5 |

```
bonesdeploy init --non-interactive --project-name atlas --host deploy.example.com \
  --template laravel --framework-var php_version=8.5
```


### django

Python + Gunicorn.

| Key | Type | Choices | Default |
|-----|------|---------|---------|
| `wsgi_module` | text | — | `config.wsgi:application` |

```
bonesdeploy init --non-interactive --project-name atlas --host deploy.example.com \
  --template django --framework-var wsgi_module=project.wsgi:application
```

### hono

Hono's Node.js starter, behind nginx. Run `bonesdeploy init --template hono`
in the app repository. Commit a `package-lock.json`, `pnpm-lock.yaml`, or
`yarn.lock` and keep the starter's `build` script that emits `dist/index.js`.

In `src/index.ts`, pass the deployment host and port to `@hono/node-server`:

```ts
serve({
  fetch: app.fetch,
  hostname: process.env.HOST ?? '127.0.0.1',
  port: Number(process.env.PORT ?? '3000'),
})
```

The template defaults to loopback port `3200`. If it's already in use,
set a free port in `framework.defaults.values["internal_port"]` in
`infra/config.ron` before provisioning the site.

### next

Next.js. Static export or Node server.

| Key | Type | Choices | Default |
|-----|------|---------|---------|
| `is_static` | bool | — | true |

```
bonesdeploy init --non-interactive --project-name atlas --host deploy.example.com \
  --template next --framework-var is_static=false
```

Static Next serves from `out/`. Server Next runs the standalone server on
an internal port behind nginx.

### nuxt

Nuxt. Static or Node server.

| Key | Type | Choices | Default |
|-----|------|---------|---------|
| `is_static` | bool | — | true |

```
bonesdeploy init --non-interactive --project-name atlas --host deploy.example.com \
  --template nuxt --framework-var is_static=false
```

### rails

Ruby + Puma.

| Key | Type | Choices | Default |
|-----|------|---------|---------|
| `rails_env` | text | — | `production` |

```
bonesdeploy init --non-interactive --project-name atlas --host deploy.example.com \
  --template rails --framework-var rails_env=production
```

### sveltekit

SvelteKit. Node server. No framework vars.

```
bonesdeploy init --non-interactive --project-name atlas --host deploy.example.com \
  --template sveltekit
```

### vue

Vue. Static export. No framework vars.

```
bonesdeploy init --non-interactive --project-name atlas --host deploy.example.com \
  --template vue
```

## Validation

`--framework-var` answers are validated against the template's schema before
they reach `bones.toml`. Unknown keys, wrong types, and out-of-range choices
are rejected. You can't typo `php_verison` and ship a broken config.
