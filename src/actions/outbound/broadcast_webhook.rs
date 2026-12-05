//! Sends one event to every subscribed endpoint.

use package_toolkit_for_rust_laravel::reference::ModelRef;
use serde_json::Value;

use super::SendWebhook;
use crate::config::WebhooksConfig;
use crate::error::WebhooksError;
use crate::models::{OutboundDelivery, OutboundEndpoint};
use crate::support::event_types;

/// Queues one event for every enabled endpoint subscribed to it: the owner's endpoints, or
/// without an owner the endpoints that have none.
#[derive(Debug, Clone, Copy, Default)]
pub struct BroadcastWebhook;

impl BroadcastWebhook {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// An invalid event type, a payload over the limit, a queue or a database failure.
    pub async fn execute(
        &self,
        event_type: &str,
        payload: Value,
        owner: Option<&ModelRef>,
    ) -> Result<Vec<OutboundDelivery>, WebhooksError> {
        let config = WebhooksConfig::current();
        event_types::assert_sendable(event_type, &config)?;
        let mut deliveries = Vec::new();
        for endpoint in Self::targets(event_type, owner).await? {
            deliveries.push(
                SendWebhook
                    .execute(&endpoint, event_type, payload.clone(), None)
                    .await?,
            );
        }
        Ok(deliveries)
    }

    /// The enabled endpoints of `owner` (none: the ownerless ones) subscribed to `event_type`.
    pub(crate) async fn targets(
        event_type: &str,
        owner: Option<&ModelRef>,
    ) -> Result<Vec<OutboundEndpoint>, WebhooksError> {
        let endpoints = owned(OutboundEndpoint::not_trashed(), owner)?
            .filter(OutboundEndpoint::enabled.eq(true))
            .order_by(OutboundEndpoint::id)
            .get()
            .await?;
        Ok(endpoints
            .into_iter()
            .filter(|endpoint| endpoint.subscribes_to(event_type))
            .collect())
    }
}

/// Scopes outbound endpoints to `owner` (none: the ownerless ones).
pub(crate) fn owned(
    query: laravel::db::Builder<OutboundEndpoint>,
    owner: Option<&ModelRef>,
) -> Result<laravel::db::Builder<OutboundEndpoint>, WebhooksError> {
    Ok(match owner {
        None => query
            .filter(OutboundEndpoint::owner_type.is_null())
            .filter(OutboundEndpoint::owner_id.is_null()),
        Some(owner) => {
            let id = crate::support::owner::key(owner)?;
            query
                .filter(OutboundEndpoint::owner_type.eq(owner.kind.as_str()))
                .filter(OutboundEndpoint::owner_id.eq(id))
        }
    })
}
