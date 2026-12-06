//! Cancels an endpoint's waiting deliveries.

use laravel::model::update;

use crate::enums::OutboundStatus;
use crate::error::WebhooksError;
use crate::models::OutboundDelivery;

/// Cancels every pending or retrying delivery of an endpoint (one being sent finishes).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct CancelPendingDeliveries;

impl CancelPendingDeliveries {
    pub(crate) async fn execute(&self, endpoint_id: crate::ids::WebhookId) -> Result<u64, WebhooksError> {
        Ok(update!(OutboundDelivery::not_trashed()
            .filter(OutboundDelivery::endpoint_id.eq(endpoint_id))
            .filter(OutboundDelivery::status.is_in([OutboundStatus::Pending, OutboundStatus::Retrying])) {
            status: OutboundStatus::Cancelled,
            dispatch_token: None::<String>,
            next_attempt_at: None::<laravel::time::Timestamp>,
        })
        .await?)
    }
}
