//! At most once per key: sentinel's idempotent run, as the PHP twin's `Idempotent` job
//! middleware uses it.

use std::sync::Arc;

use sentinel_for_rust_laravel::enums::IdempotencyRejection;
use sentinel_for_rust_laravel::idempotency::{self, IdempotentCall};
use sentinel_for_rust_laravel::{SentinelConfig, SentinelError};

use crate::error::WebhooksError;

/// The least a duplicate waits while the first run is in flight.
const RELEASE_AFTER: u64 = 10;

/// The scope every package key lives in.
const SCOPE: &str = "webhooks";

/// What became of a keyed run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Ran {
    /// The work ran and finished.
    Finished,
    /// The work ran but did not finish (released or failed itself): the key is given back.
    Unfinished,
    /// A run under the key already finished: nothing ran.
    Duplicate,
    /// A run under the key is still in flight: release for this many seconds.
    InProgress(u64),
}

#[derive(Debug, thiserror::Error)]
#[error("the job did not complete")]
struct NotCompleted;

/// Runs `work` at most once per `key` (scope `webhooks`), holding the key for `lease` seconds.
/// `work` answers whether it finished; an error gives the key back too.
pub(crate) async fn once<F>(key: &str, lease: i64, work: F) -> Result<Ran, WebhooksError>
where
    F: AsyncFnOnce() -> Result<bool, WebhooksError>,
{
    let config = SentinelConfig::current();
    let lease = lease.clamp(config.idempotency.lock_seconds.clamp(1, 86_400), 86_400);
    let call = IdempotentCall::new(key, SCOPE).lease(lease);
    let result = idempotency::run(&config, &call, async || match work().await {
        Ok(true) => Ok(()),
        Ok(false) => Err(SentinelError::Framework(Arc::new(laravel::Error::from(NotCompleted)))),
        Err(error) => Err(SentinelError::Framework(Arc::new(laravel::Error::from(error)))),
    })
    .await;
    match result {
        Ok(result) if result.replayed => Ok(Ran::Duplicate),
        Ok(_) => Ok(Ran::Finished),
        Err(SentinelError::Idempotency {
            rejection: IdempotencyRejection::InProgress,
            retry_after,
        }) => Ok(Ran::InProgress(retry_after.unwrap_or(1).max(RELEASE_AFTER))),
        Err(SentinelError::Framework(error)) => {
            if error.downcast_ref::<NotCompleted>().is_some() {
                return Ok(Ran::Unfinished);
            }
            match error.downcast_ref::<WebhooksError>() {
                Some(error) => Err(error.clone()),
                None => Err(WebhooksError::Sentinel(SentinelError::Framework(error))),
            }
        }
        Err(error) => Err(WebhooksError::Sentinel(error)),
    }
}

/// Runs `work` once per `key` in `scope`, fingerprinted, its result kept `ttl` seconds: a repeat
/// gets the first result back (`true` = replayed).
pub(crate) async fn run_value<T, F>(
    key: &str,
    scope: &str,
    fingerprint: &str,
    ttl: i64,
    work: F,
) -> Result<(T, bool), WebhooksError>
where
    T: serde::Serialize + serde::de::DeserializeOwned,
    F: AsyncFnOnce() -> Result<T, WebhooksError>,
{
    let config = SentinelConfig::current();
    let call = IdempotentCall::new(key, scope).fingerprint(fingerprint).ttl(ttl);
    let result = idempotency::run(&config, &call, async || {
        work()
            .await
            .map_err(|error| SentinelError::Framework(Arc::new(laravel::Error::from(error))))
    })
    .await;
    match result {
        Ok(result) => Ok((result.value, result.replayed)),
        Err(SentinelError::Framework(error)) => match error.downcast_ref::<WebhooksError>() {
            Some(error) => Err(error.clone()),
            None => Err(WebhooksError::Sentinel(SentinelError::Framework(error))),
        },
        Err(error) => Err(WebhooksError::Sentinel(error)),
    }
}
