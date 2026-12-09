//! Certbot lineage discovery and the provisioning operations that depend on it.
//!
//! Certbot names a lineage after `--cert-name`, or after the first requested
//! domain. A later request for the same name may create a numeric suffix such
//! as `example.com-0001` when Certbot cannot reuse the canonical live
//! directory. BonesDeploy therefore resolves the actual usable lineage instead
//! of assuming `/etc/letsencrypt/live/<domain>` is the one serving TLS.

use std::collections::BTreeSet;
use std::error::Error;
use std::io;
use std::path::Path;

use bonesdeploy_core::config::validate_domain;
use bonesdeploy_core::paths;
use rustinfra::facts::FactExecutor;
use rustinfra::facts::files::{FindInFile, FindInFileInput};
use rustinfra::facts::server::Command as CommandFact;

use crate::shell_quote;

mod deletion;
mod router;
mod selection;

pub(crate) use deletion::{DeleteLineages, DeleteLineagesInput};
pub(crate) use router::{SslRouter, SslRouterInput};
pub use selection::SslSelection;
pub(crate) use selection::{RenewLineage, RenewLineageInput, resolve_ssl_selection};

type BoxError = Box<dyn Error + Send + Sync>;

/// One Certbot certificate lineage identified by its Certbot certificate name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SslLineage {
    name: String,
}

impl SslLineage {
    pub(crate) fn new(name: impl Into<String>) -> Self {
        Self { name: name.into() }
    }

    pub(crate) fn name(&self) -> &str {
        &self.name
    }

    pub(crate) fn certificate_path(&self) -> String {
        paths::ssl_certificate_path(&self.name)
    }

    pub(crate) fn key_path(&self) -> String {
        paths::ssl_certificate_key_path(&self.name)
    }
}

/// Returns a shell command that verifies one certificate/key pair for a domain.
///
/// The checks are deliberately separate commands: OpenSSL's `-checkend` can
/// succeed even when `-checkhost` reports a mismatch, so combining the two in
/// one `openssl x509` invocation is not sufficient. The private key must also
/// belong to the certificate.
///
/// # Errors
/// Returns an error for an invalid domain or a path that cannot be shell-quoted.
pub fn lineage_check_command(certificate: &str, key: &str, domain: &str) -> Result<String, BoxError> {
    validate_domain(domain)?;
    Ok(certificate_check_command(&shell_quote::quote(certificate)?, &shell_quote::quote(key)?, domain))
}

fn certificate_key_pair_command(certificate: &str, key: &str) -> String {
    format!(
        "cert_pub=\"$(openssl x509 -in {certificate} -noout -pubkey 2>/dev/null)\" && \
         key_pub=\"$(openssl pkey -in {key} -pubout 2>/dev/null)\" && \
         test -n \"$cert_pub\" && test \"$cert_pub\" = \"$key_pub\""
    )
}

pub(super) fn certificate_key_pair_check(certificate: &str, key: &str) -> Result<String, BoxError> {
    Ok(certificate_key_pair_command(&shell_quote::quote(certificate)?, &shell_quote::quote(key)?))
}

fn certificate_check_command(certificate: &str, key: &str, domain: &str) -> String {
    format!(
        "{} && openssl x509 -in {certificate} -noout -checkhost {domain} >/dev/null 2>&1 && \
         openssl x509 -in {certificate} -noout -checkend 0 >/dev/null 2>&1",
        certificate_key_pair_command(certificate, key)
    )
}

/// Returns a read-only shell probe that prints the first usable lineage for a
/// domain, preferring the canonical name over numeric suffixes.
///
/// A lineage is usable only when Certbot's live certificate and key are
/// readable, belong together, cover the domain, and have not expired. The
/// command always exits successfully; empty output means no usable lineage
/// exists.
///
/// # Errors
/// Returns an error when the domain is not a valid lower-case DNS name.
pub fn usable_lineage_command(domain: &str) -> Result<String, BoxError> {
    validate_domain(domain)?;
    let root = paths::ETC_LETSENCRYPT_LIVE;
    let check = certificate_check_command("\"$live/fullchain.pem\"", "\"$live/privkey.pem\"", domain);
    Ok(format!(
        "for live in {root}/{domain} {root}/{domain}-[0-9][0-9][0-9][0-9]; do \
         if {check}; then printf '%s\\n' \"$live\"; break; fi; done"
    ))
}

pub(super) async fn usable_lineage(facts: &FactExecutor<'_>, domain: &str) -> Result<Option<SslLineage>, BoxError> {
    let command = usable_lineage_command(domain)?;
    let output = facts.get(&CommandFact, &command).await?;
    Ok(output.and_then(|output| {
        output.lines().map(str::trim).find(|line| !line.is_empty()).and_then(lineage_name_from_path)
    }))
}

/// Resolves the usable lineage for manifest and readiness reporting.
pub(crate) async fn resolve_usable(facts: &FactExecutor<'_>, domain: &str) -> Result<Option<SslLineage>, BoxError> {
    usable_lineage(facts, domain).await
}

async fn top_level_names(facts: &FactExecutor<'_>, root: &str) -> Result<Vec<String>, BoxError> {
    let command =
        format!("find {} -mindepth 1 -maxdepth 1 -printf '%f\\n' 2>/dev/null || true", shell_quote::quote(root)?,);
    let output = facts.get(&CommandFact, &command).await?;
    Ok(output
        .into_iter()
        .flat_map(|output| {
            output.lines().map(str::trim).filter(|name| !name.is_empty()).map(str::to_owned).collect::<Vec<_>>()
        })
        .collect())
}

pub(super) async fn existing_lineages(facts: &FactExecutor<'_>, domain: &str) -> Result<Vec<String>, BoxError> {
    let mut names = top_level_names(facts, paths::ETC_LETSENCRYPT_LIVE)
        .await?
        .into_iter()
        .filter(|name| is_lineage_candidate(name, domain))
        .collect::<Vec<_>>();
    names.sort_by_key(|name| lineage_sort_key(name, domain));
    Ok(names)
}

/// Every name Certbot could consider occupied for this domain.
///
/// Live entries, renewal configuration names, and archive directories all
/// participate in Certbot naming. A renewal-only or archive-only entry must
/// still block allocation even though it has no usable live certificate.
async fn occupied_lineage_names(facts: &FactExecutor<'_>, domain: &str) -> Result<BTreeSet<String>, BoxError> {
    let mut names = BTreeSet::new();
    for name in top_level_names(facts, paths::ETC_LETSENCRYPT_LIVE).await? {
        if is_lineage_candidate(&name, domain) {
            names.insert(name);
        }
    }
    for name in top_level_names(facts, paths::ETC_LETSENCRYPT_ARCHIVE).await? {
        if is_lineage_candidate(&name, domain) {
            names.insert(name);
        }
    }
    for name in top_level_names(facts, paths::ETC_LETSENCRYPT_RENEWAL).await? {
        if let Some(name) = name.strip_suffix(".conf")
            && is_lineage_candidate(name, domain)
        {
            names.insert(name.to_owned());
        }
    }
    Ok(names)
}

fn is_lineage_candidate(name: &str, domain: &str) -> bool {
    name == domain || lineage_suffix(name, domain).is_some()
}

fn lineage_suffix(name: &str, domain: &str) -> Option<u32> {
    let suffix = name.strip_prefix(domain)?.strip_prefix('-')?;
    (suffix.len() == 4 && suffix.bytes().all(|byte| byte.is_ascii_digit())).then(|| suffix.parse().ok()).flatten()
}

fn lineage_sort_key(name: &str, domain: &str) -> (u8, u32) {
    if name == domain { (0, 0) } else { (1, lineage_suffix(name, domain).unwrap_or(u32::MAX)) }
}

fn lineage_name_from_path(path: &str) -> Option<SslLineage> {
    Path::new(path).file_name().and_then(|name| name.to_str()).map(SslLineage::new)
}

/// Chooses the next explicit Certbot lineage name for a domain.
///
/// The occupied set is expected to include live, archive, and renewal names so
/// a hidden renewal-only or archive-only entry still blocks reuse.
#[must_use]
pub fn allocate_lineage_name<'a>(occupied: impl IntoIterator<Item = &'a str>, domain: &str) -> Option<String> {
    let occupied = occupied.into_iter().collect::<BTreeSet<_>>();
    if !occupied.contains(domain) {
        return Some(domain.to_owned());
    }
    (1..=9999).find_map(|suffix| {
        let candidate = format!("{domain}-{suffix:04}");
        (!occupied.contains(candidate.as_str())).then_some(candidate)
    })
}

pub(super) async fn next_certificate_name(facts: &FactExecutor<'_>, domain: &str) -> Result<String, BoxError> {
    let occupied = occupied_lineage_names(facts, domain).await?;
    allocate_lineage_name(occupied.iter().map(String::as_str), domain)
        .ok_or_else(|| io::Error::other(format!("Could not allocate a new Certbot lineage name for {domain}")).into())
}

/// Whether the renewal configuration is exactly this site's webroot setup.
///
/// Deletion and renewal both require this positive shape rather than a loose
/// grep for the webroot path anywhere in the file.
pub(super) async fn renewal_configuration_is_managed(
    facts: &FactExecutor<'_>,
    lineage: &SslLineage,
    domain: &str,
    webroot: &str,
) -> Result<bool, BoxError> {
    let renewal = Path::new(paths::ETC_LETSENCRYPT_RENEWAL).join(format!("{}.conf", lineage.name()));
    let path = renewal.display().to_string();
    let checks = [
        "^[[:space:]]*authenticator[[:space:]]*=[[:space:]]*webroot[[:space:]]*$".to_owned(),
        format!(
            "^[[:space:]]*webroot_path[[:space:]]*=[[:space:]]*{}[[:space:]]*,?[[:space:]]*$",
            regex::escape(webroot)
        ),
        format!(
            "^[[:space:]]*{}[[:space:]]*=[[:space:]]*{}[[:space:]]*$",
            regex::escape(domain),
            regex::escape(webroot)
        ),
    ];
    for pattern in checks {
        let input = FindInFileInput { path: path.clone(), pattern, interpolate_variables: false, extended_regex: true };
        if !facts.get(&FindInFile, &input).await?.is_some_and(|matches| !matches.is_empty()) {
            return Ok(false);
        }
    }
    Ok(true)
}
