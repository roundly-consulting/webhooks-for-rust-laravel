//! Secret rotation: previous ← current, current ← new, previous expires at the grace end.

use laravel::time::Timestamp;

use crate::config::WebhooksConfig;
use crate::enums::SecretEncoding;
use crate::error::WebhooksError;
use crate::support::{clock, secrets};

/// A checked rotation: now, when the grace ends and the new secret.
#[derive(Clone)]
pub(crate) struct Rotation {
    pub now: Timestamp,
    pub grace_ends_at: Timestamp,
    pub secret: String,
}

impl std::fmt::Debug for Rotation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Rotation")
            .field("now", &self.now)
            .field("grace_ends_at", &self.grace_ends_at)
            .finish_non_exhaustive()
    }
}

impl Rotation {
    /// Checks the grace (default `WEBHOOKS_SECRET_GRACE`) and makes (or imports) the new secret.
    pub(crate) fn plan(
        config: &WebhooksConfig,
        grace: Option<Timestamp>,
        secret: Option<&str>,
        encoding: SecretEncoding,
    ) -> Result<Self, WebhooksError> {
        let now = clock::now();
        let grace_ends_at = grace.map_or_else(|| clock::plus(now, config.grace_seconds.get()), clock::whole);
        if grace_ends_at < clock::plus(now, -1) {
            return Err(WebhooksError::GraceInThePast);
        }
        if grace_ends_at.as_second() - now.as_second() > config.max_grace_seconds.get() {
            return Err(WebhooksError::GraceTooLong {
                seconds: config.max_grace_seconds.get(),
            });
        }
        let secret = match secret {
            Some(secret) => secrets::imported(secret, encoding)?,
            None => secrets::generate(config)?,
        };
        Ok(Self {
            now,
            grace_ends_at,
            secret,
        })
    }

    /// The previous secret to keep: the current one while the grace lasts.
    pub(crate) fn previous(&self, current: Option<&str>) -> Option<String> {
        current
            .filter(|current| !current.is_empty() && self.grace_ends_at > self.now)
            .map(str::to_owned)
    }

    /// When the previous secret expires, while the grace lasts.
    pub(crate) fn previous_expires_at(&self) -> Option<Timestamp> {
        (self.grace_ends_at > self.now).then_some(self.grace_ends_at)
    }
}
