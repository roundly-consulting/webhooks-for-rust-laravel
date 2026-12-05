//! The package's API as a contract, so a test can swap in [`WebhooksFake`](crate::WebhooksFake).

use laravel::container::Inject;
use laravel::http::{Request, Response};
use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::async_trait;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use serde_json::Value;

use crate::accessors::{InboundWebhooks, OutboundWebhooks, OwnerWebhooks};
use crate::data::{
    self, CreatedInboundEndpoint, CreatedOutboundEndpoint, InboundEndpointChanges, OutboundEndpointChanges,
    PruneOptions, PruneResult, RedeliveryResult, RotatedSecret,
};
use crate::error::WebhooksError;
use crate::handlers::{Handlers, handlers};
use crate::models::{InboundDelivery, InboundEndpoint, OutboundDelivery, OutboundEndpoint};
use crate::schemes::{Schemes, VerifiedWebhook, schemes};

/// Everything the package offers an application. [`WebhooksManager`](crate::WebhooksManager)
/// runs the real actions; [`WebhooksFake`](crate::WebhooksFake) records sends instead.
///
/// The grouped API sits on top: `inbound()`, `outbound()` and `for_owner()` all call these
/// methods, so a fake sees every call.
#[async_trait]
pub trait WebhooksApi: Send + Sync {
    /// Queues one event for one endpoint (idempotent with an `id`).
    async fn send(
        &self,
        endpoint: &OutboundEndpoint,
        event_type: &str,
        payload: Value,
        id: Option<&str>,
    ) -> Result<OutboundDelivery, WebhooksError>;

    /// Queues one event for every subscribed endpoint of `owner` (none: the ownerless ones).
    async fn broadcast(
        &self,
        event_type: &str,
        payload: Value,
        owner: Option<&ModelRef>,
    ) -> Result<Vec<OutboundDelivery>, WebhooksError>;

    /// Retention (what `webhooks:prune` runs).
    async fn prune(&self, options: PruneOptions) -> Result<PruneResult, WebhooksError>;

    /// Creates an inbound endpoint (its secret shown once).
    async fn create_inbound_endpoint(
        &self,
        input: data::CreateInboundEndpoint,
    ) -> Result<CreatedInboundEndpoint, WebhooksError>;

    /// Changes an inbound endpoint.
    async fn update_inbound_endpoint(
        &self,
        endpoint: InboundEndpoint,
        changes: InboundEndpointChanges,
    ) -> Result<InboundEndpoint, WebhooksError>;

    /// Enables or disables an inbound endpoint.
    async fn set_inbound_endpoint_state(
        &self,
        endpoint: InboundEndpoint,
        enabled: bool,
    ) -> Result<InboundEndpoint, WebhooksError>;

    /// Soft-deletes an inbound endpoint.
    async fn delete_inbound_endpoint(&self, endpoint: InboundEndpoint) -> Result<(), WebhooksError>;

    /// Rotates an inbound endpoint's secret (or imports the sender's new one).
    async fn rotate_inbound_secret(
        &self,
        endpoint: &mut InboundEndpoint,
        grace: Option<Timestamp>,
        secret: Option<&str>,
    ) -> Result<RotatedSecret, WebhooksError>;

    /// Runs the inbound pipeline for `POST {prefix}/{key}`.
    async fn receive(&self, key: &str, request: Request) -> Result<Response, WebhooksError>;

    /// Verifies a request's signature only: no size check, no dedupe, nothing stored.
    async fn verify_inbound(
        &self,
        endpoint: &InboundEndpoint,
        request: Request,
    ) -> Result<VerifiedWebhook, WebhooksError>;

    /// Runs a delivery's handler again with its stored payload, flagged as a replay.
    async fn replay(&self, delivery: InboundDelivery) -> Result<InboundDelivery, WebhooksError>;

    /// Creates an outbound endpoint (its secret shown once).
    async fn create_outbound_endpoint(
        &self,
        input: data::CreateOutboundEndpoint,
    ) -> Result<CreatedOutboundEndpoint, WebhooksError>;

    /// Changes an outbound endpoint.
    async fn update_outbound_endpoint(
        &self,
        endpoint: OutboundEndpoint,
        changes: OutboundEndpointChanges,
    ) -> Result<OutboundEndpoint, WebhooksError>;

    /// Enables or disables an outbound endpoint.
    async fn set_outbound_endpoint_state(
        &self,
        endpoint: OutboundEndpoint,
        enabled: bool,
    ) -> Result<OutboundEndpoint, WebhooksError>;

    /// Soft-deletes an outbound endpoint.
    async fn delete_outbound_endpoint(&self, endpoint: OutboundEndpoint) -> Result<(), WebhooksError>;

    /// Rotates an outbound endpoint's secret.
    async fn rotate_outbound_secret(
        &self,
        endpoint: &mut OutboundEndpoint,
        grace: Option<Timestamp>,
    ) -> Result<RotatedSecret, WebhooksError>;

    /// Sends a finished delivery again (same `webhook-id`, a new series of attempts).
    async fn redeliver(&self, delivery: OutboundDelivery) -> Result<OutboundDelivery, WebhooksError>;

    /// Sends a `webhook.ping` test event.
    async fn ping(&self, endpoint: &OutboundEndpoint) -> Result<OutboundDelivery, WebhooksError>;

    /// Sends an endpoint's failed deliveries again.
    async fn redeliver_failed(
        &self,
        endpoint: &OutboundEndpoint,
        since: Option<Timestamp>,
        include_cancelled: bool,
    ) -> Result<RedeliveryResult, WebhooksError>;

    /// The sweep (what `webhooks:retry` runs); returns the jobs dispatched.
    async fn dispatch_due(&self) -> Result<u64, WebhooksError>;
}

impl dyn WebhooksApi {
    /// Inbound endpoints and deliveries.
    #[must_use]
    pub fn inbound(&self) -> InboundWebhooks<'_> {
        InboundWebhooks::new(self, None)
    }

    /// Outbound endpoints and deliveries.
    #[must_use]
    pub fn outbound(&self) -> OutboundWebhooks<'_> {
        OutboundWebhooks::new(self, None)
    }

    /// Everything scoped to one owner: another owner's endpoint is not found.
    #[must_use]
    pub fn for_owner(&self, owner: ModelRef) -> OwnerWebhooks<'_> {
        OwnerWebhooks::new(self, owner)
    }

    /// The signature scheme registry.
    #[must_use]
    pub fn schemes(&self) -> Schemes {
        schemes()
    }

    /// The inbound handler registry.
    #[must_use]
    pub fn handlers(&self) -> Handlers {
        handlers()
    }
}

/// The package's API, as registered in the container: the manager, or a fake in tests.
///
/// # Errors
///
/// [`NoApplication`](package_toolkit_for_rust_laravel::app::NoApplication) outside a running
/// application, or the container's error before the provider registered it.
pub async fn webhooks() -> laravel::Result<Inject<dyn WebhooksApi>> {
    package_toolkit_for_rust_laravel::app::resolve::<dyn WebhooksApi>().await
}
