//! The `webhook_inbound_deliveries` row: one verified delivery.

use laravel::db::Builder;
use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;
use serde_json::{Value, json};

use crate::enums::{InboundStatus, SecretSlot};
use crate::models::InboundEndpoint;

/// One verified delivery: its stored payload (encrypted unless turned off), the allowlisted
/// headers and its processing state.
#[model(table = "webhook_inbound_deliveries")]
pub struct InboundDelivery {
    /// The key.
    pub id: crate::ids::WebhookId,
    /// The public id (a ULID).
    pub public_id: String,
    /// The endpoint.
    pub endpoint_id: crate::ids::WebhookId,
    /// The dedupe key.
    pub idempotency_key: String,
    /// The sender's own id, when it sent one.
    pub external_id: Option<String>,
    /// The event type, when the payload names one.
    pub event_type: Option<String>,
    /// Where it stands.
    pub status: InboundStatus,
    /// The stored request headers.
    pub headers: Option<Value>,
    /// The stored payload (`enc:` / `raw:`); read it with [`InboundDelivery::payload`].
    #[serde(skip)]
    pub payload: Option<String>,
    /// The body size.
    pub payload_bytes: i64,
    /// The body's SHA-256.
    pub payload_digest: String,
    /// When retention removed the payload.
    pub payload_pruned_at: Option<Timestamp>,
    /// Which secret verified it.
    pub signature_slot: Option<SecretSlot>,
    /// Received.
    pub received_at: Timestamp,
    /// Queued.
    pub queued_at: Option<Timestamp>,
    /// The current run started.
    pub processing_started_at: Option<Timestamp>,
    /// Processed.
    pub processed_at: Option<Timestamp>,
    /// Failed for good.
    pub failed_at: Option<Timestamp>,
    /// Runs (a replay starts a new one).
    #[default]
    pub runs: i64,
    /// Handler attempts in the current run.
    #[default]
    pub attempts: i64,
    /// The last handler run's duration.
    pub duration_ms: Option<i64>,
    /// The last failure's code.
    pub last_error_code: Option<String>,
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
    pub endpoint: BelongsTo<InboundEndpoint>,
}

impl InboundDelivery {
    /// Rows that aren't soft-deleted.
    pub fn not_trashed() -> Builder<Self> {
        Self::query().filter(Self::deleted_at.is_null())
    }

    /// The decoded payload; `None` once pruned or when unreadable.
    #[must_use]
    pub fn decoded_payload(&self) -> Option<Value> {
        let json = crate::support::stored::read(self.payload.as_deref())?;
        crate::support::json::decode_stored(json.as_bytes())
    }

    /// The stored headers.
    #[must_use]
    pub fn stored_headers(&self) -> Vec<(String, String)> {
        super::string_map(self.headers.as_ref())
    }
}

/// The factory of [`InboundDelivery`] rows.
#[factory(InboundDelivery)]
pub struct InboundDeliveryFactory;

impl InboundDeliveryFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<InboundDelivery> {
        let config = crate::config::WebhooksConfig::current();
        let payload = json!({"type": "invoice.paid", "data": {"id": fake.number(1_i64..=99_999_999)}});
        let json = crate::support::json::encode(&payload);
        let now = crate::support::clock::now();
        create!(InboundDelivery {
            public_id: crate::support::keys::ulid().unwrap_or_default(),
            endpoint: InboundEndpoint::factory(),
            idempotency_key: format!("msg_{}", crate::support::keys::ulid().unwrap_or_default()),
            external_id: None::<String>,
            event_type: Some("invoice.paid"),
            status: InboundStatus::Processed,
            headers: Some(json!({"content-type": "application/json"})),
            payload: crate::support::stored::write(&json, &config).ok(),
            payload_bytes: i64::try_from(json.len()).unwrap_or(0),
            payload_digest: "0".repeat(64),
            signature_slot: Some(SecretSlot::Current),
            received_at: now,
            queued_at: Some(now),
            processed_at: Some(now),
        })
    }
}
