//! JSON resources for the package's models (the PHP twin's `JsonResource`s), with the same keys.
//!
//! None of them carries a secret, a full outbound URL (redacted to its origin), a header value or
//! a type path: the owner renders through the toolkit's `RenderReference` (role `webhooks.owner`,
//! `{"id", "type"}` by default).

use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::reference::{ModelRef, render_one};
use serde_json::{Map, Value, json};

use crate::models::{InboundDelivery, InboundEndpoint, OutboundAttempt, OutboundDelivery, OutboundEndpoint};
use crate::support::clock;

/// The role owners render under.
pub const OWNER_ROLE: &str = "webhooks.owner";

fn zulu(at: Option<Timestamp>) -> Value {
    at.map_or(Value::Null, |at| Value::String(clock::zulu(at)))
}

async fn owner(owner: Option<ModelRef>, include: bool) -> laravel::Result<Value> {
    match owner.filter(|_| include) {
        Some(owner) => render_one(OWNER_ROLE, &owner).await,
        None => Ok(Value::Null),
    }
}

fn object(value: Value) -> Map<String, Value> {
    match value {
        Value::Object(members) => members,
        _ => Map::new(),
    }
}

/// An inbound endpoint: its URL, never its secret.
#[derive(Debug, Clone)]
pub struct InboundEndpointResource<'a> {
    endpoint: &'a InboundEndpoint,
    with_owner: bool,
}

impl<'a> InboundEndpointResource<'a> {
    /// The resource (its owner renders as `null` unless [`with_owner`](Self::with_owner)).
    #[must_use]
    pub const fn new(endpoint: &'a InboundEndpoint) -> Self {
        Self {
            endpoint,
            with_owner: false,
        }
    }

    /// Renders the owner too (the PHP twin's loaded `owner` relation).
    #[must_use]
    pub const fn with_owner(mut self) -> Self {
        self.with_owner = true;
        self
    }

    /// The JSON.
    ///
    /// # Errors
    ///
    /// The application's reference renderer failed.
    pub async fn render(&self) -> laravel::Result<Value> {
        let endpoint = self.endpoint;
        Ok(json!({
            "id": endpoint.id,
            "name": endpoint.name,
            "url": endpoint.url(),
            "scheme": endpoint.signature_scheme,
            "handler": endpoint.handler,
            "enabled": endpoint.enabled,
            "disabled_reason": endpoint.disabled_reason.map(super::enums::DisableReason::as_str),
            "owner": owner(endpoint.owner(), self.with_owner).await?,
            "last_received_at": zulu(endpoint.last_received_at),
            "secret_rotated_at": zulu(endpoint.secret_rotated_at),
            "previous_secret_expires_at": zulu(endpoint.previous_secret_expires_at),
            "created_at": zulu(endpoint.created_at),
        }))
    }
}

/// An inbound delivery; its payload only on request.
#[derive(Debug, Clone)]
pub struct InboundDeliveryResource<'a> {
    delivery: &'a InboundDelivery,
    with_payload: bool,
}

impl<'a> InboundDeliveryResource<'a> {
    /// The resource, without the payload.
    #[must_use]
    pub const fn new(delivery: &'a InboundDelivery) -> Self {
        Self {
            delivery,
            with_payload: false,
        }
    }

    /// Includes the (sanitized) payload.
    #[must_use]
    pub const fn with_payload(mut self) -> Self {
        self.with_payload = true;
        self
    }

    /// The JSON.
    #[must_use]
    pub fn render(&self) -> Value {
        let delivery = self.delivery;
        let mut members = object(json!({
            "id": delivery.public_id,
            "endpoint_id": delivery.endpoint_id,
            "event_type": delivery.event_type,
            "status": delivery.status.as_str(),
            "signature_slot": delivery.signature_slot.map(super::enums::SecretSlot::as_str),
            "received_at": clock::zulu(delivery.received_at),
            "processed_at": zulu(delivery.processed_at),
            "failed_at": zulu(delivery.failed_at),
            "runs": delivery.runs,
            "error_code": delivery.last_error_code,
            "error_message": delivery.last_error_message,
            "payload_pruned": delivery.payload_pruned_at.is_some(),
        }));
        if self.with_payload {
            members.insert("payload".to_owned(), delivery.decoded_payload().unwrap_or(Value::Null));
        }
        Value::Object(members)
    }
}

/// An outbound endpoint: its URL redacted to the origin, its header names only, never a secret.
#[derive(Debug, Clone)]
pub struct OutboundEndpointResource<'a> {
    endpoint: &'a OutboundEndpoint,
    with_owner: bool,
}

impl<'a> OutboundEndpointResource<'a> {
    /// The resource (its owner renders as `null` unless [`with_owner`](Self::with_owner)).
    #[must_use]
    pub const fn new(endpoint: &'a OutboundEndpoint) -> Self {
        Self {
            endpoint,
            with_owner: false,
        }
    }

    /// Renders the owner too.
    #[must_use]
    pub const fn with_owner(mut self) -> Self {
        self.with_owner = true;
        self
    }

    /// The JSON.
    ///
    /// # Errors
    ///
    /// The application's reference renderer failed.
    pub async fn render(&self) -> laravel::Result<Value> {
        let endpoint = self.endpoint;
        let headers: Vec<String> = endpoint.custom_headers().into_iter().map(|(name, _)| name).collect();
        Ok(json!({
            "id": endpoint.id,
            "name": endpoint.name,
            "description": endpoint.description,
            "url": Self::redact(endpoint.url.as_str()),
            "host": endpoint.url_host,
            "event_types": endpoint.event_types,
            "headers": headers,
            "scheme": endpoint.signature_scheme,
            "enabled": endpoint.enabled,
            "disabled_reason": endpoint.disabled_reason.map(super::enums::DisableReason::as_str),
            "consecutive_failures": endpoint.consecutive_failures,
            "last_success_at": zulu(endpoint.last_success_at),
            "last_failure_at": zulu(endpoint.last_failure_at),
            "owner": owner(endpoint.owner(), self.with_owner).await?,
            "created_at": zulu(endpoint.created_at),
        }))
    }

    /// `scheme://host[:port]/…`, or `…` for anything that isn't a URL (PHP's `parse_url`).
    #[must_use]
    pub fn redact(url: &str) -> String {
        let Some((scheme, rest)) = url.split_once("://") else {
            return "…".to_owned();
        };
        let valid_scheme = scheme.chars().next().is_some_and(|first| first.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        let authority = authority.rsplit_once('@').map_or(authority, |(_, host)| host);
        if !valid_scheme || authority.is_empty() || authority.contains(' ') {
            return "…".to_owned();
        }
        let (host, port) = if let Some(bracketed) = authority.strip_prefix('[') {
            match bracketed.split_once(']') {
                Some((inner, tail)) => (
                    format!("[{inner}]"),
                    tail.strip_prefix(':').filter(|port| !port.is_empty()),
                ),
                None => return "…".to_owned(),
            }
        } else {
            match authority.rsplit_once(':') {
                Some((host, port)) if port.bytes().all(|byte| byte.is_ascii_digit()) => {
                    (host.to_owned(), Some(port).filter(|port| !port.is_empty()))
                }
                _ => (authority.to_owned(), None),
            }
        };
        if host.is_empty() {
            return "…".to_owned();
        }
        match port {
            Some(port) => format!("{scheme}://{host}:{port}/…"),
            None => format!("{scheme}://{host}/…"),
        }
    }
}

/// An outbound delivery, under its `webhook-id`.
#[derive(Debug, Clone)]
pub struct OutboundDeliveryResource<'a> {
    delivery: &'a OutboundDelivery,
}

impl<'a> OutboundDeliveryResource<'a> {
    /// The resource.
    #[must_use]
    pub const fn new(delivery: &'a OutboundDelivery) -> Self {
        Self { delivery }
    }

    /// The JSON.
    #[must_use]
    pub fn render(&self) -> Value {
        let delivery = self.delivery;
        json!({
            "id": delivery.webhook_id(),
            "endpoint_id": delivery.endpoint_id,
            "event_type": delivery.event_type,
            "status": delivery.status.as_str(),
            "attempts": delivery.attempts,
            "series": delivery.series,
            "max_attempts": delivery.max_attempts,
            "next_attempt_at": zulu(delivery.next_attempt_at),
            "last_response_status": delivery.last_response_status,
            "last_error_code": delivery.last_error_code.map(super::enums::AttemptError::as_str),
            "succeeded_at": zulu(delivery.succeeded_at),
            "failed_at": zulu(delivery.failed_at),
            "created_at": zulu(delivery.created_at),
        })
    }
}

/// One outbound attempt (the response excerpt stays out).
#[derive(Debug, Clone)]
pub struct OutboundAttemptResource<'a> {
    attempt: &'a OutboundAttempt,
}

impl<'a> OutboundAttemptResource<'a> {
    /// The resource.
    #[must_use]
    pub const fn new(attempt: &'a OutboundAttempt) -> Self {
        Self { attempt }
    }

    /// The JSON.
    #[must_use]
    pub fn render(&self) -> Value {
        let attempt = self.attempt;
        json!({
            "number": attempt.number,
            "series": attempt.series,
            "manual": attempt.manual,
            "started_at": clock::zulu(attempt.started_at),
            "duration_ms": attempt.duration_ms,
            "response_status": attempt.response_status,
            "response_truncated": attempt.response_truncated,
            "error_code": attempt.error_code.map(super::enums::AttemptError::as_str),
            "error_message": attempt.error_message,
            "retry_after_seconds": attempt.retry_after_seconds,
        })
    }
}
