//! The contract's implementation: thin methods that run an action each.

use laravel::http::{Request, Response};
use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::async_trait;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use serde_json::Value;

use crate::actions::Prune;
use crate::actions::inbound::{
    CreateInboundEndpoint, DeleteInboundEndpoint, ReceiveWebhook, ReplayInboundDelivery, RotateInboundSecret,
    SetInboundEndpointState, UpdateInboundEndpoint, VerifyInboundRequest,
};
use crate::actions::outbound::{
    BroadcastWebhook, CreateOutboundEndpoint, DeleteOutboundEndpoint, DispatchDueDeliveries, PingEndpoint,
    RedeliverFailedDeliveries, RedeliverWebhook, RotateOutboundSecret, SendWebhook, SetOutboundEndpointState,
    UpdateOutboundEndpoint,
};
use crate::contract::WebhooksApi;
use crate::data::{
    self, CreatedInboundEndpoint, CreatedOutboundEndpoint, InboundEndpointChanges, OutboundEndpointChanges,
    PruneOptions, PruneResult, RedeliveryResult, RotatedSecret,
};
use crate::error::WebhooksError;
use crate::models::{InboundDelivery, InboundEndpoint, OutboundDelivery, OutboundEndpoint};
use crate::schemes::VerifiedWebhook;
use crate::support::message;

/// The package's API: thin methods that run an action each.
#[derive(Debug, Clone, Copy, Default)]
pub struct WebhooksManager;

#[async_trait]
impl WebhooksApi for WebhooksManager {
    async fn send(
        &self,
        endpoint: &OutboundEndpoint,
        event_type: &str,
        payload: Value,
        id: Option<&str>,
    ) -> Result<OutboundDelivery, WebhooksError> {
        SendWebhook.execute(endpoint, event_type, payload, id).await
    }

    async fn broadcast(
        &self,
        event_type: &str,
        payload: Value,
        owner: Option<&ModelRef>,
    ) -> Result<Vec<OutboundDelivery>, WebhooksError> {
        BroadcastWebhook.execute(event_type, payload, owner).await
    }

    async fn prune(&self, options: PruneOptions) -> Result<PruneResult, WebhooksError> {
        Prune.execute(options).await
    }

    async fn create_inbound_endpoint(
        &self,
        input: data::CreateInboundEndpoint,
    ) -> Result<CreatedInboundEndpoint, WebhooksError> {
        CreateInboundEndpoint.execute(input).await
    }

    async fn update_inbound_endpoint(
        &self,
        endpoint: InboundEndpoint,
        changes: InboundEndpointChanges,
    ) -> Result<InboundEndpoint, WebhooksError> {
        UpdateInboundEndpoint.execute(endpoint, changes).await
    }

    async fn set_inbound_endpoint_state(
        &self,
        endpoint: InboundEndpoint,
        enabled: bool,
    ) -> Result<InboundEndpoint, WebhooksError> {
        SetInboundEndpointState.execute(endpoint, enabled).await
    }

    async fn delete_inbound_endpoint(&self, endpoint: InboundEndpoint) -> Result<(), WebhooksError> {
        DeleteInboundEndpoint.execute(endpoint).await
    }

    async fn rotate_inbound_secret(
        &self,
        endpoint: &mut InboundEndpoint,
        grace: Option<Timestamp>,
        secret: Option<&str>,
    ) -> Result<RotatedSecret, WebhooksError> {
        RotateInboundSecret.execute(endpoint, grace, secret).await
    }

    async fn receive(&self, key: &str, request: Request) -> Result<Response, WebhooksError> {
        Box::pin(ReceiveWebhook.execute(key, request)).await
    }

    async fn verify_inbound(
        &self,
        endpoint: &InboundEndpoint,
        request: Request,
    ) -> Result<VerifiedWebhook, WebhooksError> {
        VerifyInboundRequest
            .execute(endpoint, message::read(request).await?)
            .await
    }

    async fn replay(&self, delivery: InboundDelivery) -> Result<InboundDelivery, WebhooksError> {
        ReplayInboundDelivery.execute(delivery).await
    }

    async fn create_outbound_endpoint(
        &self,
        input: data::CreateOutboundEndpoint,
    ) -> Result<CreatedOutboundEndpoint, WebhooksError> {
        CreateOutboundEndpoint.execute(input).await
    }

    async fn update_outbound_endpoint(
        &self,
        endpoint: OutboundEndpoint,
        changes: OutboundEndpointChanges,
    ) -> Result<OutboundEndpoint, WebhooksError> {
        UpdateOutboundEndpoint.execute(endpoint, changes).await
    }

    async fn set_outbound_endpoint_state(
        &self,
        endpoint: OutboundEndpoint,
        enabled: bool,
    ) -> Result<OutboundEndpoint, WebhooksError> {
        SetOutboundEndpointState.execute(endpoint, enabled).await
    }

    async fn delete_outbound_endpoint(&self, endpoint: OutboundEndpoint) -> Result<(), WebhooksError> {
        DeleteOutboundEndpoint.execute(endpoint).await
    }

    async fn rotate_outbound_secret(
        &self,
        endpoint: &mut OutboundEndpoint,
        grace: Option<Timestamp>,
    ) -> Result<RotatedSecret, WebhooksError> {
        RotateOutboundSecret.execute(endpoint, grace).await
    }

    async fn redeliver(&self, delivery: OutboundDelivery) -> Result<OutboundDelivery, WebhooksError> {
        RedeliverWebhook.execute(delivery).await
    }

    async fn ping(&self, endpoint: &OutboundEndpoint) -> Result<OutboundDelivery, WebhooksError> {
        PingEndpoint.execute(endpoint).await
    }

    async fn redeliver_failed(
        &self,
        endpoint: &OutboundEndpoint,
        since: Option<Timestamp>,
        include_cancelled: bool,
    ) -> Result<RedeliveryResult, WebhooksError> {
        RedeliverFailedDeliveries
            .execute(endpoint, since, include_cancelled)
            .await
    }

    async fn dispatch_due(&self) -> Result<u64, WebhooksError> {
        DispatchDueDeliveries.execute().await
    }
}
