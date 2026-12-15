//! Sends a finished delivery again.

use laravel::model::update;
use laravel::time::Timestamp;

use crate::config::WebhooksConfig;
use crate::enums::OutboundStatus;
use crate::error::WebhooksError;
use crate::models::{OutboundDelivery, OutboundEndpoint};
use crate::support::queues;

/// Sends a finished delivery again as a new series of attempts (same body, same `webhook-id`;
/// its attempts are flagged manual).
#[derive(Debug, Clone, Copy, Default)]
pub struct RedeliverWebhook;

impl RedeliverWebhook {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// [`WebhooksError::DeliveryInProgress`], [`WebhooksError::PayloadPruned`],
    /// [`WebhooksError::EndpointDisabled`], a queue or a database failure.
    pub async fn execute(&self, mut delivery: OutboundDelivery) -> Result<OutboundDelivery, WebhooksError> {
        let endpoint = OutboundEndpoint::query()
            .filter(OutboundEndpoint::id.eq(delivery.endpoint_id))
            .first()
            .await?;
        Self::assert_redeliverable(&delivery, endpoint.as_ref())?;
        let config = WebhooksConfig::current();
        let series = delivery.series + 1;
        // Only the row as the caller saw it: a stale copy (or a racing redelivery) that the row
        // has moved on from would reset a series another job is recording into.
        let reset = update!(OutboundDelivery::not_trashed()
            .filter(OutboundDelivery::id.eq(delivery.id))
            .filter(OutboundDelivery::series.eq(delivery.series))
            .filter(OutboundDelivery::status.is_in([
                OutboundStatus::Succeeded,
                OutboundStatus::Failed,
                OutboundStatus::Cancelled,
            ])) {
            status: OutboundStatus::Pending,
            series: series,
            attempts: 0_i64,
            max_attempts: config.max_attempts.get(),
            next_attempt_at: None::<Timestamp>,
            claimed_until: None::<Timestamp>,
            succeeded_at: None::<Timestamp>,
            failed_at: None::<Timestamp>,
        })
        .await?;
        if reset != 1 {
            return Err(WebhooksError::DeliveryInProgress);
        }
        delivery = OutboundDelivery::query()
            .filter(OutboundDelivery::id.eq(delivery.id))
            .first()
            .await?
            .ok_or(WebhooksError::DeliveryInProgress)?;
        queues::outbound(&mut delivery, 0, None, &config).await?;
        Ok(delivery)
    }

    /// The checks a redelivery makes (shared with the fake).
    pub(crate) fn assert_redeliverable(
        delivery: &OutboundDelivery,
        endpoint: Option<&OutboundEndpoint>,
    ) -> Result<(), WebhooksError> {
        if matches!(
            delivery.status,
            OutboundStatus::Pending | OutboundStatus::Sending | OutboundStatus::Retrying
        ) {
            return Err(WebhooksError::DeliveryInProgress);
        }
        if Self::pruned(delivery) {
            return Err(WebhooksError::PayloadPruned);
        }
        match endpoint {
            Some(endpoint) if endpoint.enabled && !endpoint.trashed() => Ok(()),
            _ => Err(WebhooksError::EndpointDisabled),
        }
    }

    pub(crate) const fn pruned(delivery: &OutboundDelivery) -> bool {
        delivery.payload_pruned_at.is_some() || delivery.body.is_none()
    }
}
