use std::sync::{Arc, Mutex};

use bonesdeploy_core::paths;
use rustinfra::api::{Command as InfraCommand, StringCommand};
use rustinfra::connectors::Connector;
use rustinfra::facts::{FactExecutor, FactOptions};
use rustinfra::operations::{StatefulOperation, StatefulOperationFuture};

use super::{SslLineage, next_certificate_name, renewal_configuration_is_managed, usable_lineage};
use crate::{ProvisioningContext, ProvisioningRuntime};
use bonesdeploy_core::shell_quote;

/// The certificate lineage selected for SSL provisioning.
///
/// `needs_issuance` distinguishes a lineage that already serves the domain from
/// a new explicit Certbot certificate name that must be obtained first.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SslSelection {
    lineage: String,
    needs_issuance: bool,
}

impl SslSelection {
    #[must_use]
    pub fn existing(lineage: impl Into<String>) -> Self {
        Self { lineage: lineage.into(), needs_issuance: false }
    }

    #[must_use]
    pub fn issue(lineage: impl Into<String>) -> Self {
        Self { lineage: lineage.into(), needs_issuance: true }
    }

    #[must_use]
    pub fn lineage(&self) -> &str {
        &self.lineage
    }

    #[must_use]
    pub fn needs_issuance(&self) -> bool {
        self.needs_issuance
    }

    #[must_use]
    pub fn certificate_path(&self) -> String {
        paths::ssl_certificate_path(&self.lineage)
    }

    #[must_use]
    pub fn key_path(&self) -> String {
        paths::ssl_certificate_key_path(&self.lineage)
    }
}

/// Resolves the lineage to use before an SSL plan is executed.
///
/// RustInfra previews every operation before running any of them, so the plan
/// must decide between an existing usable lineage and a new explicit
/// certificate name up front rather than after Certbot has run.
///
/// # Errors
/// Returns an error for an invalid domain, connection/fact failure, or an
/// exhausted numeric suffix range.
pub async fn resolve_ssl_selection(
    context: &ProvisioningContext,
    runtime: &ProvisioningRuntime,
) -> anyhow::Result<SslSelection> {
    let output = Arc::new(Mutex::new(None));
    let domain = context.domain.clone();
    let deploy = runtime.prepare(|host| {
        host.add_stateful(
            ResolveSelection { output: Arc::clone(&output) },
            domain.clone(),
            super::super::operations::named("Resolve SSL certificate lineage"),
        )?;
        Ok(())
    })?;
    runtime.execute(&deploy).await?;
    output
        .lock()
        .map_err(|_| anyhow::anyhow!("SSL lineage resolution result lock was poisoned"))?
        .take()
        .ok_or_else(|| anyhow::anyhow!("RustInfra completed without an SSL lineage resolution result"))
}

struct ResolveSelection {
    output: Arc<Mutex<Option<SslSelection>>>,
}

impl StatefulOperation for ResolveSelection {
    type Input = String;

    fn name(&self) -> &'static str {
        "bonesinfra.resolve_ssl_selection"
    }

    fn is_idempotent(&self) -> bool {
        true
    }

    fn commands<'a>(
        &'a self,
        domain: &'a Self::Input,
        connector: &'a dyn Connector,
        fact_options: &'a FactOptions,
    ) -> StatefulOperationFuture<'a> {
        Box::pin(async move {
            let facts = FactExecutor::new(connector, fact_options);
            let selection = match usable_lineage(&facts, domain).await? {
                Some(lineage) => SslSelection::existing(lineage.name()),
                None => SslSelection::issue(next_certificate_name(&facts, domain).await?),
            };
            *self.output.lock().map_err(|_| "SSL lineage resolution result lock was poisoned")? = Some(selection);
            Ok(Vec::new())
        })
    }
}

/// Renews an existing lineage only when Certbot reports it is due.
///
/// `certbot renew --cert-name` uses the stored renewal configuration and does
/// not replace the certificate's SAN set. Lineages without this site's exact
/// webroot renewal configuration are left to Certbot's normal automated
/// renewal so an unusual or broken renewal file cannot block `site ssl`.
#[derive(Clone, Debug)]
pub(crate) struct RenewLineageInput {
    pub(crate) lineage: String,
    pub(crate) domain: String,
    pub(crate) webroot: String,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct RenewLineage;

impl StatefulOperation for RenewLineage {
    type Input = RenewLineageInput;

    fn name(&self) -> &'static str {
        "bonesinfra.renew_certificate_lineage"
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
            let lineage = SslLineage::new(input.lineage.clone());
            if !renewal_configuration_is_managed(&facts, &lineage, &input.domain, &input.webroot).await? {
                return Ok(Vec::new());
            }
            let command =
                format!("certbot renew --non-interactive --cert-name {}", shell_quote::quote(input.lineage.as_str()),);
            Ok(vec![InfraCommand::Shell(StringCommand::new([command]))])
        })
    }
}
