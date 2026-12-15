//! The sweep.

use crate::ids::page_by_id;
use laravel::model::{create, update};
use laravel::time::Timestamp;

use super::RecordEndpointFailure;
use crate::config::WebhooksConfig;
use crate::enums::{AttemptError, InboundStatus, OutboundStatus};
use crate::error::WebhooksError;
use crate::events::{DeliveryFailed, fire};
use crate::models::{InboundDelivery, OutboundAttempt, OutboundDelivery, OutboundEndpoint};
use crate::support::{clock, committed, queues};

const CHUNK: u64 = 200;

/// The longest a re-dispatched job is given before the sweep tries again (seconds).
const MAX_PATIENCE: i64 = 3600;

/// The sweep (`webhooks:retry`, scheduled every minute): records attempts whose worker died
/// (`worker_lost`), dispatches due retries and jobs that went missing (at most
/// `WEBHOOKS_SWEEP_BATCH` per run), and queues inbound deliveries the queue never took.
#[derive(Debug, Clone, Copy, Default)]
pub struct DispatchDueDeliveries;

impl DispatchDueDeliveries {
    /// Runs it; returns how many jobs it dispatched.
    ///
    /// # Errors
    ///
    /// A queue or a database failure.
    pub async fn execute(&self) -> Result<u64, WebhooksError> {
        let config = WebhooksConfig::current();
        self.recover_lost_attempts().await?;
        Ok(self.dispatch_outbound(&config).await? + self.requeue_inbound(&config).await?)
    }

    async fn dispatch_outbound(&self, config: &WebhooksConfig) -> Result<u64, WebhooksError> {
        let now = clock::now();
        let batch = u64::try_from(config.sweep_batch.get()).unwrap_or(1);
        let mut count = 0_u64;
        let unclaimed = OutboundDelivery::claimed_until.is_null() | OutboundDelivery::claimed_until.lt(now);
        let due = OutboundDelivery::dispatch_token.is_null()
            & (OutboundDelivery::next_attempt_at.is_null() | OutboundDelivery::next_attempt_at.le(now));
        let lost = OutboundDelivery::dispatch_token.is_not_null() & OutboundDelivery::redispatch_at.le(now);
        let mut after = None;
        'pages: loop {
            let deliveries = page_by_id!(
                OutboundDelivery,
                OutboundDelivery::not_trashed()
                    .filter(OutboundDelivery::status.is_in([OutboundStatus::Pending, OutboundStatus::Retrying]))
                    .filter(unclaimed.clone())
                    .filter(due.clone() | lost.clone()),
                after,
                CHUNK.min(batch)
            )?;
            let Some(tail) = deliveries.last().map(|delivery| delivery.id) else {
                break;
            };
            after = Some(tail);
            for mut delivery in deliveries {
                if count >= batch {
                    break 'pages;
                }
                let patience = patience(&delivery, now, config);
                queues::outbound(&mut delivery, 0, patience, config).await?;
                count += 1;
            }
            if count >= batch {
                break;
            }
        }
        Ok(count)
    }

    /// A `sending` row whose claim expired: the worker died mid-attempt.
    async fn recover_lost_attempts(&self) -> Result<(), WebhooksError> {
        let now = clock::now();
        let mut after = None;
        loop {
            let deliveries = page_by_id!(
                OutboundDelivery,
                OutboundDelivery::not_trashed()
                    .filter(OutboundDelivery::status.eq(OutboundStatus::Sending))
                    .filter(OutboundDelivery::claimed_until.lt(now)),
                after,
                CHUNK
            )?;
            let Some(tail) = deliveries.last().map(|delivery| delivery.id) else {
                break;
            };
            after = Some(tail);
            for delivery in deliveries {
                match Self::recover(delivery, now).await {
                    // Its worker (or a parallel sweep) recorded that attempt number first: the row
                    // is left to it, and the rest of the sweep still runs.
                    Err(error) if error.is_unique_violation() => laravel::report(laravel::Error::from(error)),
                    other => other?,
                }
            }
        }
        Ok(())
    }

    /// Claims one lost row (only as it was read: still `sending`, its claim expired, the same
    /// series, attempt count and dispatch token) and records its `worker_lost` attempt, both in
    /// one transaction. A row something else moved on is skipped.
    async fn recover(delivery: OutboundDelivery, now: Timestamp) -> Result<(), WebhooksError> {
        let number = delivery.attempts + 1;
        let last = number >= delivery.max_attempts;
        let read = delivery;
        let recovered = committed::transaction(async move || {
            let mut query = OutboundDelivery::not_trashed()
                .filter(OutboundDelivery::id.eq(read.id))
                .filter(OutboundDelivery::status.eq(OutboundStatus::Sending))
                .filter(OutboundDelivery::claimed_until.lt(now))
                .filter(OutboundDelivery::series.eq(read.series))
                .filter(OutboundDelivery::attempts.eq(read.attempts));
            query = match read.dispatch_token.clone() {
                Some(token) => query.filter(OutboundDelivery::dispatch_token.eq(token)),
                None => query.filter(OutboundDelivery::dispatch_token.is_null()),
            };
            let claimed = update!(query {
                attempts: number,
                status: if last {
                    OutboundStatus::Failed
                } else {
                    OutboundStatus::Retrying
                },
                failed_at: last.then_some(now),
                last_error_code: Some(AttemptError::WorkerLost),
                last_error_message: Some(AttemptError::WorkerLost.as_str().to_owned()),
                claimed_until: None::<Timestamp>,
                dispatch_token: None::<String>,
                next_attempt_at: (!last).then_some(now),
            })
            .await?;
            if claimed != 1 {
                return Ok(None);
            }
            let attempt = create!(OutboundAttempt {
                delivery_id: read.id,
                series: read.series,
                number: number,
                manual: read.series > 1,
                started_at: read.claimed_until.unwrap_or(now),
                error_code: Some(AttemptError::WorkerLost),
                error_message: Some(AttemptError::WorkerLost.as_str().to_owned()),
            })
            .await?;
            let delivery = OutboundDelivery::query()
                .filter(OutboundDelivery::id.eq(read.id))
                .first()
                .await?;
            Ok(delivery.map(|delivery| (delivery, attempt)))
        })
        .await?;
        let Some((delivery, attempt)) = recovered else {
            return Ok(());
        };
        // A lost last attempt ends the delivery like any other final failure.
        fire(DeliveryFailed {
            delivery: delivery.clone(),
            attempt,
            r#final: last,
            next_attempt_at: (!last).then_some(now),
        })
        .await;
        if last
            && let Some(mut endpoint) = OutboundEndpoint::not_trashed()
                .filter(OutboundEndpoint::id.eq(delivery.endpoint_id))
                .first()
                .await?
        {
            RecordEndpointFailure.execute(&mut endpoint).await?;
        }
        Ok(())
    }

    async fn requeue_inbound(&self, config: &WebhooksConfig) -> Result<u64, WebhooksError> {
        let before = clock::plus(clock::now(), -config.inbound_requeue_after.get());
        let mut count = 0;
        let mut after = None;
        loop {
            let deliveries = page_by_id!(
                InboundDelivery,
                InboundDelivery::not_trashed()
                    .filter(InboundDelivery::status.eq(InboundStatus::Received))
                    .filter(InboundDelivery::queued_at.is_null())
                    .filter(InboundDelivery::received_at.le(before)),
                after,
                CHUNK
            )?;
            let Some(tail) = deliveries.last().map(|delivery| delivery.id) else {
                break;
            };
            after = Some(tail);
            for delivery in deliveries {
                queues::inbound(&delivery, false, config).await?;
                queues::mark_queued(delivery.id).await?;
                count += 1;
            }
        }
        Ok(count)
    }
}

/// How long a fresh job may wait: a job that went unclaimed since its dispatch may only be late
/// behind a backlog, so its copy gets twice that wait (capped); a row that was not dispatched
/// gets the configured `WEBHOOKS_OUTBOUND_REQUEUE_AFTER`.
fn patience(delivery: &OutboundDelivery, now: Timestamp, config: &WebhooksConfig) -> Option<i64> {
    let dispatched = delivery.dispatch_token.as_ref().and(delivery.dispatched_at)?;
    let waited = (now.as_second() - dispatched.as_second()).abs();
    Some(MAX_PATIENCE.min(config.outbound_requeue_after.get().max(2 * waited)))
}
