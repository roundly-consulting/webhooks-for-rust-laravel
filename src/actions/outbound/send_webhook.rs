//! Sends one event to one endpoint.

use serde_json::Value;

use crate::config::WebhooksConfig;
use crate::error::WebhooksError;
use crate::models::{OutboundDelivery, OutboundEndpoint};
use crate::support::{keys, outbound};

/// Queues one event for one endpoint. With an `id` the send is idempotent: the same id for the
/// same endpoint returns the first delivery (even after the endpoint was disabled or
/// unsubscribed), and the receiver sees the same `webhook-id`.
#[derive(Debug, Clone, Copy, Default)]
pub struct SendWebhook;

impl SendWebhook {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// A disabled or unsubscribed endpoint, an invalid event type, a payload over the limit, a
    /// queue or a database failure.
    pub async fn execute(
        &self,
        endpoint: &OutboundEndpoint,
        event_type: &str,
        payload: Value,
        id: Option<&str>,
    ) -> Result<OutboundDelivery, WebhooksError> {
        let config = WebhooksConfig::current();
        let public_id = keys::public_id(endpoint.id, id)?;
        if id.is_some()
            && let Some(existing) = outbound::existing(&public_id).await?
        {
            return Ok(existing);
        }
        let body = outbound::body(endpoint, event_type, payload, &config)?;
        outbound::store(endpoint, event_type, &body, Some(public_id), &config).await
    }
}
