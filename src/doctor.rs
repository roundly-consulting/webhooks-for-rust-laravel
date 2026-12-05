//! `webhooks:doctor`'s checks.

use http_client_rate_limits_for_rust_laravel::{HttpClientRateLimitsConfig, StoreDriver};
use laravel::db;
use sentinel_for_rust_laravel::SentinelConfig;
use sentinel_for_rust_laravel::stores::KeyStores;

use crate::config::WebhooksConfig;
use crate::data::DoctorFinding;
use crate::enums::{InboundStatus, OutboundStatus};
use crate::error::WebhooksError;
use crate::handlers::handlers;
use crate::models::{InboundDelivery, InboundEndpoint, OutboundDelivery, OutboundEndpoint};
use crate::schemes::{Rfc9421Scheme, schemes};
use crate::support::clock;

/// Minutes a due row may wait for the sweep before the doctor calls it stalled.
const STALL_MINUTES: i64 = 10;

/// SQS' `DelaySeconds` limit.
const SQS_MAX_DELAY: i64 = 900;

/// Every finding, configuration first.
pub(crate) async fn findings() -> Result<Vec<DoctorFinding>, WebhooksError> {
    let config = WebhooksConfig::current();
    if let Err(error) = config.validate() {
        return Ok(vec![DoctorFinding::error("config", Some(error.to_string()))]);
    }
    let mut findings = queue(&config);
    findings.extend(stores(&config).await?);
    findings.extend(safety(&config));
    findings.extend(endpoints(&config).await?);
    Ok(findings)
}

fn connection_driver(config: &WebhooksConfig) -> Option<String> {
    let app = laravel::config();
    let name = config.connection().unwrap_or_else(|| app.queue.default.clone());
    app.queue
        .connections
        .get(&name)
        .map(|connection| connection.driver().to_owned())
}

fn queue(config: &WebhooksConfig) -> Vec<DoctorFinding> {
    let mut findings = Vec::new();
    let driver = connection_driver(config);
    if driver.as_deref() == Some("sync") {
        findings.push(DoctorFinding::warning("sync_queue", None));
    }
    if driver.as_deref() == Some("sqs") && config.max_delay.get() > SQS_MAX_DELAY {
        findings.push(DoctorFinding::error("max_delay_over_driver_limit", None));
    }
    if !config.schedule_enabled {
        findings.push(DoctorFinding::warning("schedule_disabled", None));
    }
    findings
}

fn cache_driver(store: Option<&str>) -> Option<String> {
    let app = laravel::config();
    let name = store
        .filter(|store| !store.trim().is_empty())
        .map_or_else(|| app.cache.default.clone(), str::to_owned);
    app.cache.stores.get(&name).map(|store| store.driver().to_owned())
}

/// Stores that silently stop working across processes: the throttles and the dedupe.
async fn stores(config: &WebhooksConfig) -> Result<Vec<DoctorFinding>, WebhooksError> {
    let mut findings = Vec::new();
    let real_queue = connection_driver(config).is_some_and(|driver| driver != "sync");
    if real_queue && HttpClientRateLimitsConfig::current().store == StoreDriver::Memory {
        findings.push(DoctorFinding::warning("rate_limit_store", None));
    }
    if real_queue && cache_driver(config.limiter_store().as_deref()).as_deref() == Some("memory") {
        findings.push(DoctorFinding::warning("limiter_store_volatile", None));
    }
    let sentinel = SentinelConfig::current();
    if sentinel.idempotency_store == "cache"
        && cache_driver(sentinel.idempotency_cache_store.as_deref()).as_deref() == Some("memory")
    {
        findings.push(DoctorFinding::error("idempotency_store_volatile", None));
    }
    if sentinel.idempotency_store == "database"
        && !has_table(sentinel.connection.as_deref(), "sentinel_idempotency_keys").await?
    {
        findings.push(DoctorFinding::error("idempotency_table", None));
    }
    Ok(findings)
}

fn safety(config: &WebhooksConfig) -> Vec<DoctorFinding> {
    let mut findings = Vec::new();
    if !config.ssrf_enabled {
        findings.push(DoctorFinding::warning("ssrf_disabled", None));
    }
    if config.allow_http && laravel::config().app.env.is_production() {
        findings.push(DoctorFinding::warning("http_in_production", None));
    }
    findings
}

async fn has_table(connection: Option<&str>, table: &str) -> Result<bool, WebhooksError> {
    let name = connection
        .filter(|name| !name.is_empty())
        .map_or_else(|| db::manager().default_connection_name(), str::to_owned);
    Ok(db::connection(&name)?.schema().has_table(table).await?)
}

fn rfc9421(scheme: &str) -> bool {
    schemes()
        .resolve(scheme)
        .is_ok_and(|scheme| scheme.signs_with_sentinel_key())
}

fn option(options: &[(String, String)], name: &str) -> Option<String> {
    options
        .iter()
        .find(|(option, _)| option == name)
        .map(|(_, value)| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

async fn endpoints(config: &WebhooksConfig) -> Result<Vec<DoctorFinding>, WebhooksError> {
    let connection = db::manager().default_connection_name();
    if !has_table(Some(&connection), "webhook_inbound_endpoints").await?
        || !has_table(Some(&connection), "webhook_outbound_endpoints").await?
    {
        return Ok(vec![DoctorFinding::error("tables", None)]);
    }
    let sentinel = SentinelConfig::current();
    let mut findings = Vec::new();
    for endpoint in InboundEndpoint::not_trashed()
        .order_by(InboundEndpoint::id)
        .get()
        .await?
    {
        let key = Some(endpoint.id.to_string());
        if !schemes().has(&endpoint.signature_scheme) {
            findings.push(DoctorFinding::error("unknown_scheme", key.clone()));
        }
        if let Some(handler) = &endpoint.handler
            && !handlers().has(handler)
        {
            findings.push(DoctorFinding::error("unknown_handler", key.clone()));
        }
        if !rfc9421(&endpoint.signature_scheme) {
            continue;
        }
        let options = endpoint.options();
        let profile_name = option(&options, "profile")
            .or_else(|| Some(config.rfc9421_profile.clone()).filter(|name| !name.is_empty()));
        let profile = sentinel.profile(profile_name.as_deref()).ok();
        let id_header = option(&options, "id_header").unwrap_or_else(|| Rfc9421Scheme::DEFAULT_ID_HEADER.to_owned());
        let covers_id = profile.is_some_and(|profile| {
            profile
                .components
                .iter()
                .any(|component| component.eq_ignore_ascii_case(&id_header))
        });
        if !covers_id {
            findings.push(DoctorFinding::warning("rfc9421_id_unsigned", key.clone()));
        }
        if !bound_key(&endpoint, profile.map(|profile| profile.ring.as_str())).await {
            findings.push(DoctorFinding::warning("rfc9421_no_key", key.clone()));
        }
        if profile.is_some_and(|profile| !profile.require_nonce || !profile.require_content_digest) {
            findings.push(DoctorFinding::warning("rfc9421_profile_weak", key.clone()));
        }
    }
    for endpoint in OutboundEndpoint::not_trashed()
        .order_by(OutboundEndpoint::id)
        .get()
        .await?
    {
        let key = Some(endpoint.id.to_string());
        if !schemes().has(&endpoint.signature_scheme) {
            findings.push(DoctorFinding::error("unknown_scheme", key));
        } else if rfc9421(&endpoint.signature_scheme)
            && option(&endpoint.options(), "key_id")
                .or_else(|| config.outbound_key_id())
                .is_none()
        {
            // Accepted at create (the key may come later), but every delivery fails `signing`.
            findings.push(DoctorFinding::warning("rfc9421_outbound_no_key", key));
        }
    }
    let stalled = stalled().await?;
    if stalled > 0 {
        findings.push(DoctorFinding::error("sweep_stalled", Some(stalled.to_string())));
    }
    Ok(findings)
}

/// Whether a sentinel key in the endpoint's profile ring is bound to the endpoint.
async fn bound_key(endpoint: &InboundEndpoint, ring: Option<&str>) -> bool {
    let Ok(keys) = KeyStores::current().all(ring).await else {
        return false;
    };
    let morph = package_toolkit_for_rust_laravel::reference::ModelRef::of(endpoint).kind;
    keys.iter().any(|key| {
        key.owner_type.as_deref() == Some(morph.as_str())
            && key.owner_id.as_deref() == Some(endpoint.id.to_string().as_str())
    })
}

/// Rows only `webhooks:retry` moves, due for longer than it allows: the sweep is not running.
async fn stalled() -> Result<u64, WebhooksError> {
    let before = clock::plus(clock::now(), -STALL_MINUTES * 60);
    let outbound = OutboundDelivery::not_trashed()
        .filter(OutboundDelivery::status.is_in([OutboundStatus::Pending, OutboundStatus::Retrying]))
        .filter(OutboundDelivery::dispatch_token.is_null())
        .filter(OutboundDelivery::next_attempt_at.lt(before))
        .count()
        .await?;
    let inbound = InboundDelivery::not_trashed()
        .filter(InboundDelivery::status.eq(InboundStatus::Received))
        .filter(InboundDelivery::queued_at.is_null())
        .filter(InboundDelivery::received_at.lt(before))
        .count()
        .await?;
    Ok(outbound + inbound)
}
