//! Creates an outbound endpoint.

use laravel::model::create;

use crate::config::WebhooksConfig;
use crate::data::{self, CreatedOutboundEndpoint};
use crate::error::WebhooksError;
use crate::models::{OutboundEndpoint, object};
use crate::schemes::schemes;
use crate::support::{event_types, headers, options, owner, policy, secrets};

/// Creates an outbound endpoint: the URL judged by the SSRF guard, the subscriptions and custom
/// headers validated, and a fresh secret shown once.
#[derive(Debug, Clone, Copy, Default)]
pub struct CreateOutboundEndpoint;

impl CreateOutboundEndpoint {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// A blocked or invalid URL, invalid subscriptions, headers, name or options, a scheme that
    /// can't sign, an owner key that doesn't fit, or a database failure.
    pub async fn execute(&self, input: data::CreateOutboundEndpoint) -> Result<CreatedOutboundEndpoint, WebhooksError> {
        let config = WebhooksConfig::current();
        schemes().signing(&input.scheme)?;
        let owner_id = input.owner.as_ref().map(owner::key).transpose()?;
        let name = input.name.as_deref().map(options::name).transpose()?;
        let subscriptions = event_types::subscriptions(&input.events)?;
        let valid_headers = headers::validate(&input.headers, &config)?;
        let judged = policy::judge(&input.url, &config).await?;
        let secret = secrets::generate(&config)?;
        let columns = match &input.options {
            Some(overrides) => options::outbound(overrides)?,
            None => options::OutboundColumns::default(),
        };
        let endpoint = create!(OutboundEndpoint {
            owner_type: input.owner.as_ref().map(|owner| owner.kind.clone()),
            owner_id: owner_id,
            name: name,
            description: columns.description,
            url: judged.url.clone(),
            url_host: judged.host.clone(),
            signature_scheme: input.scheme.clone(),
            scheme_options: columns.scheme_options,
            secret: secret.clone(),
            event_types: serde_json::Value::from(subscriptions),
            headers: (!valid_headers.is_empty()).then(|| object(&valid_headers)),
            rate_limit_per_minute: columns.rate_limit_per_minute,
            enabled: true,
            consecutive_failures: 0_i64,
        })
        .await?;
        Ok(CreatedOutboundEndpoint { endpoint, secret })
    }
}
