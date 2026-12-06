//! The `webhook_outbound_deliveries` row: one event for one receiver.

use laravel::db::Builder;
use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;

use crate::enums::{AttemptError, OutboundStatus};
use crate::models::OutboundEndpoint;
use crate::support::keys::ID_PREFIX;

/// One event for one receiver: the exact body sent (stored encrypted unless turned off), its
/// attempt bookkeeping and the dispatch token the delivering job claims it with.
#[model(table = "webhook_outbound_deliveries")]
pub struct OutboundDelivery {
    /// The key.
    pub id: crate::ids::WebhookId,
    /// The public id (a ULID); the wire id is `msg_` + it.
    pub public_id: String,
    /// The endpoint.
    pub endpoint_id: crate::ids::WebhookId,
    /// The event type.
    pub event_type: String,
    /// The stored body (`enc:` / `raw:`); read it with [`OutboundDelivery::body`].
    #[serde(skip)]
    pub body: Option<String>,
    /// The body size.
    pub body_bytes: i64,
    /// The body's SHA-256.
    pub body_digest: String,
    /// When retention removed the body.
    pub payload_pruned_at: Option<Timestamp>,
    /// Where it stands.
    pub status: OutboundStatus,
    /// Attempts in the current series.
    #[default]
    pub attempts: i64,
    /// The series (a redelivery starts a new one).
    #[default]
    pub series: i64,
    /// Attempts a series may take.
    pub max_attempts: i64,
    /// When the next attempt is due.
    pub next_attempt_at: Option<Timestamp>,
    /// Until when a worker holds it.
    pub claimed_until: Option<Timestamp>,
    /// The token of the job allowed to claim it.
    #[serde(skip)]
    pub dispatch_token: Option<String>,
    /// When its job was dispatched.
    pub dispatched_at: Option<Timestamp>,
    /// When the sweep counts that job lost.
    pub redispatch_at: Option<Timestamp>,
    /// The last attempt.
    pub last_attempt_at: Option<Timestamp>,
    /// Succeeded.
    pub succeeded_at: Option<Timestamp>,
    /// Failed for good.
    pub failed_at: Option<Timestamp>,
    /// The last response status.
    pub last_response_status: Option<i64>,
    /// The last attempt's duration.
    pub last_duration_ms: Option<i64>,
    /// The last failure's code.
    pub last_error_code: Option<AttemptError>,
    /// The last failure's summary.
    pub last_error_message: Option<String>,
    /// Created.
    pub created_at: Option<Timestamp>,
    /// Updated.
    pub updated_at: Option<Timestamp>,
    /// Soft-deleted.
    pub deleted_at: Option<Timestamp>,

    /// The endpoint.
    #[belongs_to]
    pub endpoint: BelongsTo<OutboundEndpoint>,
}

impl OutboundDelivery {
    /// Rows that aren't soft-deleted.
    pub fn not_trashed() -> Builder<Self> {
        Self::query().filter(Self::deleted_at.is_null())
    }

    /// The `webhook-id` receivers dedupe on: the same on every attempt and every redelivery.
    #[must_use]
    pub fn webhook_id(&self) -> String {
        format!("{ID_PREFIX}{}", self.public_id)
    }

    /// The exact body sent; `None` once pruned or when unreadable.
    #[must_use]
    pub fn sent_body(&self) -> Option<String> {
        crate::support::stored::read(self.body.as_deref())
    }
}

/// The factory of [`OutboundDelivery`] rows.
#[factory(OutboundDelivery)]
pub struct OutboundDeliveryFactory;

impl OutboundDeliveryFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<OutboundDelivery> {
        let config = crate::config::WebhooksConfig::current();
        let body = r#"{"type":"invoice.paid","timestamp":"2026-11-08T12:00:00Z","data":{"invoice":42}}"#;
        create!(OutboundDelivery {
            public_id: crate::support::keys::ulid().unwrap_or_default(),
            endpoint: OutboundEndpoint::factory(),
            event_type: "invoice.paid",
            body: crate::support::stored::write(body, &config).ok(),
            body_bytes: i64::try_from(body.len()).unwrap_or(0),
            body_digest: "0".repeat(64),
            status: OutboundStatus::Succeeded,
            attempts: 1_i64,
            series: 1_i64,
            max_attempts: 8_i64,
            succeeded_at: Some(crate::support::clock::now()),
        })
    }
}
