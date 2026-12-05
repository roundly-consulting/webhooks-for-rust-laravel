//! Creates an inbound endpoint.

use laravel::model::create;

use crate::config::WebhooksConfig;
use crate::data::{self, CreatedInboundEndpoint};
use crate::error::WebhooksError;
use crate::handlers::handlers;
use crate::models::InboundEndpoint;
use crate::schemes::schemes;
use crate::support::{keys, options, owner, secrets};

/// Creates an inbound endpoint: an unguessable URL key, a secret (generated, or the sender's
/// imported verbatim) shown once, the scheme and the handler alias.
#[derive(Debug, Clone, Copy, Default)]
pub struct CreateInboundEndpoint;

impl CreateInboundEndpoint {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// An unknown handler or scheme, an owner key that doesn't fit, an invalid name, secret or
    /// option, or a database failure.
    pub async fn execute(&self, input: data::CreateInboundEndpoint) -> Result<CreatedInboundEndpoint, WebhooksError> {
        let config = WebhooksConfig::current();
        if let Some(handler) = &input.handler
            && !handlers().has(handler)
        {
            return Err(WebhooksError::UnknownHandler { alias: handler.clone() });
        }
        if !schemes().has(&input.scheme) {
            return Err(WebhooksError::UnknownScheme {
                name: input.scheme.clone(),
            });
        }
        let owner_id = input.owner.as_ref().map(owner::key).transpose()?;
        let name = input.name.as_deref().map(options::name).transpose()?;
        let secret = match &input.secret {
            Some(secret) => secrets::imported(secret, schemes().secret_encoding(&input.scheme))?,
            None => secrets::generate(&config)?,
        };
        let columns = match &input.options {
            Some(overrides) => options::inbound(overrides, &config)?,
            None => options::InboundColumns::default(),
        };
        let endpoint = create!(InboundEndpoint {
            owner_type: input.owner.as_ref().map(|owner| owner.kind.clone()),
            owner_id: owner_id,
            name: name,
            url_key: keys::url_key()?,
            signature_scheme: input.scheme.clone(),
            secret: Some(secret.clone()),
            handler: input.handler.clone(),
            rate_limit_per_minute: columns.rate_limit_per_minute,
            max_payload_bytes: columns.max_payload_bytes,
            allowed_content_types: columns.allowed_content_types,
            tolerance_seconds: columns.tolerance_seconds,
            scheme_options: columns.scheme_options,
            enabled: true,
        })
        .await?;
        let url = endpoint.url();
        Ok(CreatedInboundEndpoint { endpoint, url, secret })
    }
}
