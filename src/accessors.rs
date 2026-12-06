//! The grouped API: `inbound()`, `outbound()` and `for_owner(..)`. Every method calls the
//! contract, so a fake sees each call. Scoped to an owner, another owner's endpoint is not found.

use laravel::db::Builder;
use laravel::http::{Request, Response};
use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use serde_json::Value;

use crate::contract::WebhooksApi;
use crate::data::{
    self, CreatedInboundEndpoint, CreatedOutboundEndpoint, InboundEndpointChanges, OutboundEndpointChanges,
    RedeliveryResult, RotatedSecret,
};
use crate::error::WebhooksError;
use crate::models::{InboundDelivery, InboundEndpoint, OutboundAttempt, OutboundDelivery, OutboundEndpoint};
use crate::schemes::VerifiedWebhook;
use crate::support::owner;

/// Inbound endpoints and deliveries.
#[derive(Clone)]
pub struct InboundWebhooks<'a> {
    api: &'a dyn WebhooksApi,
    owner: Option<ModelRef>,
}

impl std::fmt::Debug for InboundWebhooks<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("InboundWebhooks")
            .field("owner", &self.owner)
            .finish_non_exhaustive()
    }
}

impl<'a> InboundWebhooks<'a> {
    pub(crate) const fn new(api: &'a dyn WebhooksApi, owner: Option<ModelRef>) -> Self {
        Self { api, owner }
    }

    fn guard(&self, owner_type: Option<&str>, owner_id: Option<crate::ids::OwnerKey>) -> Result<(), WebhooksError> {
        match &self.owner {
            Some(scope) if !owner::owns(scope, owner_type, owner_id) => Err(WebhooksError::EndpointNotFound),
            _ => Ok(()),
        }
    }

    fn query(&self) -> Result<Builder<InboundEndpoint>, WebhooksError> {
        let query = InboundEndpoint::not_trashed();
        Ok(match &self.owner {
            None => query,
            Some(scope) => query
                .filter(InboundEndpoint::owner_type.eq(scope.kind.as_str()))
                .filter(InboundEndpoint::owner_id.eq(owner::key(scope)?)),
        })
    }

    /// Creates an endpoint (scoped: owned by the scope's owner).
    ///
    /// # Errors
    ///
    /// As [`CreateInboundEndpoint`](crate::actions::inbound::CreateInboundEndpoint) fails.
    pub async fn create(
        &self,
        mut input: data::CreateInboundEndpoint,
    ) -> Result<CreatedInboundEndpoint, WebhooksError> {
        if let Some(scope) = &self.owner {
            input.owner = Some(scope.clone());
        }
        self.api.create_inbound_endpoint(input).await
    }

    /// Changes an endpoint.
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or as the action fails.
    pub async fn update(
        &self,
        endpoint: InboundEndpoint,
        changes: InboundEndpointChanges,
    ) -> Result<InboundEndpoint, WebhooksError> {
        self.guard(endpoint.owner_type.as_deref(), endpoint.owner_id)?;
        self.api.update_inbound_endpoint(endpoint, changes).await
    }

    /// Enables an endpoint.
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or a database failure.
    pub async fn enable(&self, endpoint: InboundEndpoint) -> Result<InboundEndpoint, WebhooksError> {
        self.guard(endpoint.owner_type.as_deref(), endpoint.owner_id)?;
        self.api.set_inbound_endpoint_state(endpoint, true).await
    }

    /// Disables an endpoint (its URL answers 404).
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or a database failure.
    pub async fn disable(&self, endpoint: InboundEndpoint) -> Result<InboundEndpoint, WebhooksError> {
        self.guard(endpoint.owner_type.as_deref(), endpoint.owner_id)?;
        self.api.set_inbound_endpoint_state(endpoint, false).await
    }

    /// Soft-deletes an endpoint.
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or a database failure.
    pub async fn delete(&self, endpoint: InboundEndpoint) -> Result<(), WebhooksError> {
        self.guard(endpoint.owner_type.as_deref(), endpoint.owner_id)?;
        self.api.delete_inbound_endpoint(endpoint).await
    }

    /// A new secret (shown once); the old one keeps verifying until the grace ends. Pass a
    /// `secret` to import the sender's new one instead of generating one.
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or as the action fails.
    pub async fn rotate_secret(
        &self,
        endpoint: &mut InboundEndpoint,
        grace: Option<Timestamp>,
        secret: Option<&str>,
    ) -> Result<RotatedSecret, WebhooksError> {
        self.guard(endpoint.owner_type.as_deref(), endpoint.owner_id)?;
        self.api.rotate_inbound_secret(endpoint, grace, secret).await
    }

    /// The endpoint with `id` (scoped: of the owner).
    ///
    /// # Errors
    ///
    /// [`WebhooksError::EndpointNotFound`], or a database failure.
    pub async fn find(&self, id: crate::ids::WebhookId) -> Result<InboundEndpoint, WebhooksError> {
        self.query()?
            .filter(InboundEndpoint::id.eq(id))
            .first()
            .await?
            .ok_or(WebhooksError::EndpointNotFound)
    }

    /// Every endpoint (scoped: of the owner), by id.
    ///
    /// # Errors
    ///
    /// A database failure.
    pub async fn endpoints(&self) -> Result<Vec<InboundEndpoint>, WebhooksError> {
        Ok(self.query()?.order_by(InboundEndpoint::id).get().await?)
    }

    /// Runs the inbound pipeline: what the package's route calls. Mount your own route with it.
    ///
    /// # Errors
    ///
    /// A database, cache or queue failure (every refusal is a response).
    pub async fn receive(&self, key: &str, request: Request) -> Result<Response, WebhooksError> {
        self.api.receive(key, request).await
    }

    /// Verifies a request's signature only.
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or [`WebhooksError::SignatureRejected`].
    pub async fn verify(&self, endpoint: &InboundEndpoint, request: Request) -> Result<VerifiedWebhook, WebhooksError> {
        self.guard(endpoint.owner_type.as_deref(), endpoint.owner_id)?;
        self.api.verify_inbound(endpoint, request).await
    }

    /// Runs the handler again with the stored payload, flagged as a replay.
    ///
    /// # Errors
    ///
    /// Another owner's (or a deleted) endpoint, or as the action fails.
    pub async fn replay(&self, delivery: InboundDelivery) -> Result<InboundDelivery, WebhooksError> {
        let endpoint = InboundEndpoint::not_trashed()
            .filter(InboundEndpoint::id.eq(delivery.endpoint_id))
            .first()
            .await?
            .ok_or(WebhooksError::EndpointNotFound)?;
        self.guard(endpoint.owner_type.as_deref(), endpoint.owner_id)?;
        self.api.replay(delivery).await
    }

    /// The deliveries of `endpoint`, or of every endpoint (scoped: of the owner).
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or a database failure.
    pub async fn deliveries(
        &self,
        endpoint: Option<&InboundEndpoint>,
    ) -> Result<Builder<InboundDelivery>, WebhooksError> {
        let query = InboundDelivery::not_trashed();
        if let Some(endpoint) = endpoint {
            self.guard(endpoint.owner_type.as_deref(), endpoint.owner_id)?;
            return Ok(query.filter(InboundDelivery::endpoint_id.eq(endpoint.id)));
        }
        if self.owner.is_none() {
            return Ok(query);
        }
        let ids: Vec<crate::ids::WebhookId> = self.query()?.pluck(InboundEndpoint::id).await?;
        Ok(query.filter(InboundDelivery::endpoint_id.is_in(ids)))
    }
}

/// Outbound endpoints and deliveries.
#[derive(Clone)]
pub struct OutboundWebhooks<'a> {
    api: &'a dyn WebhooksApi,
    owner: Option<ModelRef>,
}

impl std::fmt::Debug for OutboundWebhooks<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OutboundWebhooks")
            .field("owner", &self.owner)
            .finish_non_exhaustive()
    }
}

impl<'a> OutboundWebhooks<'a> {
    pub(crate) const fn new(api: &'a dyn WebhooksApi, owner: Option<ModelRef>) -> Self {
        Self { api, owner }
    }

    fn guard(&self, endpoint: &OutboundEndpoint) -> Result<(), WebhooksError> {
        match &self.owner {
            Some(scope) if !owner::owns(scope, endpoint.owner_type.as_deref(), endpoint.owner_id) => {
                Err(WebhooksError::EndpointNotFound)
            }
            _ => Ok(()),
        }
    }

    fn query(&self) -> Result<Builder<OutboundEndpoint>, WebhooksError> {
        let query = OutboundEndpoint::not_trashed();
        Ok(match &self.owner {
            None => query,
            Some(scope) => query
                .filter(OutboundEndpoint::owner_type.eq(scope.kind.as_str()))
                .filter(OutboundEndpoint::owner_id.eq(owner::key(scope)?)),
        })
    }

    async fn endpoint_of(&self, delivery: &OutboundDelivery) -> Result<(), WebhooksError> {
        let endpoint = OutboundEndpoint::not_trashed()
            .filter(OutboundEndpoint::id.eq(delivery.endpoint_id))
            .first()
            .await?
            .ok_or(WebhooksError::EndpointNotFound)?;
        self.guard(&endpoint)
    }

    /// Creates an endpoint (scoped: owned by the scope's owner).
    ///
    /// # Errors
    ///
    /// As [`CreateOutboundEndpoint`](crate::actions::outbound::CreateOutboundEndpoint) fails.
    pub async fn create(
        &self,
        mut input: data::CreateOutboundEndpoint,
    ) -> Result<CreatedOutboundEndpoint, WebhooksError> {
        if let Some(scope) = &self.owner {
            input.owner = Some(scope.clone());
        }
        self.api.create_outbound_endpoint(input).await
    }

    /// Changes an endpoint.
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or as the action fails.
    pub async fn update(
        &self,
        endpoint: OutboundEndpoint,
        changes: OutboundEndpointChanges,
    ) -> Result<OutboundEndpoint, WebhooksError> {
        self.guard(&endpoint)?;
        self.api.update_outbound_endpoint(endpoint, changes).await
    }

    /// Enables an endpoint (its failure count starts over).
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or a database failure.
    pub async fn enable(&self, endpoint: OutboundEndpoint) -> Result<OutboundEndpoint, WebhooksError> {
        self.guard(&endpoint)?;
        self.api.set_outbound_endpoint_state(endpoint, true).await
    }

    /// Disables an endpoint (its waiting deliveries are cancelled).
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or a database failure.
    pub async fn disable(&self, endpoint: OutboundEndpoint) -> Result<OutboundEndpoint, WebhooksError> {
        self.guard(&endpoint)?;
        self.api.set_outbound_endpoint_state(endpoint, false).await
    }

    /// Soft-deletes an endpoint.
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or a database failure.
    pub async fn delete(&self, endpoint: OutboundEndpoint) -> Result<(), WebhooksError> {
        self.guard(&endpoint)?;
        self.api.delete_outbound_endpoint(endpoint).await
    }

    /// A new secret (shown once); both are signed with until the grace ends.
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or as the action fails.
    pub async fn rotate_secret(
        &self,
        endpoint: &mut OutboundEndpoint,
        grace: Option<Timestamp>,
    ) -> Result<RotatedSecret, WebhooksError> {
        self.guard(endpoint)?;
        self.api.rotate_outbound_secret(endpoint, grace).await
    }

    /// The endpoint with `id` (scoped: of the owner).
    ///
    /// # Errors
    ///
    /// [`WebhooksError::EndpointNotFound`], or a database failure.
    pub async fn find(&self, id: crate::ids::WebhookId) -> Result<OutboundEndpoint, WebhooksError> {
        self.query()?
            .filter(OutboundEndpoint::id.eq(id))
            .first()
            .await?
            .ok_or(WebhooksError::EndpointNotFound)
    }

    /// Every endpoint (scoped: of the owner), by id.
    ///
    /// # Errors
    ///
    /// A database failure.
    pub async fn endpoints(&self) -> Result<Vec<OutboundEndpoint>, WebhooksError> {
        Ok(self.query()?.order_by(OutboundEndpoint::id).get().await?)
    }

    /// Queues one event for one endpoint (idempotent with an `id`).
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or as the action fails.
    pub async fn send(
        &self,
        endpoint: &OutboundEndpoint,
        event_type: &str,
        payload: Value,
        id: Option<&str>,
    ) -> Result<OutboundDelivery, WebhooksError> {
        self.guard(endpoint)?;
        self.api.send(endpoint, event_type, payload, id).await
    }

    /// Queues a `webhook.ping` test event, whatever the endpoint subscribes to.
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or as the action fails.
    pub async fn ping(&self, endpoint: &OutboundEndpoint) -> Result<OutboundDelivery, WebhooksError> {
        self.guard(endpoint)?;
        self.api.ping(endpoint).await
    }

    /// Sends a finished delivery again (same `webhook-id`, a new series of attempts).
    ///
    /// # Errors
    ///
    /// Another owner's (or a deleted) endpoint, or as the action fails.
    pub async fn redeliver(&self, delivery: OutboundDelivery) -> Result<OutboundDelivery, WebhooksError> {
        self.endpoint_of(&delivery).await?;
        self.api.redeliver(delivery).await
    }

    /// After an outage: sends every failed delivery of the endpoint again (created since
    /// `since`; with `include_cancelled`, the ones its disable cancelled too).
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or as the action fails.
    pub async fn redeliver_failed(
        &self,
        endpoint: &OutboundEndpoint,
        since: Option<Timestamp>,
        include_cancelled: bool,
    ) -> Result<RedeliveryResult, WebhooksError> {
        self.guard(endpoint)?;
        self.api.redeliver_failed(endpoint, since, include_cancelled).await
    }

    /// The sweep (what `webhooks:retry` runs).
    ///
    /// # Errors
    ///
    /// A queue or a database failure.
    pub async fn dispatch_due(&self) -> Result<u64, WebhooksError> {
        self.api.dispatch_due().await
    }

    /// The deliveries of `endpoint`, or of every endpoint (scoped: of the owner).
    ///
    /// # Errors
    ///
    /// Another owner's endpoint, or a database failure.
    pub async fn deliveries(
        &self,
        endpoint: Option<&OutboundEndpoint>,
    ) -> Result<Builder<OutboundDelivery>, WebhooksError> {
        let query = OutboundDelivery::not_trashed();
        if let Some(endpoint) = endpoint {
            self.guard(endpoint)?;
            return Ok(query.filter(OutboundDelivery::endpoint_id.eq(endpoint.id)));
        }
        if self.owner.is_none() {
            return Ok(query);
        }
        let ids: Vec<crate::ids::WebhookId> = self.query()?.pluck(OutboundEndpoint::id).await?;
        Ok(query.filter(OutboundDelivery::endpoint_id.is_in(ids)))
    }

    /// A delivery's attempts, by series and number.
    ///
    /// # Errors
    ///
    /// Another owner's (or a deleted) endpoint, or a database failure.
    pub async fn attempts(&self, delivery: &OutboundDelivery) -> Result<Vec<OutboundAttempt>, WebhooksError> {
        self.endpoint_of(delivery).await?;
        Ok(OutboundAttempt::query()
            .filter(OutboundAttempt::delivery_id.eq(delivery.id))
            .filter(OutboundAttempt::deleted_at.is_null())
            .order_by(OutboundAttempt::series)
            .order_by(OutboundAttempt::number)
            .get()
            .await?)
    }
}

/// Everything scoped to one owner.
#[derive(Clone)]
pub struct OwnerWebhooks<'a> {
    api: &'a dyn WebhooksApi,
    owner: ModelRef,
}

impl std::fmt::Debug for OwnerWebhooks<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("OwnerWebhooks")
            .field("owner", &self.owner)
            .finish_non_exhaustive()
    }
}

impl<'a> OwnerWebhooks<'a> {
    pub(crate) const fn new(api: &'a dyn WebhooksApi, owner: ModelRef) -> Self {
        Self { api, owner }
    }

    /// The owner's inbound endpoints.
    #[must_use]
    pub fn inbound(&self) -> InboundWebhooks<'a> {
        InboundWebhooks::new(self.api, Some(self.owner.clone()))
    }

    /// The owner's outbound endpoints.
    #[must_use]
    pub fn outbound(&self) -> OutboundWebhooks<'a> {
        OutboundWebhooks::new(self.api, Some(self.owner.clone()))
    }

    /// Queues one event for every subscribed endpoint of the owner.
    ///
    /// # Errors
    ///
    /// As [`BroadcastWebhook`](crate::actions::outbound::BroadcastWebhook) fails.
    pub async fn broadcast(&self, event_type: &str, payload: Value) -> Result<Vec<OutboundDelivery>, WebhooksError> {
        self.api.broadcast(event_type, payload, Some(&self.owner)).await
    }

    /// The owner.
    #[must_use]
    pub const fn owner(&self) -> &ModelRef {
        &self.owner
    }
}
