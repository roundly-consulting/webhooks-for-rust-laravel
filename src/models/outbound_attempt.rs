//! The `webhook_outbound_attempts` row: one HTTP attempt.

use laravel::model::{BelongsTo, Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;

use crate::enums::AttemptError;
use crate::models::OutboundDelivery;

/// One HTTP attempt: its outcome, a capped excerpt of the answer and the address it went to.
#[model(table = "webhook_outbound_attempts")]
pub struct OutboundAttempt {
    /// The key.
    pub id: crate::ids::WebhookId,
    /// The delivery.
    pub delivery_id: crate::ids::WebhookId,
    /// The delivery's series.
    pub series: i64,
    /// The attempt's number in the series.
    pub number: i64,
    /// Whether a person started it.
    #[default]
    pub manual: bool,
    /// Started.
    pub started_at: Timestamp,
    /// How long it took.
    pub duration_ms: Option<i64>,
    /// The response status.
    pub response_status: Option<i64>,
    /// An excerpt of the answer.
    pub response_body: Option<String>,
    /// Whether the excerpt was cut.
    #[default]
    pub response_truncated: bool,
    /// The receiver's `Retry-After`.
    pub retry_after_seconds: Option<i64>,
    /// The address it connected to.
    pub remote_address: Option<String>,
    /// The failure's code.
    pub error_code: Option<AttemptError>,
    /// The failure's summary.
    pub error_message: Option<String>,
    /// When the next attempt was scheduled.
    pub next_attempt_at: Option<Timestamp>,
    /// Created.
    pub created_at: Option<Timestamp>,
    /// Updated.
    pub updated_at: Option<Timestamp>,
    /// Soft-deleted.
    pub deleted_at: Option<Timestamp>,

    /// The delivery.
    #[belongs_to]
    pub delivery: BelongsTo<OutboundDelivery>,
}

/// The factory of [`OutboundAttempt`] rows.
#[factory(OutboundAttempt)]
pub struct OutboundAttemptFactory;

impl OutboundAttemptFactory {
    fn definition(_fake: &mut Faker) -> impl IntoCreate<OutboundAttempt> {
        create!(OutboundAttempt {
            delivery: OutboundDelivery::factory(),
            series: 1_i64,
            number: 1_i64,
            manual: false,
            started_at: crate::support::clock::now(),
            duration_ms: Some(12_i64),
            response_status: Some(200_i64),
            response_truncated: false,
        })
    }
}
