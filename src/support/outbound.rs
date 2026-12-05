//! Outbound bodies (validated and built once) and storing a pending delivery.

use serde_json::{Map, Value};

use crate::config::WebhooksConfig;
use crate::enums::OutboundStatus;
use crate::error::WebhooksError;
use crate::models::{OutboundDelivery, OutboundEndpoint};
use crate::support::{clock, committed, event_types, json, keys, queues, stored};

/// Validates a send and builds its body: the endpoint must be enabled, live and subscribed.
pub(crate) fn body(
    endpoint: &OutboundEndpoint,
    event_type: &str,
    payload: Value,
    config: &WebhooksConfig,
) -> Result<String, WebhooksError> {
    event_types::assert_sendable(event_type, config)?;
    if !endpoint.enabled || endpoint.trashed() {
        return Err(WebhooksError::EndpointDisabled);
    }
    if !endpoint.subscribes_to(event_type) {
        return Err(WebhooksError::EndpointNotSubscribed {
            event_type: event_type.to_owned(),
        });
    }
    encode(event_type, payload, config)
}

/// The body: the envelope `{"type", "timestamp", "data"}` (or the payload as is), JSON-encoded
/// as the PHP twin encodes it, within the outbound payload limit.
pub(crate) fn encode(event_type: &str, payload: Value, config: &WebhooksConfig) -> Result<String, WebhooksError> {
    encode_at(event_type, payload, config, clock::now())
}

/// [`encode`] at `now`.
pub(crate) fn encode_at(
    event_type: &str,
    payload: Value,
    config: &WebhooksConfig,
    now: laravel::time::Timestamp,
) -> Result<String, WebhooksError> {
    let message = if config.envelope {
        let mut envelope = Map::new();
        envelope.insert("type".to_owned(), Value::String(event_type.to_owned()));
        envelope.insert("timestamp".to_owned(), Value::String(clock::zulu(now)));
        envelope.insert("data".to_owned(), payload);
        Value::Object(envelope)
    } else {
        payload
    };
    let body = json::encode(&message);
    let limit = config.outbound_max_payload_bytes.get();
    if i64::try_from(body.len()).unwrap_or(i64::MAX) > limit {
        return Err(WebhooksError::PayloadTooLarge {
            bytes: body.len(),
            limit,
        });
    }
    Ok(body)
}

/// Stores `body` as a pending delivery and dispatches its first attempt. A racing idempotent
/// twin (the same public id) returns the first delivery instead.
pub(crate) async fn store(
    endpoint: &OutboundEndpoint,
    event_type: &str,
    body: &str,
    public_id: Option<String>,
    config: &WebhooksConfig,
) -> Result<OutboundDelivery, WebhooksError> {
    let public_id = match public_id {
        Some(public_id) => public_id,
        None => keys::public_id(endpoint.id, None)?,
    };
    let stored = stored::write(body, config)?;
    let digest = keys::sha256(body);
    let id = public_id.clone();
    let endpoint_id = endpoint.id;
    let event_type = event_type.to_owned();
    let bytes = i64::try_from(body.len()).unwrap_or(i64::MAX);
    let max_attempts = config.max_attempts.get();
    // A savepoint: a racing idempotent twin must not abort the caller's transaction (Postgres).
    // A host listener failing after the commit leaves the delivery stored and sent: it is
    // reported and the delivery returned, so a caller retrying without an id never queues a twin.
    let created = committed::transaction(async move || {
        Ok(laravel::model::create!(OutboundDelivery {
            public_id: id,
            endpoint_id: endpoint_id,
            event_type: event_type,
            body: Some(stored),
            body_bytes: bytes,
            body_digest: digest,
            status: OutboundStatus::Pending,
            attempts: 0_i64,
            series: 1_i64,
            max_attempts: max_attempts,
        })
        .await?)
    })
    .await;
    let mut delivery = match created {
        Ok(delivery) => delivery,
        Err(error) if error.is_unique_violation() => {
            return existing(&public_id).await?.ok_or(error);
        }
        Err(error) => return Err(error),
    };
    queues::outbound(&mut delivery, 0, None, config).await?;
    Ok(delivery)
}

/// The delivery under `public_id`, trashed ones included.
pub(crate) async fn existing(public_id: &str) -> Result<Option<OutboundDelivery>, WebhooksError> {
    Ok(OutboundDelivery::query()
        .filter(OutboundDelivery::public_id.eq(public_id))
        .first()
        .await?)
}
