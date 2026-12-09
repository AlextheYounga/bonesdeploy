# Site Maintenance Mode

## Idea

### Request

Add a maintenance mode for planned downtime such as `site rebuild`, so visitors
see a maintenance page instead of a gateway error while BonesDeploy reapplies a
site's runtime.

### Problem

The rebuild switch restarts application services. During that gap the host
router and the per-site nginx process are still up, but the application is not,
so visitors receive a raw `502`. BonesDeploy has a placeholder mechanism for a
first-time site, but no way to serve a deliberate maintenance page for an
existing site.

### Definitions

**Maintenance mode:** A site-scoped state in which the per-site nginx process
returns a maintenance page with `503` and `Retry-After` for every visitor while
the application keeps running underneath.

**Marker:** The empty file `/srv/conf/<site>/maintenance/enabled`. Its presence
means maintenance mode is on.

**Maintenance page:** The rendered `/srv/conf/<site>/maintenance/index.html`.

### Desired outcome

`bonesdeploy site maintenance on`, `off`, and `status` toggle and report the
mode. Toggling is a single file operation: the rendered nginx configuration
checks the marker on every request, so nothing reloads or restarts, and the
application is untouched. `bonesdeploy site rebuild` enables the mode for the
switch on sites with an application service and disables it once the runtime is
applied.

### Scope

This change includes:

- Marker, page, and directory path fields on `DeploymentPaths`.
- A page template and a maintenance check in every per-site nginx template
  (static, app, PHP-FPM, Compose managed ingress).
- AppArmor read access to the maintenance directory.
- `bonesinfra::provisioning::maintenance` enable/disable plans.
- A read-only `infra::maintenance_probe` that reports the marker and whether the
  installed configuration supports maintenance mode.
- `site maintenance on|off|status`, with confirmation on `on` and
  `--yes` support.
- Rebuild integration described above.
- Protection of the maintenance artifacts from obsolete-artifact cleanup.

Not included:

- A host-router-level mode. The host router is shared by every site on the
  server, so a broken change there would affect unrelated sites. A full stop of
  the site target (for example the shared-import cutover) can still briefly
  produce `502`.
- Catching unplanned `502` responses. A real outage must not masquerade as
  planned maintenance.
- Compose stacks that own their ingress (no `runtime.compose_port`); BonesDeploy
  does not control those.
- Operator-supplied page content. The page is rendered from a managed template
  so no user text is injected into served HTML.
- Automatic maintenance for static sites during rebuild; they have no
  application to hide.

### Behavior on existing sites

An existing site's nginx configuration does not contain the maintenance check
until the managed templates are refreshed and the runtime is reapplied.
Enabling maintenance mode on such a site upgrades its ingress in the same
provisioning pass: it deploys the current ingress files, restarts the per-site
nginx, renders the maintenance page, and creates the marker last, so the page
serves from the first request the upgraded ingress handles. Backend services
are untouched, so a rebuild switch that follows runs behind the armed page.

### Failure contract

Rebuild arms maintenance mode under the site deployment lock: for a
maintenance-capable site it enables the mode, and for a site whose ingress
predates maintenance mode it upgrades the ingress and enables it in one pass,
both before `apply_runtime`. If `apply_runtime` fails, the mode stays on so
visitors see the page rather than a gateway error, and the error names
`bonesdeploy site maintenance off`. If maintenance mode cannot be disabled after
a successful switch, the rebuild fails with that same explicit remediation.
