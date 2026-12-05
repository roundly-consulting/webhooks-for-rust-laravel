//! Payload sanitizers: what strips or redacts fields before a payload is stored, handed to a
//! handler or rendered.

use package_toolkit_for_rust_laravel::async_trait;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use serde_json::Value;

use crate::config::WebhooksConfig;
use crate::enums::Direction;
use crate::error::WebhooksError;

/// Where a payload is being sanitized: its direction, its endpoint and its event type.
#[derive(Debug, Clone, PartialEq)]
pub struct SanitizeContext {
    /// Inbound or outbound.
    pub direction: Direction,
    /// The endpoint (`inbound_endpoint` / `outbound_endpoint` + its id).
    pub endpoint: ModelRef,
    /// The event type, when known.
    pub event_type: Option<String>,
}

/// Strips or redacts fields before a payload is stored, handed to a handler or rendered. Bind
/// your own as `Arc<dyn PayloadSanitizer>` in the container to replace the default
/// [`KeyRedactingSanitizer`].
#[async_trait]
pub trait PayloadSanitizer: Send + Sync + 'static {
    /// The payload as it may be kept.
    ///
    /// # Errors
    ///
    /// Whatever the sanitizer fails with (the delivery is refused, never stored unsanitized).
    async fn sanitize(&self, payload: Value, context: &SanitizeContext) -> laravel::Result<Value>;
}

/// The default sanitizer: replaces the value of every key named in `WEBHOOKS_SANITIZER_REDACT_KEYS`
/// (case-insensitive, at any depth up to 64) with `WEBHOOKS_SANITIZER_REPLACEMENT`.
#[derive(Debug, Clone, Copy, Default)]
pub struct KeyRedactingSanitizer;

const MAX_DEPTH: usize = 64;

impl KeyRedactingSanitizer {
    /// Redacts `payload` with `keys` (lower case) and `replacement`.
    #[must_use]
    pub fn redact(payload: Value, keys: &[String], replacement: &str) -> Value {
        redact(payload, keys, replacement, 0)
    }
}

fn redact(payload: Value, keys: &[String], replacement: &str, depth: usize) -> Value {
    let nested = |value: Value| -> Value {
        if matches!(value, Value::Object(_) | Value::Array(_)) {
            if depth >= MAX_DEPTH {
                Value::String(replacement.to_owned())
            } else {
                redact(value, keys, replacement, depth + 1)
            }
        } else {
            value
        }
    };
    match payload {
        Value::Object(map) => Value::Object(
            map.into_iter()
                .map(|(key, value)| {
                    // PHP turns numeric keys into integers, which are never redacted.
                    let numeric = key.parse::<i64>().is_ok_and(|number| number.to_string() == key);
                    if !numeric && keys.contains(&key.to_lowercase()) {
                        (key, Value::String(replacement.to_owned()))
                    } else {
                        (key, nested(value))
                    }
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(nested).collect()),
        other => other,
    }
}

#[async_trait]
impl PayloadSanitizer for KeyRedactingSanitizer {
    async fn sanitize(&self, payload: Value, _context: &SanitizeContext) -> laravel::Result<Value> {
        let config = WebhooksConfig::current();
        Ok(Self::redact(
            payload,
            &config.redacted_keys(),
            &config.redact_replacement,
        ))
    }
}

/// Runs the bound sanitizer (the default one when none is bound).
pub(crate) async fn sanitize(payload: Value, context: &SanitizeContext) -> Result<Value, WebhooksError> {
    let result = match package_toolkit_for_rust_laravel::app::resolve::<dyn PayloadSanitizer>().await {
        Ok(sanitizer) => sanitizer.sanitize(payload, context).await,
        Err(_) => KeyRedactingSanitizer.sanitize(payload, context).await,
    };
    result.map_err(|error| {
        // Never stored or handed on unsanitized; the cause goes to the error reporter.
        laravel::report(error);
        WebhooksError::SanitizerFailed
    })
}
