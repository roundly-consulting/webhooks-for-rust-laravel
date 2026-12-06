//! The package's events, with the PHP twin's names and payloads. They are dispatched at once,
//! like the PHP events (which don't wait for a commit).

use laravel::event::Event;
use laravel::time::Timestamp;

use crate::enums::{Direction, DisableReason, RejectionReason};
use crate::handlers::InboundWebhook;
use crate::models::{InboundDelivery, OutboundAttempt, OutboundDelivery, OutboundEndpoint};

/// A verified delivery is being processed, on the queue, before the endpoint's handler runs.
/// The payload is sanitized and untrusted. Fired on every attempt of a run.
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct WebhookReceived {
    /// What the handler receives.
    pub webhook: InboundWebhook,
}

/// An inbound request was refused (its signature, size, content type, rate or replay).
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct WebhookRejected {
    /// The endpoint.
    pub endpoint_id: crate::ids::WebhookId,
    /// Why.
    pub reason: RejectionReason,
    /// The status answered.
    pub status: u16,
    /// The sender's address.
    pub ip: Option<String>,
    /// The sender's `User-Agent`.
    pub user_agent: Option<String>,
}

/// An inbound delivery's processing failed for good (`handler_failed`, `endpoint_deleted`,
/// `payload_pruned`).
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct WebhookProcessingFailed {
    /// The delivery.
    pub delivery: InboundDelivery,
    /// The failure code.
    pub error_code: String,
}

/// An outbound delivery succeeded.
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct DeliverySucceeded {
    /// The delivery.
    pub delivery: OutboundDelivery,
    /// The attempt.
    pub attempt: OutboundAttempt,
}

/// An outbound attempt failed: `final` when the delivery gave up, else the next attempt's time.
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct DeliveryFailed {
    /// The delivery.
    pub delivery: OutboundDelivery,
    /// The attempt.
    pub attempt: OutboundAttempt,
    /// Whether the delivery gave up.
    pub r#final: bool,
    /// When the next attempt runs.
    pub next_attempt_at: Option<Timestamp>,
}

/// An outbound endpoint was disabled (by hand, after consecutive failures, or on a `410`).
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct EndpointDisabled {
    /// The endpoint.
    pub endpoint: OutboundEndpoint,
    /// Why.
    pub reason: DisableReason,
}

/// An endpoint's secret was rotated.
#[derive(Debug, Clone, Event)]
#[event(at_dispatch)]
pub struct EndpointSecretRotated {
    /// The endpoint's id.
    pub endpoint_id: crate::ids::WebhookId,
    /// Inbound or outbound.
    pub direction: Direction,
    /// When the previous secret stops working.
    pub grace_ends_at: Timestamp,
}

/// Dispatches `event`, reporting (never failing on) a listener error.
pub(crate) async fn fire<E: Send + Sync + 'static>(event: E) {
    if let Err(error) = laravel::event::dispatch(event).await {
        laravel::report(error);
    }
}
