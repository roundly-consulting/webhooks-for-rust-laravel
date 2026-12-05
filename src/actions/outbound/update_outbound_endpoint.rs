//! Changes an outbound endpoint.

use serde_json::Value;

use crate::config::WebhooksConfig;
use crate::data::OutboundEndpointChanges;
use crate::error::WebhooksError;
use crate::models::{OutboundEndpoint, object};
use crate::schemes::schemes;
use crate::support::{event_types, headers, options, policy};

const CLEARABLE: [&str; 5] = [
    "name",
    "description",
    "headers",
    "rate_limit_per_minute",
    "scheme_options",
];

/// Changes an outbound endpoint's URL (judged again), subscriptions, name, headers, scheme or
/// overrides. The secret never changes here (rotate it instead).
#[derive(Debug, Clone, Copy, Default)]
pub struct UpdateOutboundEndpoint;

impl UpdateOutboundEndpoint {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// A blocked or invalid URL, invalid subscriptions, headers, name or options, a field that
    /// can't be cleared, a scheme that can't sign, or a database failure.
    pub async fn execute(
        &self,
        mut endpoint: OutboundEndpoint,
        changes: OutboundEndpointChanges,
    ) -> Result<OutboundEndpoint, WebhooksError> {
        let config = WebhooksConfig::current();
        for field in &changes.clear {
            if !CLEARABLE.contains(&field.as_str()) {
                return Err(WebhooksError::InvalidOption { option: field.clone() });
            }
        }
        let cleared = |field: &str| changes.clear.iter().any(|clear| clear == field);
        let judged = match &changes.url {
            Some(url) => Some(policy::judge(url, &config).await?),
            None => None,
        };
        let subscriptions = changes.events.as_ref().map(event_types::subscriptions).transpose()?;
        let name = changes.name.as_deref().map(options::name).transpose()?;
        let valid_headers = changes
            .headers
            .as_ref()
            .map(|headers| headers::validate(headers, &config))
            .transpose()?;
        if let Some(scheme) = &changes.scheme {
            schemes().signing(scheme)?;
        }
        let columns = changes.options.as_ref().map(options::outbound).transpose()?;

        let mut update = endpoint.update();
        if cleared("name") {
            update = update.name(None::<String>);
        }
        if cleared("description") {
            update = update.description(None::<String>);
        }
        if cleared("headers") {
            update = update.headers(None::<Value>);
        }
        if cleared("rate_limit_per_minute") {
            update = update.rate_limit_per_minute(None::<i64>);
        }
        if cleared("scheme_options") {
            update = update.scheme_options(None::<Value>);
        }
        if let Some(judged) = &judged {
            update = update.url(judged.url.clone()).url_host(judged.host.clone());
        }
        if let Some(subscriptions) = subscriptions {
            update = update.event_types(Value::from(subscriptions));
        }
        if let Some(name) = name {
            update = update.name(Some(name));
        }
        if let Some(valid_headers) = valid_headers {
            update = update.headers((!valid_headers.is_empty()).then(|| object(&valid_headers)));
        }
        if let Some(scheme) = &changes.scheme {
            update = update.signature_scheme(scheme.clone());
        }
        if let Some(columns) = columns {
            if let Some(value) = columns.rate_limit_per_minute {
                update = update.rate_limit_per_minute(Some(value));
            }
            if let Some(value) = columns.scheme_options {
                update = update.scheme_options(Some(value));
            }
            if let Some(value) = columns.description {
                update = update.description(Some(value));
            }
        }
        update.await?;
        Ok(endpoint)
    }
}
