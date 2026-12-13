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

### node

Node.js application server, including Hono. No framework vars.

```
bonesdeploy init --non-interactive --project-name atlas --host deploy.example.com \
  --template node
```

Commit a supported Node lockfile and a `build` script that produces
`dist/index.js`. The server must listen on `PORT` at `127.0.0.1`. Edit the
framework definition in `infra/config.ron` and scripts in
`infra/deployment/build/` for a different entry point or build process.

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
