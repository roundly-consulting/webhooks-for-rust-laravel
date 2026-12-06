//! A test double for the package's API: records sends, broadcasts, redeliveries, replays,
//! rotations and disables, and queues nothing. Endpoint management still runs for real (on the
//! test database), so a test can create the endpoints it sends to.

use std::sync::Mutex;

use laravel::http::{Request, Response};
use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::async_trait;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use serde_json::{Value, json};

use crate::actions::inbound::ReplayInboundDelivery;
use crate::actions::outbound::{BroadcastWebhook, PingEndpoint, RedeliverFailedDeliveries, RedeliverWebhook};
use crate::config::WebhooksConfig;
use crate::contract::WebhooksApi;
use crate::data::{
    self, CreatedInboundEndpoint, CreatedOutboundEndpoint, InboundEndpointChanges, OutboundEndpointChanges,
    PruneOptions, PruneResult, RedeliveryResult, RotatedSecret,
};
use crate::enums::OutboundStatus;
use crate::error::WebhooksError;
use crate::manager::WebhooksManager;
use crate::models::{InboundDelivery, InboundEndpoint, OutboundDelivery, OutboundEndpoint};
use crate::schemes::VerifiedWebhook;
use crate::support::{event_types, keys, outbound, stored};

/// One delivery the fake recorded (a send, a ping or one target of a broadcast).
#[derive(Debug, Clone)]
pub struct SentWebhook {
    /// The endpoint.
    pub endpoint: OutboundEndpoint,
    /// The event type.
    pub event_type: String,
    /// The payload: the envelope's `data` (or the whole body without an envelope).
    pub payload: Value,
    /// The exact body production would have sent.
    pub body: String,
    /// Whether a broadcast sent it.
    pub broadcast: bool,
    /// The endpoint's owner.
    pub owner: Option<ModelRef>,
    /// The `webhook-id` (`msg_…`).
    pub webhook_id: String,
}

/// One `broadcast()` call the fake recorded.
#[derive(Debug, Clone, PartialEq)]
pub struct RecordedBroadcast {
    /// The event type.
    pub event_type: String,
    /// The owner it was scoped to (none: the ownerless endpoints).
    pub owner: Option<ModelRef>,
    /// The payload.
    pub payload: Value,
}

/// Which deliveries an `assert_sent*` matches: an endpoint, an event type alone, or a closure.
pub enum Sent<'a> {
    /// Sent to this endpoint (optionally of this type).
    To(&'a OutboundEndpoint),
    /// Of this event type, to any endpoint.
    Type(&'a str),
    /// Matching the closure.
    Matching(Box<dyn Fn(&SentWebhook) -> bool + 'a>),
}

impl<'a> From<&'a OutboundEndpoint> for Sent<'a> {
    fn from(endpoint: &'a OutboundEndpoint) -> Self {
        Self::To(endpoint)
    }
}

impl<'a> From<&'a str> for Sent<'a> {
    fn from(event_type: &'a str) -> Self {
        Self::Type(event_type)
    }
}

/// An endpoint either way, for the rotation and disable asserts.
#[derive(Debug, Clone, PartialEq, Eq)]
enum EndpointKey {
    Inbound(crate::ids::WebhookId),
    Outbound(crate::ids::WebhookId),
}

/// An inbound or outbound endpoint.
pub trait AnyEndpoint {
    #[doc(hidden)]
    fn endpoint_key(&self) -> (bool, crate::ids::WebhookId);
}

impl AnyEndpoint for InboundEndpoint {
    fn endpoint_key(&self) -> (bool, crate::ids::WebhookId) {
        (true, self.id)
    }
}

impl AnyEndpoint for OutboundEndpoint {
    fn endpoint_key(&self) -> (bool, crate::ids::WebhookId) {
        (false, self.id)
    }
}

fn key_of(endpoint: &impl AnyEndpoint) -> EndpointKey {
    match endpoint.endpoint_key() {
        (true, id) => EndpointKey::Inbound(id),
        (false, id) => EndpointKey::Outbound(id),
    }
}

#[derive(Debug, Default)]
struct Records {
    sent: Vec<SentWebhook>,
    broadcasts: Vec<RecordedBroadcast>,
    redelivered: Vec<OutboundDelivery>,
    bulk_redelivered: Vec<crate::ids::WebhookId>,
    replayed: Vec<InboundDelivery>,
    rotated: Vec<EndpointKey>,
    disabled: Vec<EndpointKey>,
}

/// The package's API, faked: swap it in with
/// `app.swap_as(Arc::new(WebhooksFake::default()) as Arc<dyn WebhooksApi>)`.
///
/// ```no_run
/// # use std::sync::Arc;
/// # use laravel::testing::prelude::*;
/// # use webhooks_for_rust_laravel::models::OutboundEndpoint;
/// # use webhooks_for_rust_laravel::{WebhooksApi, WebhooksFake};
/// # fn demo(app: &Application, endpoint: &OutboundEndpoint) {
/// let fake = Arc::new(WebhooksFake::default());
/// app.swap_as(fake.clone() as Arc<dyn WebhooksApi>);
/// // … run the code under test …
/// fake.assert_sent(endpoint, Some("invoice.paid"), None);
/// # }
/// ```
#[derive(Debug, Default)]
pub struct WebhooksFake {
    real: WebhooksManager,
    records: Mutex<Records>,
}

fn describe(event_type: Option<&str>) -> String {
    event_type.map_or_else(String::new, |event_type| format!(" of [{event_type}]"))
}

impl WebhooksFake {
    fn with<T>(&self, work: impl FnOnce(&mut Records) -> T) -> T {
        let mut records = self.records.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        work(&mut records)
    }

    /// Every recorded delivery.
    #[must_use]
    pub fn sent(&self) -> Vec<SentWebhook> {
        self.with(|records| records.sent.clone())
    }

    /// Every recorded `broadcast()` call.
    #[must_use]
    pub fn broadcasts(&self) -> Vec<RecordedBroadcast> {
        self.with(|records| records.broadcasts.clone())
    }

    /// Every delivery handed to `redeliver()`.
    #[must_use]
    pub fn redelivered(&self) -> Vec<OutboundDelivery> {
        self.with(|records| records.redelivered.clone())
    }

    /// Every delivery handed to `replay()`.
    #[must_use]
    pub fn replayed(&self) -> Vec<InboundDelivery> {
        self.with(|records| records.replayed.clone())
    }

    fn matching<'a>(
        &self,
        target: &Sent<'a>,
        event_type: Option<&str>,
        payload: Option<&dyn Fn(&Value) -> bool>,
    ) -> usize {
        self.with(|records| {
            records
                .sent
                .iter()
                .filter(|sent| match target {
                    Sent::To(endpoint) => sent.endpoint.id == endpoint.id,
                    Sent::Type(_) => true,
                    Sent::Matching(matches) => matches(sent),
                })
                .filter(|sent| event_type.is_none_or(|event_type| sent.event_type == event_type))
                .filter(|sent| payload.is_none_or(|matches| matches(&sent.payload)))
                .count()
        })
    }

    fn event_type<'a>(target: &Sent<'a>, event_type: Option<&'a str>) -> Option<&'a str> {
        match target {
            Sent::Type(event_type) => Some(event_type),
            _ => event_type,
        }
    }

    /// Asserts a matching delivery was recorded. `target` is an endpoint, an event type, or
    /// [`Sent::Matching`].
    ///
    /// # Panics
    ///
    /// When none matched.
    pub fn assert_sent<'a>(
        &self,
        target: impl Into<Sent<'a>>,
        event_type: Option<&'a str>,
        payload: Option<&dyn Fn(&Value) -> bool>,
    ) {
        let target = target.into();
        let event_type = Self::event_type(&target, event_type);
        assert!(
            self.matching(&target, event_type, payload) > 0,
            "Expected a webhook to be sent{}, but none matched.",
            describe(event_type)
        );
    }

    /// Asserts exactly `times` matching deliveries were recorded.
    ///
    /// # Panics
    ///
    /// When the count differs.
    pub fn assert_sent_times<'a>(
        &self,
        times: usize,
        target: impl Into<Sent<'a>>,
        event_type: Option<&'a str>,
        payload: Option<&dyn Fn(&Value) -> bool>,
    ) {
        let target = target.into();
        let event_type = Self::event_type(&target, event_type);
        let count = self.matching(&target, event_type, payload);
        assert_eq!(
            count,
            times,
            "Expected {times} matching webhook(s) to be sent{}, but {count} were.",
            describe(event_type)
        );
    }

    /// Asserts no matching delivery was recorded.
    ///
    /// # Panics
    ///
    /// When one was.
    pub fn assert_not_sent<'a>(
        &self,
        target: impl Into<Sent<'a>>,
        event_type: Option<&'a str>,
        payload: Option<&dyn Fn(&Value) -> bool>,
    ) {
        let target = target.into();
        let event_type = Self::event_type(&target, event_type);
        let count = self.matching(&target, event_type, payload);
        assert_eq!(
            count,
            0,
            "Expected no matching webhook to be sent{}, but {count} were.",
            describe(event_type)
        );
    }

    /// Asserts nothing was sent.
    ///
    /// # Panics
    ///
    /// When something was.
    pub fn assert_nothing_sent(&self) {
        let count = self.with(|records| records.sent.len());
        assert_eq!(count, 0, "Expected no webhook to be sent, but {count} were.");
    }

    fn broadcasts_of(
        &self,
        event_type: &str,
        owner: Option<&ModelRef>,
        payload: Option<&dyn Fn(&Value) -> bool>,
    ) -> usize {
        self.with(|records| {
            records
                .broadcasts
                .iter()
                .filter(|broadcast| broadcast.event_type == event_type)
                .filter(|broadcast| owner.is_none_or(|owner| broadcast.owner.as_ref() == Some(owner)))
                .filter(|broadcast| payload.is_none_or(|matches| matches(&broadcast.payload)))
                .count()
        })
    }

    /// Asserts a `broadcast()` of the type (for the owner, when given; with a matching payload,
    /// when given).
    ///
    /// # Panics
    ///
    /// When none matched.
    pub fn assert_broadcast(
        &self,
        event_type: &str,
        owner: Option<&ModelRef>,
        payload: Option<&dyn Fn(&Value) -> bool>,
    ) {
        assert!(
            self.broadcasts_of(event_type, owner, payload) > 0,
            "Expected [{event_type}] to be broadcast, but it was not."
        );
    }

    /// Asserts exactly `times` matching broadcasts.
    ///
    /// # Panics
    ///
    /// When the count differs.
    pub fn assert_broadcast_times(
        &self,
        times: usize,
        event_type: &str,
        owner: Option<&ModelRef>,
        payload: Option<&dyn Fn(&Value) -> bool>,
    ) {
        let count = self.broadcasts_of(event_type, owner, payload);
        assert_eq!(
            count, times,
            "Expected [{event_type}] to be broadcast {times} time(s), but it was {count}."
        );
    }

    /// Asserts the type was not broadcast (for the owner, when given).
    ///
    /// # Panics
    ///
    /// When it was.
    pub fn assert_not_broadcast(&self, event_type: &str, owner: Option<&ModelRef>) {
        let count = self.broadcasts_of(event_type, owner, None);
        assert_eq!(
            count, 0,
            "Expected [{event_type}] not to be broadcast, but it was {count} time(s)."
        );
    }

    /// Asserts nothing was broadcast.
    ///
    /// # Panics
    ///
    /// When something was.
    pub fn assert_nothing_broadcast(&self) {
        let count = self.with(|records| records.broadcasts.len());
        assert_eq!(
            count, 0,
            "Expected nothing to be broadcast, but {count} broadcast(s) were."
        );
    }

    /// Asserts the delivery was handed to `redeliver()`.
    ///
    /// # Panics
    ///
    /// When it was not.
    pub fn assert_redelivered(&self, delivery: &OutboundDelivery) {
        let found = self.with(|records| records.redelivered.iter().any(|recorded| recorded.id == delivery.id));
        assert!(found, "Expected the delivery to be redelivered, but it was not.");
    }

    /// Asserts the endpoint was handed to `redeliver_failed()`.
    ///
    /// # Panics
    ///
    /// When it was not.
    pub fn assert_failed_redelivered(&self, endpoint: &OutboundEndpoint) {
        let found = self.with(|records| records.bulk_redelivered.contains(&endpoint.id));
        assert!(
            found,
            "Expected the endpoint's failed deliveries to be redelivered, but they were not."
        );
    }

    /// Asserts nothing was redelivered.
    ///
    /// # Panics
    ///
    /// When something was.
    pub fn assert_nothing_redelivered(&self) {
        let count = self.with(|records| records.redelivered.len() + records.bulk_redelivered.len());
        assert_eq!(
            count, 0,
            "Expected nothing to be redelivered, but {count} redelivery(ies) were."
        );
    }

    /// Asserts the delivery was handed to `replay()`.
    ///
    /// # Panics
    ///
    /// When it was not.
    pub fn assert_replayed(&self, delivery: &InboundDelivery) {
        let found = self.with(|records| records.replayed.iter().any(|recorded| recorded.id == delivery.id));
        assert!(found, "Expected the delivery to be replayed, but it was not.");
    }

    /// Asserts nothing was replayed.
    ///
    /// # Panics
    ///
    /// When something was.
    pub fn assert_nothing_replayed(&self) {
        let count = self.with(|records| records.replayed.len());
        assert_eq!(count, 0, "Expected nothing to be replayed, but {count} replay(s) were.");
    }

    fn recorded(list: &[EndpointKey], endpoint: &impl AnyEndpoint) -> bool {
        list.contains(&key_of(endpoint))
    }

    /// Asserts the endpoint's secret was rotated.
    ///
    /// # Panics
    ///
    /// When it was not.
    pub fn assert_secret_rotated(&self, endpoint: &impl AnyEndpoint) {
        let found = self.with(|records| Self::recorded(&records.rotated, endpoint));
        assert!(found, "Expected the endpoint's secret to be rotated, but it was not.");
    }

    /// Asserts the endpoint's secret was not rotated.
    ///
    /// # Panics
    ///
    /// When it was.
    pub fn assert_secret_not_rotated(&self, endpoint: &impl AnyEndpoint) {
        let found = self.with(|records| Self::recorded(&records.rotated, endpoint));
        assert!(!found, "Expected the endpoint's secret not to be rotated, but it was.");
    }

    /// Asserts no secret was rotated.
    ///
    /// # Panics
    ///
    /// When one was.
    pub fn assert_no_secrets_rotated(&self) {
        let count = self.with(|records| records.rotated.len());
        assert_eq!(count, 0, "Expected no secret to be rotated, but {count} were.");
    }

    /// Asserts the endpoint was disabled.
    ///
    /// # Panics
    ///
    /// When it was not.
    pub fn assert_endpoint_disabled(&self, endpoint: &impl AnyEndpoint) {
        let found = self.with(|records| Self::recorded(&records.disabled, endpoint));
        assert!(found, "Expected the endpoint to be disabled, but it was not.");
    }

    /// Asserts the endpoint was not disabled.
    ///
    /// # Panics
    ///
    /// When it was.
    pub fn assert_endpoint_not_disabled(&self, endpoint: &impl AnyEndpoint) {
        let found = self.with(|records| Self::recorded(&records.disabled, endpoint));
        assert!(!found, "Expected the endpoint not to be disabled, but it was.");
    }

    /// Asserts no endpoint was disabled.
    ///
    /// # Panics
    ///
    /// When one was.
    pub fn assert_no_endpoints_disabled(&self) {
        let count = self.with(|records| records.disabled.len());
        assert_eq!(count, 0, "Expected no endpoint to be disabled, but {count} were.");
    }

    fn record_body(
        &self,
        endpoint: &OutboundEndpoint,
        event_type: &str,
        body: &str,
        broadcast: bool,
        id: Option<&str>,
    ) -> Result<OutboundDelivery, WebhooksError> {
        let config = WebhooksConfig::current();
        let decoded: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        let payload = if config.envelope {
            decoded.get("data").cloned().unwrap_or_else(|| json!([]))
        } else {
            decoded
        };
        let public_id = keys::public_id(endpoint.id, id)?;
        self.with(|records| {
            records.sent.push(SentWebhook {
                endpoint: endpoint.clone(),
                event_type: event_type.to_owned(),
                payload,
                body: body.to_owned(),
                broadcast,
                owner: endpoint.owner(),
                webhook_id: format!("{}{public_id}", keys::ID_PREFIX),
            });
        });
        Ok(pending(endpoint, event_type, body, public_id, &config))
    }
}

/// An unsaved delivery as production would have queued it.
fn pending(
    endpoint: &OutboundEndpoint,
    event_type: &str,
    body: &str,
    public_id: String,
    config: &WebhooksConfig,
) -> OutboundDelivery {
    OutboundDelivery {
        id: crate::ids::WebhookId::default(),
        public_id,
        endpoint_id: endpoint.id,
        event_type: event_type.to_owned(),
        body: stored::write(body, config).ok(),
        body_bytes: i64::try_from(body.len()).unwrap_or(i64::MAX),
        body_digest: keys::sha256(body),
        payload_pruned_at: None,
        status: OutboundStatus::Pending,
        attempts: 0,
        series: 1,
        max_attempts: config.max_attempts.get(),
        next_attempt_at: None,
        claimed_until: None,
        dispatch_token: None,
        dispatched_at: None,
        redispatch_at: None,
        last_attempt_at: None,
        succeeded_at: None,
        failed_at: None,
        last_response_status: None,
        last_duration_ms: None,
        last_error_code: None,
        last_error_message: None,
        created_at: None,
        updated_at: None,
        deleted_at: None,
        endpoint: laravel::model::BelongsTo::default(),
        __connection: laravel::model::__Connection::default(),
    }
}

#[async_trait]
impl WebhooksApi for WebhooksFake {
    async fn send(
        &self,
        endpoint: &OutboundEndpoint,
        event_type: &str,
        payload: Value,
        id: Option<&str>,
    ) -> Result<OutboundDelivery, WebhooksError> {
        let config = WebhooksConfig::current();
        // An idempotent repeat (of a send under this fake, or of a delivery already stored)
        // returns the first delivery before anything is validated, and records nothing.
        if let Some(id) = id {
            let public_id = keys::public_id(endpoint.id, Some(id))?;
            let webhook_id = format!("{}{public_id}", keys::ID_PREFIX);
            let first = self.with(|records| records.sent.iter().find(|sent| sent.webhook_id == webhook_id).cloned());
            if let Some(first) = first {
                return Ok(pending(
                    &first.endpoint,
                    &first.event_type,
                    &first.body,
                    public_id,
                    &config,
                ));
            }
            if let Some(stored) = outbound::existing(&public_id).await? {
                return Ok(stored);
            }
        }
        let body = outbound::body(endpoint, event_type, payload, &config)?;
        self.record_body(endpoint, event_type, &body, false, id)
    }

    async fn broadcast(
        &self,
        event_type: &str,
        payload: Value,
        owner: Option<&ModelRef>,
    ) -> Result<Vec<OutboundDelivery>, WebhooksError> {
        let config = WebhooksConfig::current();
        event_types::assert_sendable(event_type, &config)?;
        self.with(|records| {
            records.broadcasts.push(RecordedBroadcast {
                event_type: event_type.to_owned(),
                owner: owner.cloned(),
                payload: payload.clone(),
            });
        });
        let mut deliveries = Vec::new();
        for endpoint in BroadcastWebhook::targets(event_type, owner).await? {
            let body = outbound::body(&endpoint, event_type, payload.clone(), &config)?;
            deliveries.push(self.record_body(&endpoint, event_type, &body, true, None)?);
        }
        Ok(deliveries)
    }

    async fn prune(&self, options: PruneOptions) -> Result<PruneResult, WebhooksError> {
        self.real.prune(options).await
    }

    async fn create_inbound_endpoint(
        &self,
        input: data::CreateInboundEndpoint,
    ) -> Result<CreatedInboundEndpoint, WebhooksError> {
        self.real.create_inbound_endpoint(input).await
    }

    async fn update_inbound_endpoint(
        &self,
        endpoint: InboundEndpoint,
        changes: InboundEndpointChanges,
    ) -> Result<InboundEndpoint, WebhooksError> {
        self.real.update_inbound_endpoint(endpoint, changes).await
    }

    async fn set_inbound_endpoint_state(
        &self,
        endpoint: InboundEndpoint,
        enabled: bool,
    ) -> Result<InboundEndpoint, WebhooksError> {
        if !enabled {
            self.with(|records| records.disabled.push(key_of(&endpoint)));
        }
        self.real.set_inbound_endpoint_state(endpoint, enabled).await
    }

    async fn delete_inbound_endpoint(&self, endpoint: InboundEndpoint) -> Result<(), WebhooksError> {
        self.real.delete_inbound_endpoint(endpoint).await
    }

    async fn rotate_inbound_secret(
        &self,
        endpoint: &mut InboundEndpoint,
        grace: Option<Timestamp>,
        secret: Option<&str>,
    ) -> Result<RotatedSecret, WebhooksError> {
        let rotated = self.real.rotate_inbound_secret(endpoint, grace, secret).await?;
        self.with(|records| records.rotated.push(key_of(&*endpoint)));
        Ok(rotated)
    }

    async fn receive(&self, key: &str, request: Request) -> Result<Response, WebhooksError> {
        self.real.receive(key, request).await
    }

    async fn verify_inbound(
        &self,
        endpoint: &InboundEndpoint,
        request: Request,
    ) -> Result<VerifiedWebhook, WebhooksError> {
        self.real.verify_inbound(endpoint, request).await
    }

    async fn replay(&self, delivery: InboundDelivery) -> Result<InboundDelivery, WebhooksError> {
        ReplayInboundDelivery::assert_replayable(&delivery, &WebhooksConfig::current())?;
        self.with(|records| records.replayed.push(delivery.clone()));
        Ok(delivery)
    }

    async fn create_outbound_endpoint(
        &self,
        input: data::CreateOutboundEndpoint,
    ) -> Result<CreatedOutboundEndpoint, WebhooksError> {
        self.real.create_outbound_endpoint(input).await
    }

    async fn update_outbound_endpoint(
        &self,
        endpoint: OutboundEndpoint,
        changes: OutboundEndpointChanges,
    ) -> Result<OutboundEndpoint, WebhooksError> {
        self.real.update_outbound_endpoint(endpoint, changes).await
    }

    async fn set_outbound_endpoint_state(
        &self,
        endpoint: OutboundEndpoint,
        enabled: bool,
    ) -> Result<OutboundEndpoint, WebhooksError> {
        if !enabled {
            self.with(|records| records.disabled.push(key_of(&endpoint)));
        }
        self.real.set_outbound_endpoint_state(endpoint, enabled).await
    }

    async fn delete_outbound_endpoint(&self, endpoint: OutboundEndpoint) -> Result<(), WebhooksError> {
        self.real.delete_outbound_endpoint(endpoint).await
    }

    async fn rotate_outbound_secret(
        &self,
        endpoint: &mut OutboundEndpoint,
        grace: Option<Timestamp>,
    ) -> Result<RotatedSecret, WebhooksError> {
        let rotated = self.real.rotate_outbound_secret(endpoint, grace).await?;
        self.with(|records| records.rotated.push(key_of(&*endpoint)));
        Ok(rotated)
    }

    async fn redeliver(&self, delivery: OutboundDelivery) -> Result<OutboundDelivery, WebhooksError> {
        let endpoint = OutboundEndpoint::query()
            .filter(OutboundEndpoint::id.eq(delivery.endpoint_id))
            .first()
            .await?;
        RedeliverWebhook::assert_redeliverable(&delivery, endpoint.as_ref())?;
        self.with(|records| records.redelivered.push(delivery.clone()));
        Ok(delivery)
    }

    /// Recorded like a send of `webhook.ping`.
    async fn ping(&self, endpoint: &OutboundEndpoint) -> Result<OutboundDelivery, WebhooksError> {
        if !endpoint.enabled || endpoint.trashed() {
            return Err(WebhooksError::EndpointDisabled);
        }
        let body = outbound::encode(
            PingEndpoint::EVENT_TYPE,
            json!({ "ping": true }),
            &WebhooksConfig::current(),
        )?;
        self.record_body(endpoint, PingEndpoint::EVENT_TYPE, &body, false, None)
    }

    /// Recorded, nothing queued: the result counts what production would queue and skip.
    async fn redeliver_failed(
        &self,
        endpoint: &OutboundEndpoint,
        since: Option<Timestamp>,
        include_cancelled: bool,
    ) -> Result<RedeliveryResult, WebhooksError> {
        if !endpoint.enabled || endpoint.trashed() {
            return Err(WebhooksError::EndpointDisabled);
        }
        self.with(|records| records.bulk_redelivered.push(endpoint.id));
        let candidates = RedeliverFailedDeliveries::candidates(endpoint, since, include_cancelled)
            .get()
            .await?;
        let pruned = candidates
            .iter()
            .filter(|delivery| RedeliverWebhook::pruned(delivery))
            .count() as u64;
        Ok(RedeliveryResult {
            queued: candidates.len() as u64 - pruned,
            skipped_pruned: pruned,
        })
    }

    async fn dispatch_due(&self) -> Result<u64, WebhooksError> {
        Ok(0)
    }
}
