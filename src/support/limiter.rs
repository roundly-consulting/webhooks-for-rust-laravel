//! The two inbound limiters (per endpoint + IP for refusals, per endpoint for verified
//! deliveries) on the configured cache store, as Laravel's fixed-window `RateLimiter` counts
//! them: a counter and a `:timer` key holding when the window ends.

use laravel::cache::Repository;
use laravel::time::SignedDuration;

use crate::config::WebhooksConfig;
use crate::error::WebhooksError;
use crate::support::clock;

const WINDOW: i64 = 60;

fn store(config: &WebhooksConfig) -> Result<Repository, WebhooksError> {
    let manager = laravel::cache::manager();
    match config.limiter_store() {
        Some(name) => manager.store(&name),
        None => manager.default_store(),
    }
    .map_err(WebhooksError::from)
}

fn window() -> SignedDuration {
    SignedDuration::from_secs(WINDOW)
}

fn rejection_key(endpoint_id: crate::ids::WebhookId, ip: &str) -> String {
    format!("webhooks:in:rej:{}:{ip}", crate::ids::text(endpoint_id))
}

fn delivery_key(endpoint_id: crate::ids::WebhookId) -> String {
    format!("webhooks:in:{}", crate::ids::text(endpoint_id))
}

/// Seconds to wait when the endpoint + IP is over its refusal limit.
pub(crate) async fn rejections_exhausted(
    config: &WebhooksConfig,
    endpoint_id: crate::ids::WebhookId,
    ip: &str,
) -> Result<Option<i64>, WebhooksError> {
    exhausted(
        config,
        &rejection_key(endpoint_id, ip),
        config.inbound_rejection_limit.get(),
    )
    .await
}

/// Counts one refusal.
pub(crate) async fn hit_rejection(
    config: &WebhooksConfig,
    endpoint_id: crate::ids::WebhookId,
    ip: &str,
) -> Result<(), WebhooksError> {
    hit(config, &rejection_key(endpoint_id, ip)).await
}

/// Seconds to wait when the endpoint is over its verified-delivery limit — checked without
/// spending anything, before the signature (a nonce verified only to be refused with 429 could
/// never be resent).
pub(crate) async fn deliveries_exhausted(
    config: &WebhooksConfig,
    endpoint_id: crate::ids::WebhookId,
    per_minute: i64,
) -> Result<Option<i64>, WebhooksError> {
    exhausted(config, &delivery_key(endpoint_id), per_minute).await
}

/// Counts one verified delivery.
pub(crate) async fn hit_delivery(
    config: &WebhooksConfig,
    endpoint_id: crate::ids::WebhookId,
) -> Result<(), WebhooksError> {
    hit(config, &delivery_key(endpoint_id)).await
}

/// True the first time in a window: whether to announce a rate-limited refusal.
pub(crate) async fn first_in_window(config: &WebhooksConfig, flag: &str) -> Result<bool, WebhooksError> {
    Ok(store(config)?
        .add(&format!("webhooks:in:announced:{flag}"), true, window())
        .await?)
}

async fn exhausted(config: &WebhooksConfig, key: &str, max: i64) -> Result<Option<i64>, WebhooksError> {
    let store = store(config)?;
    let attempts: i64 = store.get::<i64>(key).await?.unwrap_or(0);
    if attempts < max {
        return Ok(None);
    }
    let Some(available_at) = store.get::<i64>(&format!("{key}:timer")).await? else {
        store.forget(key).await?;
        return Ok(None);
    };
    Ok(Some((available_at - clock::now().as_second()).max(1)))
}

async fn hit(config: &WebhooksConfig, key: &str) -> Result<(), WebhooksError> {
    let store = store(config)?;
    store
        .add(&format!("{key}:timer"), clock::now().as_second() + WINDOW, window())
        .await?;
    store.increment_or_add(key, 1, window()).await?;
    Ok(())
}
