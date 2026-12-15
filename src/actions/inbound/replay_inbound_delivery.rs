//! Runs an inbound delivery's handler again.

use laravel::model::update;

use crate::config::WebhooksConfig;
use crate::enums::InboundStatus;
use crate::error::WebhooksError;
use crate::models::InboundDelivery;
use crate::support::{clock, queues};

/// Seconds on top of the handler's time budget before a `processing` run counts as lost.
const LOST_AFTER_SLACK: i64 = 90;

/// Runs an inbound delivery's handler again with its stored payload, flagged as a replay (the
/// next run number). A run still in progress is refused, unless it has been `processing` longer
/// than a handler attempt can take (its worker died); a job that can't be queued leaves the
/// delivery as it was.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReplayInboundDelivery;

impl ReplayInboundDelivery {
    /// Runs it.
    ///
    /// # Errors
    ///
    /// [`WebhooksError::PayloadPruned`], [`WebhooksError::DeliveryInProgress`], a queue or a
    /// database failure.
    pub async fn execute(&self, mut delivery: InboundDelivery) -> Result<InboundDelivery, WebhooksError> {
        let config = WebhooksConfig::current();
        Self::assert_replayable(&delivery, &config)?;
        let (runs, status, queued_at) = (delivery.runs, delivery.status, delivery.queued_at);
        // Only the row as the caller saw it: from a stale copy, the run number would go back to
        // one already finished and its job would never run the handler.
        let replayed = update!(InboundDelivery::not_trashed()
            .filter(InboundDelivery::id.eq(delivery.id))
            .filter(InboundDelivery::runs.eq(runs))
            .filter(InboundDelivery::status.eq(status)) {
            runs: runs + 1,
            status: InboundStatus::Queued,
            queued_at: Some(clock::now()),
        })
        .await?;
        if replayed != 1 {
            return Err(WebhooksError::DeliveryInProgress);
        }
        delivery.runs = runs + 1;
        if let Err(error) = queues::inbound(&delivery, true, &config).await {
            // Never stranded in `queued` with no job behind it.
            update!(InboundDelivery::query()
                .filter(InboundDelivery::id.eq(delivery.id))
                .filter(InboundDelivery::runs.eq(runs + 1))
                .filter(InboundDelivery::status.eq(InboundStatus::Queued)) {
                runs: runs,
                status: status,
                queued_at: queued_at,
            })
            .await?;
            return Err(error);
        }
        Ok(InboundDelivery::query()
            .filter(InboundDelivery::id.eq(delivery.id))
            .first()
            .await?
            .unwrap_or(delivery))
    }

    /// The checks a replay makes before queuing anything (shared with the fake).
    pub(crate) fn assert_replayable(delivery: &InboundDelivery, config: &WebhooksConfig) -> Result<(), WebhooksError> {
        if delivery.payload_pruned_at.is_some() || delivery.decoded_payload().is_none() {
            return Err(WebhooksError::PayloadPruned);
        }
        if delivery.status == InboundStatus::Processing && !Self::lost(delivery, config) {
            return Err(WebhooksError::DeliveryInProgress);
        }
        Ok(())
    }

    fn lost(delivery: &InboundDelivery, config: &WebhooksConfig) -> bool {
        let backoff = config.handler_backoff_seconds().into_iter().max().unwrap_or(0);
        let budget = config.handler_timeout.get() + 30 + backoff + LOST_AFTER_SLACK;
        delivery
            .processing_started_at
            .is_some_and(|started| clock::plus(started, budget) < clock::now())
    }
}
