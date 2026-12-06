//! The package's queued jobs.
//!
//! Their tries, backoff and timeout come from the configuration at run time (`laravel-rust` job
//! options are fixed per type), so the jobs count attempts and release themselves.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use laravel::queue::{Attempt, Queueable, job};
use laravel::time::ToSpan;

use crate::actions::inbound::ProcessInboundDelivery as Process;
use crate::actions::outbound::{AttemptDelivery, Delivered};
use crate::config::WebhooksConfig;
use crate::support::idempotent::{self, Ran};

/// A handler ran past `WEBHOOKS_INBOUND_HANDLER_TIMEOUT`.
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("The webhook handler timed out.")]
pub struct HandlerTimedOut;

/// A run that used up `WEBHOOKS_INBOUND_HANDLER_TRIES` (releases count, as in a PHP queue).
#[derive(Debug, Clone, Copy, thiserror::Error)]
#[error("The webhook handler ran out of tries.")]
pub struct MaxAttemptsExceeded;

/// Runs an inbound delivery's handler: at most once per delivery and run (a double dispatch, a
/// sender retry or the sweep re-queuing it all meet sentinel's idempotency). A replay opens the
/// next run.
#[derive(Debug, Clone, Queueable)]
pub struct ProcessInboundDelivery {
    /// The delivery.
    pub delivery_id: crate::ids::WebhookId,
    /// The run.
    pub run: i64,
    /// Whether this run is a replay.
    pub replay: bool,
}

#[job(name = "webhooks.process", tries = 100, timeout = 86_460.seconds())]
impl ProcessInboundDelivery {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let config = WebhooksConfig::current();
        let number = i64::from(attempt.number());
        // A sync queue never retries: its first failure is the last.
        let tries = config.handler_tries.get();
        let last = attempt.connection() == "sync" || number >= tries;
        // The job type's `tries` is fixed; the configured tries are enforced here, as the PHP
        // twin's `$tries`: releases count, and the `failed` hook records the delivery.
        if number > tries {
            let error = laravel::Error::from(MaxAttemptsExceeded);
            Process::fail(self.delivery_id, Some(&error), "handler_failed", Some(self.run)).await?;
            attempt.fail(error);
            return Ok(());
        }
        let timeout = config.handler_timeout.get();
        let key = format!("webhooks:in:{}:run:{}", crate::ids::text(self.delivery_id), self.run);
        let failed: Mutex<Option<laravel::Error>> = Mutex::new(None);
        let ran = idempotent::once(&key, timeout + 30, async || {
            let budget = Duration::from_secs(u64::try_from(timeout).unwrap_or(60));
            let error =
                match tokio::time::timeout(budget, Process.execute(self.delivery_id, self.run, self.replay, number))
                    .await
                {
                    Ok(Ok(())) => return Ok(true),
                    Ok(Err(error)) => error,
                    Err(_) => laravel::Error::from(HandlerTimedOut),
                };
            if !last {
                attempt.release(backoff(&config, number).seconds());
                // As a queue worker reports every failed try of the PHP twin's job.
                laravel::report(error);
                return Ok(false);
            }
            Process::fail(self.delivery_id, Some(&error), "handler_failed", Some(self.run)).await?;
            *failed.lock().unwrap_or_else(PoisonError::into_inner) = Some(error);
            Ok(false)
        })
        .await;
        let ran = match ran {
            Ok(ran) => ran,
            // A store or database error around the handler, on the last try: failed for good.
            Err(error) if last => {
                let error = laravel::Error::from(error);
                Process::fail(self.delivery_id, Some(&error), "handler_failed", Some(self.run)).await?;
                attempt.fail(error);
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        if let Ran::InProgress(seconds) = ran {
            attempt.release(i64::try_from(seconds).unwrap_or(10).seconds());
        }
        if let Some(error) = failed.lock().unwrap_or_else(PoisonError::into_inner).take() {
            attempt.fail(error);
        }
        Ok(())
    }

    /// Failed for good by the worker itself (a timeout, a panic): the run is recorded
    /// `handler_failed` and `WebhookProcessingFailed` fires. A run already failed above, processed,
    /// or replayed since is left alone, so the event fires once.
    async fn failed(self, error: &laravel::Error) -> laravel::Result<()> {
        Process::fail(self.delivery_id, Some(error), "handler_failed", Some(self.run)).await?;
        Ok(())
    }
}

/// The handler backoff before the retry after attempt `number` (the last entry repeats).
fn backoff(config: &WebhooksConfig, number: i64) -> i64 {
    let backoff = config.handler_backoff_seconds();
    let index = usize::try_from(number - 1).unwrap_or(0);
    backoff.get(index).or_else(|| backoff.last()).copied().unwrap_or(0)
}

/// One outbound attempt. Delivery attempts are counted in the database, not by the queue: a
/// throttle releases the job without using an attempt. An error before the row is claimed (the
/// database down) stops after three and hands the row to the sweep.
#[derive(Debug, Clone, Queueable)]
pub struct DeliverWebhook {
    /// The delivery.
    pub delivery_id: crate::ids::WebhookId,
    /// The token the job claims the row with.
    pub dispatch_token: String,
}

#[job(name = "webhooks.deliver", retry_for = 30.days(), max_errors = 3, timeout = 400.seconds())]
impl DeliverWebhook {
    async fn handle(self, attempt: &Attempt) -> laravel::Result<()> {
        let config = WebhooksConfig::current();
        // Only a queued job can be released; under `sync` a throttle parks the row instead.
        let parkable = attempt.connection() != "sync";
        let key = format!(
            "webhooks:out:{}:{}",
            crate::ids::text(self.delivery_id),
            self.dispatch_token
        );
        let released: Mutex<Option<i64>> = Mutex::new(None);
        let ran = idempotent::once(&key, config.total_timeout.get() + 20, async || {
            match Box::pin(AttemptDelivery.execute(self.delivery_id, &self.dispatch_token, parkable)).await? {
                Delivered::Done => Ok(true),
                // A throttle release ends the attempt cleanly and gives the key back.
                Delivered::Released(seconds) => {
                    *released.lock().unwrap_or_else(PoisonError::into_inner) = Some(seconds);
                    Ok(false)
                }
            }
        })
        .await?;
        if let Ran::InProgress(seconds) = ran {
            attempt.release(i64::try_from(seconds).unwrap_or(10).seconds());
        }
        if let Some(seconds) = released.lock().unwrap_or_else(PoisonError::into_inner).take() {
            attempt.release(seconds.seconds());
        }
        Ok(())
    }

    async fn failed(self, _error: &laravel::Error) -> laravel::Result<()> {
        AttemptDelivery::abandon(self.delivery_id, &self.dispatch_token).await?;
        Ok(())
    }
}
