use std::path::Path;

use bonesdeploy_core::paths;
use rustinfra::api::{Command as InfraCommand, StringCommand};
use rustinfra::connectors::Connector;
use rustinfra::facts::server::{Command as CommandFact, Which};
use rustinfra::facts::{FactExecutor, FactOptions};
use rustinfra::operations::{StatefulOperation, StatefulOperationFuture};

use super::{BoxError, SslLineage, certificate_key_pair_check, existing_lineages, renewal_configuration_is_managed};
use crate::shell_quote;

/// Removes whole Certbot lineages only when they are positively identified as
/// exclusive BonesDeploy site certificates.
#[derive(Clone, Debug)]
pub(crate) struct DeleteLineagesInput {
    pub(crate) domain: String,
    pub(crate) webroot: String,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct DeleteLineages;

impl StatefulOperation for DeleteLineages {
    type Input = DeleteLineagesInput;

    fn name(&self) -> &'static str {
        "bonesinfra.delete_certificate_lineage"
    }

    fn is_idempotent(&self) -> bool {
        true
    }

    fn commands<'a>(
        &'a self,
        input: &'a Self::Input,
        connector: &'a dyn Connector,
        fact_options: &'a FactOptions,
    ) -> StatefulOperationFuture<'a> {
        Box::pin(async move {
            let facts = FactExecutor::new(connector, fact_options);
            let lineages = exclusively_owned_lineages(&facts, &input.domain, &input.webroot).await?;
            if lineages.is_empty() || !certbot_is_installed(&facts).await? {
                return Ok(Vec::new());
            }
            let mut commands = Vec::new();
            for lineage in lineages {
                let command =
                    format!("certbot delete --non-interactive --cert-name {}", shell_quote::quote(lineage.name())?,);
                commands.push(InfraCommand::Shell(StringCommand::new([command])));
            }
            Ok(commands)
        })
    }
}

async fn exclusively_owned_lineages(
    facts: &FactExecutor<'_>,
    domain: &str,
    webroot: &str,
) -> Result<Vec<SslLineage>, BoxError> {
    let mut owned = Vec::new();
    for name in existing_lineages(facts, domain).await? {
        let lineage = SslLineage::new(name);
        if !lineage_is_intact(facts, &lineage).await? {
            continue;
        }
        if certificate_dns_names(facts, &lineage).await? != Some(vec![domain.to_owned()]) {
            continue;
        }
        if !renewal_configuration_is_managed(facts, &lineage, domain, webroot).await? {
            continue;
        }
        if !lineage_is_unreferenced(facts, &lineage).await? {
            continue;
        }
        owned.push(lineage);
    }
    Ok(owned)
}

async fn lineage_is_intact(facts: &FactExecutor<'_>, lineage: &SslLineage) -> Result<bool, BoxError> {
    let command = format!(
        "{} && printf yes || printf no",
        certificate_key_pair_check(&lineage.certificate_path(), &lineage.key_path())?
    );
    Ok(facts.get(&CommandFact, &command).await?.is_some_and(|output| output.trim() == "yes"))
}

async fn certificate_dns_names(
    facts: &FactExecutor<'_>,
    lineage: &SslLineage,
) -> Result<Option<Vec<String>>, BoxError> {
    let command = format!(
        "openssl x509 -in {certificate} -noout -ext subjectAltName 2>/dev/null || true",
        certificate = shell_quote::quote(&lineage.certificate_path())?,
    );
    Ok(facts.get(&CommandFact, &command).await?.as_deref().and_then(parse_dns_sans))
}

fn parse_dns_sans(output: &str) -> Option<Vec<String>> {
    let values = output
        .lines()
        .filter(|line| !line.contains("Subject Alternative Name"))
        .flat_map(|line| line.split(','))
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| value.strip_prefix("DNS:"))
        .collect::<Option<Vec<_>>>()?;
    Some(values.into_iter().map(str::to_owned).collect())
}

/// Requires no remaining Nginx reference, no other renewal or live entry that
/// aliases this archive, and live links that resolve inside their own archive.
async fn lineage_is_unreferenced(facts: &FactExecutor<'_>, lineage: &SslLineage) -> Result<bool, BoxError> {
    let live = Path::new(paths::ETC_LETSENCRYPT_LIVE).join(lineage.name()).display().to_string();
    let archive = Path::new(paths::ETC_LETSENCRYPT_ARCHIVE).join(lineage.name()).display().to_string();
    let live_quoted = shell_quote::quote(&live)?;
    let archive_quoted = shell_quote::quote(&archive)?;
    let live_root = shell_quote::quote(paths::ETC_LETSENCRYPT_LIVE)?;
    let renewal_root = shell_quote::quote(paths::ETC_LETSENCRYPT_RENEWAL)?;
    let renewal_file = shell_quote::quote(
        &Path::new(paths::ETC_LETSENCRYPT_RENEWAL).join(format!("{}.conf", lineage.name())).display().to_string(),
    )?;

    let nginx = format!(
        "grep -R -q -F -e {live_quoted} -e {archive_quoted} /etc/nginx 2>/dev/null; \
         case $? in 0) printf referenced;; 1) printf clear;; *) printf unknown;; esac"
    );
    if !command_reports(facts, &nginx, "clear").await? {
        return Ok(false);
    }

    let renewals = format!(
        "matches=$(grep -R -l -F -e {live_quoted} -e {archive_quoted} {renewal_root} 2>/dev/null); \
         status=$?; if [ \"$status\" -gt 1 ]; then printf unknown; exit 0; fi; \
         if printf '%s\\n' \"$matches\" | grep -v -F -x {renewal_file} | grep -q .; \
         then printf referenced; else printf clear; fi"
    );
    if !command_reports(facts, &renewals, "clear").await? {
        return Ok(false);
    }

    let aliases = format!(
        "matches=$(grep -R -l -F -e {archive_quoted} {live_root} 2>/dev/null); status=$?; \
         if [ \"$status\" -gt 1 ]; then printf unknown; exit 0; fi; \
         own={live_quoted}/; \
         if printf '%s\\n' \"$matches\" | grep -v -F -e \"$own\" | grep -q .; \
         then printf referenced; else printf clear; fi"
    );
    if !command_reports(facts, &aliases, "clear").await? {
        return Ok(false);
    }

    let own_links = format!(
        "fullchain=$(readlink -f {certificate}) || {{ printf unsafe; exit 0; }}; \
         key=$(readlink -f {key}) || {{ printf unsafe; exit 0; }}; \
         case \"$fullchain\" in {archive}/*) ;; *) printf unsafe; exit 0;; esac; \
         case \"$key\" in {archive}/*) ;; *) printf unsafe; exit 0;; esac; \
         printf safe",
        certificate = shell_quote::quote(&lineage.certificate_path())?,
        key = shell_quote::quote(&lineage.key_path())?,
        archive = archive,
    );
    command_reports(facts, &own_links, "safe").await
}

async fn command_reports(facts: &FactExecutor<'_>, command: &str, expected: &str) -> Result<bool, BoxError> {
    Ok(facts.get(&CommandFact, &command.to_owned()).await?.is_some_and(|output| output.trim() == expected))
}

async fn certbot_is_installed(facts: &FactExecutor<'_>) -> Result<bool, BoxError> {
    Ok(facts.get(&Which, &"certbot".to_owned()).await?.is_some_and(|path| !path.is_empty()))
}
