//! The outbound retry delay: exponential (or a fixed schedule), jittered, `Retry-After` honoured.

use std::sync::Arc;

use http_client_rate_limits_for_rust_laravel::{RandomRandomizer, Randomizer};

use crate::config::WebhooksConfig;

/// Computes retry delays.
#[derive(Debug, Clone)]
pub(crate) struct Backoff {
    randomizer: Arc<dyn Randomizer>,
}

impl Backoff {
    /// With the container's randomizer, else the CSPRNG.
    pub(crate) async fn resolve() -> Self {
        let randomizer: Arc<dyn Randomizer> =
            match package_toolkit_for_rust_laravel::app::resolve::<dyn Randomizer>().await {
                Ok(bound) => bound.into(),
                Err(_) => Arc::new(RandomRandomizer),
            };
        Self { randomizer }
    }

    /// With `randomizer`.
    #[cfg(test)]
    pub(crate) fn with(randomizer: Arc<dyn Randomizer>) -> Self {
        Self { randomizer }
    }

    /// Seconds before the attempt after `failed_attempt`.
    pub(crate) fn delay(&self, config: &WebhooksConfig, failed_attempt: i64, retry_after: Option<i64>) -> i64 {
        let n = failed_attempt.max(1);
        let base = if let Some(schedule) = config.schedule() {
            let index = usize::try_from(n.min(i64::try_from(schedule.len()).unwrap_or(i64::MAX)) - 1).unwrap_or(0);
            schedule.get(index).copied().unwrap_or(1)
        } else {
            let (mut base, multiplier, cap) = (
                config.retry_base.get(),
                config.retry_multiplier.get(),
                config.retry_cap.get(),
            );
            let mut i = 1;
            while i < n && base < cap {
                base = base.saturating_mul(multiplier);
                i += 1;
            }
            base.min(cap)
        };
        let permille = config.jitter_permille.get();
        let jitter = if permille == 0 {
            0
        } else {
            self.randomizer.between(-permille, permille).clamp(-permille, permille)
        };
        let mut delay = (base.saturating_mul(1000 + jitter) / 1000).max(1);
        if let Some(after) = retry_after.filter(|after| *after > 0) {
            delay = delay.max(after.min(config.max_retry_after.get()));
        }
        delay
    }
}
