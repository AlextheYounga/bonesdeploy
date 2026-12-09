# Certbot Lineage Lifecycle

<!-- Fix: whole-lineage deletion and suffixed certificate reuse -->

## Idea

### Problem

`site delete` previously treated `/etc/letsencrypt/live/<domain>/fullchain.pem`
and `privkey.pem` as ordinary files and unlinked them individually. Certbot
lineages are directories of related `live`, `archive`, and `renewal` state, so
removing two symlinks left a broken lineage behind.

SSL provisioning also assumed that the canonical live directory was the one
serving TLS. Certbot may have created a verified suffix such as
`<domain>-0001` when the canonical name was already occupied or broken. The old
flow could then render a router pointing at the wrong lineage, or rewrite a
working multi-domain certificate for only one site.

### Policy

- A Certbot lineage is **usable** when its live `fullchain.pem` and `privkey.pem`
  are readable, the private key belongs to the certificate, and separate OpenSSL
  checks confirm the certificate covers the domain and has not expired.
  OpenSSL's `-checkend` can mask a `-checkhost` mismatch, so they are not
  combined in one invocation.
- Resolution prefers the canonical lineage named after the domain, then verified
  four-digit suffixes. Suffix presence alone is not proof; the certificate must
  verify.
- A usable lineage is reused and `certonly` is not invoked. This preserves shared
  or multi-domain certificates. If the renewal file is exactly this site's
  webroot configuration, `certbot renew --cert-name` is used, which renews only
  when due and keeps the stored SAN set. Other lineages rely on Certbot's normal
  automated renewal.
- The selected certificate/key pair is verified again immediately before the
  HTTPS router is written. Missing, mismatched, or erroring pairs abort before
  the live configuration is replaced.
- When no usable lineage exists, BonesDeploy requests an explicit
  `--cert-name`. It uses the canonical name when that name is absent from live,
  archive, and renewal state, otherwise the next free numeric suffix. It does
  not delete broken legacy state to reclaim a name.
- `site delete` removes a lineage as a whole with
  `certbot delete --cert-name`, after ingress has been torn down and Nginx has
  reloaded.
- Deletion ownership is positive, not guessed. The lineage must have readable,
  matching live certificate and key files, SANs exactly equal to the site
  domain, and a renewal configuration with `authenticator = webroot`, the exact
  site webroot path, and the exact domain webroot mapping. It must have no
  remaining Nginx reference, no other renewal configuration referencing its live
  or archive path, no other live entry aliasing its archive, and live links that
  resolve inside its own archive. Shared, multi-domain, manually managed,
  aliased, broken, and ambiguous lineages are retained. Any unavailable or
  inconclusive safety check retains the lineage.

## Plan

### Implementation

The shared `provisioning::ssl_lineage` module owns usability probing, selection,
router rendering for runtime reapply, and exclusive-lineage deletion. `site ssl`
resolves a selection before building its plan because RustInfra previews every
operation before executing any of them. The SSL plan then renders the existing
TLS router or an HTTP-only router for the challenge, renews a managed lineage
when due or issues with the selected explicit name, verifies the certificate/key
pair, and renders the final TLS router against the selected lineage. New names
consider live entries, archive directories, and renewal configuration names.

Runtime reapply uses the same resolver so a suffixed usable lineage keeps HTTPS
enabled. Readiness and manifest inspection use the same probe, so their SSL
state and reported paths match the router that is actually serving the site.

Deletion no longer declares individual Certbot files. It adds one lineage
removal operation after the ingress teardown and Nginx reload. That operation
re-reads remote facts, checks the exact renewal shape and reference/alias
safety, and emits `certbot delete` only for positively owned lineages, making
retries idempotent.

### Validation

Focused tests cover canonical and suffixed lineage selection, reuse without
issuance, explicit naming during issuance, managed renew-if-due behavior,
certificate/key pair verification against real OpenSSL-generated certificates,
certificate-aware router rendering, whole-lineage deletion, preservation of
shared and still-referenced lineages, and the absence of individual Certbot file
removals. The end-to-end suite is not run.
