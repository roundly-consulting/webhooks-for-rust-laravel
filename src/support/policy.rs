//! The destination policy every outbound endpoint is judged by, and URL judging on save.

use safe_fetch_for_rust_laravel::{DestinationPolicy, RedirectPolicy, SafeFetchError, safe_fetch, urls};

use crate::config::WebhooksConfig;
use crate::error::WebhooksError;
use crate::schemes::DefaultScheme;

/// The host's safe-fetch policy with its blocks kept and its carve-outs (private hosts, allowed
/// ranges, a host allowlist) dropped (they were set up for the host's own fetches, not tenant
/// endpoints), then the package's own `WEBHOOKS_SSRF_*` / `WEBHOOKS_OUTBOUND_*` settings.
pub(crate) async fn policy(config: &WebhooksConfig) -> Result<DestinationPolicy, WebhooksError> {
    let guard = safe_fetch().await?;
    build(guard.policy().map_err(invalid)?, config).map_err(invalid)
}

fn invalid(error: impl std::fmt::Display) -> WebhooksError {
    WebhooksError::InvalidConfiguration(error.to_string())
}

fn build(base: DestinationPolicy, config: &WebhooksConfig) -> Result<DestinationPolicy, SafeFetchError> {
    let redirects = if config.follow_redirects {
        RedirectPolicy::method_preserving(
            u8::try_from(config.max_redirects.get()).unwrap_or(10),
            [DefaultScheme::ID, DefaultScheme::TIMESTAMP, DefaultScheme::SIGNATURE],
        )?
    } else {
        RedirectPolicy::none()
    };
    let policy = base
        .without_host_allowlist()
        .without_private_hosts()
        .without_allowed_ranges()
        .block_app_hosts(config.block_app_hosts)
        .app_hosts(WebhooksConfig::list(&config.app_hosts))?
        .block_hosts(WebhooksConfig::list(&config.blocked_hosts))?
        .block_ranges(WebhooksConfig::list(&config.blocked_ranges))?
        .allow_ranges(WebhooksConfig::list(&config.allowed_ranges))?
        .ports(config.ports())?
        .max_response_bytes(u64::try_from(config.max_response_bytes.get()).ok())?
        .redirects(redirects);
    let policy = if config.allow_http {
        policy.allow_http()
    } else {
        policy.https_only()
    };
    let allowed = WebhooksConfig::list(&config.allowed_hosts);
    if allowed.is_empty() {
        Ok(policy)
    } else {
        Ok(policy.allow_hosts(allowed)?)
    }
}

/// An outbound endpoint URL as stored: canonical, and its host (kept in clear for listings).
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct JudgedUrl {
    pub url: String,
    pub host: String,
}

impl std::fmt::Debug for JudgedUrl {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("JudgedUrl")
            .field("host", &self.host)
            .finish_non_exhaustive()
    }
}

/// Judges an outbound URL when it is saved: every rule plus the DNS lookup
/// (`WEBHOOKS_OUTBOUND_VERIFY_ON_SAVE`), or every rule but the lookup. Every attempt is judged
/// again in full: DNS can change.
pub(crate) async fn judge(url: &str, config: &WebhooksConfig) -> Result<JudgedUrl, WebhooksError> {
    if url.len() > 2048 {
        return Err(WebhooksError::InvalidUrl);
    }
    if !config.ssrf_enabled {
        let canonical = urls::canonicalise(url).map_err(|_| WebhooksError::InvalidUrl)?;
        let allowed = canonical.scheme() == "https" || (canonical.scheme() == "http" && config.allow_http);
        if !allowed {
            return Err(WebhooksError::InvalidUrl);
        }
        return Ok(JudgedUrl {
            url: canonical.to_string(),
            host: canonical.host().to_owned(),
        });
    }
    let policy = policy(config).await?;
    let guard = safe_fetch().await?;
    if config.verify_on_save {
        let vetted = guard
            .vet(url, Some(&policy))
            .await
            .map_err(|error| WebhooksError::blocked(&error))?;
        return Ok(JudgedUrl {
            url: vetted.url().to_owned(),
            host: vetted.host().to_owned(),
        });
    }
    let canonical = guard
        .precheck(url, Some(&policy))
        .await
        .map_err(|error| WebhooksError::blocked(&error))?;
    Ok(JudgedUrl {
        url: canonical.to_string(),
        host: canonical.host().to_owned(),
    })
}
