//! The trait for host models that own webhook endpoints.

use laravel::db::Builder;
use laravel::model::Model;
use package_toolkit_for_rust_laravel::reference::{ModelRef, RefKey};
use serde_json::Value;

use crate::contract::webhooks;
use crate::error::WebhooksError;
use crate::models::{InboundEndpoint, OutboundDelivery, OutboundEndpoint};
use crate::support::owner;

/// For host models that own webhook endpoints (a team, an account). Every method goes through
/// the package's API, so a fake sees each call.
///
/// ```no_run
/// # use serde_json::json;
/// use webhooks_for_rust_laravel::HasWebhooks;
///
/// #[laravel::model::model]
/// pub struct Team {
///     pub id: i64,
///     pub name: String,
/// }
///
/// impl HasWebhooks for Team {}
///
/// # async fn demo(team: Team) -> Result<(), webhooks_for_rust_laravel::WebhooksError> {
/// team.broadcast_webhook("invoice.paid", json!({"id": 42})).await?;
/// let endpoints = team.outbound_webhook_endpoints()?.get().await?;
/// # Ok(())
/// # }
/// ```
pub trait HasWebhooks: Model<Key: Into<RefKey>> + Sync {
    /// The model as an owner reference.
    fn webhook_owner(&self) -> ModelRef {
        ModelRef::of(self)
    }

    /// The model's inbound endpoints.
    ///
    /// # Errors
    ///
    /// The model's key doesn't fit `WEBHOOKS_KEY_TYPE`.
    fn inbound_webhook_endpoints(&self) -> Result<Builder<InboundEndpoint>, WebhooksError> {
        let reference = self.webhook_owner();
        let id = owner::key(&reference)?;
        Ok(InboundEndpoint::not_trashed()
            .filter(InboundEndpoint::owner_type.eq(reference.kind.as_str()))
            .filter(InboundEndpoint::owner_id.eq(id)))
    }

    /// The model's outbound endpoints.
    ///
    /// # Errors
    ///
    /// The model's key doesn't fit `WEBHOOKS_KEY_TYPE`.
    fn outbound_webhook_endpoints(&self) -> Result<Builder<OutboundEndpoint>, WebhooksError> {
        let reference = self.webhook_owner();
        let id = owner::key(&reference)?;
        Ok(OutboundEndpoint::not_trashed()
            .filter(OutboundEndpoint::owner_type.eq(reference.kind.as_str()))
            .filter(OutboundEndpoint::owner_id.eq(id)))
    }

    /// Queues one event for every subscribed endpoint of the model.
    ///
    /// # Errors
    ///
    /// An invalid event type, a payload over the limit, a queue or a database failure.
    fn broadcast_webhook(
        &self,
        event_type: &str,
        payload: Value,
    ) -> impl Future<Output = Result<Vec<OutboundDelivery>, WebhooksError>> + Send {
        let reference = self.webhook_owner();
        let event_type = event_type.to_owned();
        async move {
            let api = webhooks().await.map_err(WebhooksError::lift)?;
            api.for_owner(reference).broadcast(&event_type, payload).await
        }
    }
}
