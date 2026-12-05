//! Changes an inbound endpoint.

use serde_json::Value;

use crate::config::WebhooksConfig;
use crate::data::InboundEndpointChanges;
use crate::error::WebhooksError;
use crate::handlers::handlers;
use crate::models::InboundEndpoint;
use crate::schemes::schemes;
use crate::support::options;

const CLEARABLE: [&str; 7] = [
    "name",
    "handler",
    "rate_limit_per_minute",
    "max_payload_bytes",
    "allowed_content_types",
    "tolerance_seconds",
    "scheme_options",
];

/// Changes an inbound endpoint's name, handler, scheme or overrides. The URL key and the secret
/// never change here (rotate the secret instead).
#[derive(Debug, Clone, Copy, Default)]
pub struct UpdateInboundEndpoint;

impl UpdateInboundEndpoint {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// An unknown handler or scheme, a field that can't be cleared, an invalid option, or a
    /// database failure.
    pub async fn execute(
        &self,
        mut endpoint: InboundEndpoint,
        changes: InboundEndpointChanges,
    ) -> Result<InboundEndpoint, WebhooksError> {
        let config = WebhooksConfig::current();
        for field in &changes.clear {
            if !CLEARABLE.contains(&field.as_str()) {
                return Err(WebhooksError::InvalidOption { option: field.clone() });
            }
        }
        let cleared = |field: &str| changes.clear.iter().any(|clear| clear == field);
        let mut update = endpoint.update();
        if cleared("name") {
            update = update.name(None::<String>);
        }
        if cleared("handler") {
            update = update.handler(None::<String>);
        }
        if cleared("rate_limit_per_minute") {
            update = update.rate_limit_per_minute(None::<i64>);
        }
        if cleared("max_payload_bytes") {
            update = update.max_payload_bytes(None::<i64>);
        }
        if cleared("allowed_content_types") {
            update = update.allowed_content_types(None::<Value>);
        }
        if cleared("tolerance_seconds") {
            update = update.tolerance_seconds(None::<i64>);
        }
        if cleared("scheme_options") {
            update = update.scheme_options(None::<Value>);
        }
        if let Some(name) = &changes.name {
            update = update.name(Some(options::name(name)?));
        }
        if let Some(handler) = &changes.handler {
            if !handlers().has(handler) {
                return Err(WebhooksError::UnknownHandler { alias: handler.clone() });
            }
            update = update.handler(Some(handler.clone()));
        }
        if let Some(scheme) = &changes.scheme {
            if !schemes().has(scheme) {
                return Err(WebhooksError::UnknownScheme { name: scheme.clone() });
            }
            update = update.signature_scheme(scheme.clone());
        }
        if let Some(overrides) = &changes.options {
            let columns = options::inbound(overrides, &config)?;
            if let Some(value) = columns.rate_limit_per_minute {
                update = update.rate_limit_per_minute(Some(value));
            }
            if let Some(value) = columns.max_payload_bytes {
                update = update.max_payload_bytes(Some(value));
            }
            if let Some(value) = columns.allowed_content_types {
                update = update.allowed_content_types(Some(value));
            }
            if let Some(value) = columns.tolerance_seconds {
                update = update.tolerance_seconds(Some(value));
            }
            if let Some(value) = columns.scheme_options {
                update = update.scheme_options(Some(value));
            }
        }
        update.await?;
        Ok(endpoint)
    }
}
