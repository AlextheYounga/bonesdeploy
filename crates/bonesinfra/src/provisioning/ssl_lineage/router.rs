use bonesdeploy_core::{names, paths};
use rustinfra::connectors::Connector;
use rustinfra::facts::{FactExecutor, FactOptions};
use rustinfra::operations::files::{Template, TemplateInput};
use rustinfra::operations::{StatefulOperation, StatefulOperationFuture};
use serde_json::json;

use super::usable_lineage;

/// Deploys the public router with TLS enabled only when a usable lineage exists.
#[derive(Clone, Debug)]
pub(crate) struct SslRouterInput {
    pub(crate) template: TemplateInput,
    pub(crate) domain: String,
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SslRouter;

impl StatefulOperation for SslRouter {
    type Input = SslRouterInput;

    fn name(&self) -> &'static str {
        "bonesinfra.ssl_router"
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
            let lineage = usable_lineage(&facts, &input.domain).await?;
            let (certificate, key) = lineage.as_ref().map_or_else(
                || (paths::ssl_certificate_path(&input.domain), paths::ssl_certificate_key_path(&input.domain)),
                |lineage| (lineage.certificate_path(), lineage.key_path()),
            );
            let mut template = input.template.clone();
            template.data.insert(names::NGINX_SERVER_NAME.to_owned(), json!(input.domain));
            template.data.insert(names::NGINX_SSL_ENABLED.to_owned(), json!(lineage.is_some()));
            template.data.insert(names::NGINX_SSL_CERTIFICATE_PATH.to_owned(), json!(certificate));
            template.data.insert(names::NGINX_SSL_CERTIFICATE_KEY_PATH.to_owned(), json!(key));
            Template.commands(&template, connector, fact_options).await
        })
    }
}
