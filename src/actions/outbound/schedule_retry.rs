//! Schedules an outbound delivery's next attempt.

use laravel::model::update;
use laravel::time::Timestamp;

use crate::config::WebhooksConfig;
use crate::enums::OutboundStatus;
use crate::error::WebhooksError;
use crate::models::OutboundDelivery;
use crate::support::{clock, queues};

/// Puts the delivery back to `retrying` for `delay` seconds. A delay the queue can hold
/// (`WEBHOOKS_QUEUE_MAX_DELAY`) is dispatched delayed; a longer one waits for the sweep.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ScheduleRetry;

impl ScheduleRetry {
    pub(crate) async fn execute(
        &self,
        delivery: &mut OutboundDelivery,
        delay: i64,
    ) -> Result<Timestamp, WebhooksError> {
        let config = WebhooksConfig::current();
        let next = clock::plus(clock::now(), delay);
        update!(delivery {
            status: OutboundStatus::Retrying,
            next_attempt_at: Some(next),
            claimed_until: None::<Timestamp>,
            dispatch_token: None::<String>,
        })
        .await?;
        if delay <= config.max_delay.get() {
            queues::outbound(delivery, delay, None, &config).await?;
        }
        Ok(next)
    }
}
