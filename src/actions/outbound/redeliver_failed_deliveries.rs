//! Sends an endpoint's failed deliveries again.

use crate::ids::page_by_id;
use laravel::time::Timestamp;

use super::RedeliverWebhook;
use crate::data::RedeliveryResult;
use crate::enums::OutboundStatus;
use crate::error::WebhooksError;
use crate::models::{OutboundDelivery, OutboundEndpoint};

const CHUNK: u64 = 200;

/// Sends every failed delivery of an endpoint again (optionally only those created since a
/// time, optionally the cancelled ones too). Deliveries whose body retention removed are skipped
/// and counted.
#[derive(Debug, Clone, Copy, Default)]
pub struct RedeliverFailedDeliveries;

impl RedeliverFailedDeliveries {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// [`WebhooksError::EndpointDisabled`], a queue or a database failure.
    pub async fn execute(
        &self,
        endpoint: &OutboundEndpoint,
        since: Option<Timestamp>,
        include_cancelled: bool,
    ) -> Result<RedeliveryResult, WebhooksError> {
        if !endpoint.enabled || endpoint.trashed() {
            return Err(WebhooksError::EndpointDisabled);
        }
        let (mut queued, mut skipped_pruned) = (0_u64, 0_u64);
        let mut after = None;
        loop {
            let deliveries = page_by_id!(
                OutboundDelivery,
                Self::candidates(endpoint, since, include_cancelled),
                after,
                CHUNK
            )?;
            let Some(tail) = deliveries.last().map(|delivery| delivery.id) else {
                break;
            };
            after = Some(tail);
            for delivery in deliveries {
                if RedeliverWebhook::pruned(&delivery) {
                    skipped_pruned += 1;
                    continue;
                }
                match RedeliverWebhook.execute(delivery).await {
                    // Another redelivery took the row since this page was read.
                    Err(WebhooksError::DeliveryInProgress) => {}
                    other => {
                        other?;
                        queued += 1;
                    }
                }
            }
        }
        Ok(RedeliveryResult { queued, skipped_pruned })
    }

    /// The deliveries a bulk redelivery takes (shared with the fake).
    pub(crate) fn candidates(
        endpoint: &OutboundEndpoint,
        since: Option<Timestamp>,
        include_cancelled: bool,
    ) -> laravel::db::Builder<OutboundDelivery> {
        let statuses = if include_cancelled {
            vec![OutboundStatus::Failed, OutboundStatus::Cancelled]
        } else {
            vec![OutboundStatus::Failed]
        };
        let query = OutboundDelivery::not_trashed()
            .filter(OutboundDelivery::endpoint_id.eq(endpoint.id))
            .filter(OutboundDelivery::status.is_in(statuses));
        match since {
            Some(since) => query.filter(OutboundDelivery::created_at.ge(since)),
            None => query,
        }
    }
}
