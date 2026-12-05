//! Sends a test event.

use serde_json::json;

use crate::config::WebhooksConfig;
use crate::error::WebhooksError;
use crate::models::{OutboundDelivery, OutboundEndpoint};
use crate::support::outbound;

/// Queues a `webhook.ping` (`{"ping": true}`) to an endpoint, whatever it subscribes to.
#[derive(Debug, Clone, Copy, Default)]
pub struct PingEndpoint;

impl PingEndpoint {
    /// The ping's event type.
    pub const EVENT_TYPE: &'static str = "webhook.ping";

    /// Runs it.
    ///
    /// # Errors
    ///
    /// A disabled or deleted endpoint, a queue or a database failure.
    pub async fn execute(&self, endpoint: &OutboundEndpoint) -> Result<OutboundDelivery, WebhooksError> {
        if !endpoint.enabled || endpoint.trashed() {
            return Err(WebhooksError::EndpointDisabled);
        }
        let config = WebhooksConfig::current();
        let body = outbound::encode(Self::EVENT_TYPE, json!({ "ping": true }), &config)?;
        outbound::store(endpoint, Self::EVENT_TYPE, &body, None, &config).await
    }
}
