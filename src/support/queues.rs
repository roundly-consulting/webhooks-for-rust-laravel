//! Puts the package's jobs on the configured connection and queues. Every outbound dispatch
//! writes a fresh dispatch token first: the job claims the row with it, so a superseded or
//! duplicated job finds nothing to do.

use laravel::model::update;
use laravel::time::ToSpan;

use crate::config::WebhooksConfig;
use crate::enums::InboundStatus;
use crate::error::WebhooksError;
use crate::jobs::{DeliverWebhook, ProcessInboundDelivery};
use crate::models::{InboundDelivery, OutboundDelivery};
use crate::support::{clock, keys};

/// Queues an inbound delivery's processing.
pub(crate) async fn inbound(
    delivery: &InboundDelivery,
    replay: bool,
    config: &WebhooksConfig,
) -> Result<(), WebhooksError> {
    let job = ProcessInboundDelivery {
        delivery_id: delivery.id,
        run: delivery.runs,
        replay,
    };
    let mut pending = job.dispatch();
    if let Some(connection) = config.connection() {
        pending = pending.on_connection(connection);
    }
    if let Some(queue) = config.inbound_queue_name() {
        pending = pending.on_queue(queue);
    }
    pending.await?;
    Ok(())
}

/// Marks a received delivery queued (conditional: on a sync queue the job already moved the
/// status on).
pub(crate) async fn mark_queued(delivery_id: crate::ids::WebhookId) -> Result<(), WebhooksError> {
    update!(InboundDelivery::not_trashed().filter(InboundDelivery::id.eq(delivery_id)) {
        queued_at: Some(clock::now()),
    })
    .await?;
    update!(InboundDelivery::not_trashed()
        .filter(InboundDelivery::id.eq(delivery_id))
        .filter(InboundDelivery::status.eq(InboundStatus::Received)) {
        status: InboundStatus::Queued,
    })
    .await?;
    Ok(())
}

/// Dispatches the delivery's next attempt (after `delay` seconds), after the current transaction
/// commits. Unclaimed `patience` seconds after it is due (default `WEBHOOKS_OUTBOUND_REQUEUE_AFTER`),
/// the sweep counts the job lost and dispatches it again.
pub(crate) async fn outbound(
    delivery: &mut OutboundDelivery,
    delay: i64,
    patience: Option<i64>,
    config: &WebhooksConfig,
) -> Result<(), WebhooksError> {
    let token = keys::ulid()?.to_ascii_lowercase();
    let now = clock::now();
    let patience = patience.unwrap_or_else(|| config.outbound_requeue_after.get());
    update!(delivery {
        dispatch_token: Some(token.clone()),
        dispatched_at: Some(now),
        redispatch_at: Some(clock::plus(now, delay + patience)),
    })
    .await?;
    let job = DeliverWebhook {
        delivery_id: delivery.id,
        dispatch_token: token,
    };
    let mut pending = job.dispatch();
    if let Some(connection) = config.connection() {
        pending = pending.on_connection(connection);
    }
    if let Some(queue) = config.outbound_queue_name() {
        pending = pending.on_queue(queue);
    }
    if delay > 0 {
        pending = pending.delay(delay.seconds());
    }
    pending.await?;
    Ok(())
}
