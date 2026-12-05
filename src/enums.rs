//! The package's closed sets, with the PHP twin's values.

use enums_for_rust_laravel::Helpers;
use laravel::prelude::*;
use safe_fetch_for_rust_laravel::Reason;
use serde::{Deserialize, Serialize};

/// Which way a webhook travels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum, Helpers)]
#[serde(rename_all = "snake_case")]
#[helpers(translated_labels = "webhooks::enums.direction")]
pub enum Direction {
    /// Received from a sender.
    Inbound,
    /// Sent to a subscriber.
    Outbound,
}

impl Direction {
    /// Every case, in declaration order.
    pub const ALL: [Self; 2] = [Self::Inbound, Self::Outbound];

    /// The stored value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inbound => "inbound",
            Self::Outbound => "outbound",
        }
    }

    /// The case stored as `value`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.as_str() == value)
    }
}

impl std::fmt::Display for Direction {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Why an endpoint was disabled.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum, Helpers)]
#[serde(rename_all = "snake_case")]
#[helpers(translated_labels = "webhooks::enums.disable_reason")]
pub enum DisableReason {
    /// Too many deliveries in a row failed for good.
    ConsecutiveFailures,
    /// The receiver answered 410 Gone.
    Gone,
    /// Disabled by hand.
    Manual,
}

impl DisableReason {
    /// Every case, in declaration order.
    pub const ALL: [Self; 3] = [Self::ConsecutiveFailures, Self::Gone, Self::Manual];

    /// The stored value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ConsecutiveFailures => "consecutive_failures",
            Self::Gone => "gone",
            Self::Manual => "manual",
        }
    }

    /// The case stored as `value`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.as_str() == value)
    }
}

impl std::fmt::Display for DisableReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// How a duplicate inbound delivery is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum, Helpers)]
#[serde(rename_all = "snake_case")]
#[helpers(translated_labels = "webhooks::enums.duplicate_response")]
pub enum DuplicateResponse {
    /// 200 `{"status":"duplicate"}`.
    Accept,
    /// 409 problem details.
    Conflict,
}

impl DuplicateResponse {
    /// Every case, in declaration order.
    pub const ALL: [Self; 2] = [Self::Accept, Self::Conflict];

    /// The stored value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Accept => "accept",
            Self::Conflict => "conflict",
        }
    }

    /// The case stored as `value`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.as_str() == value)
    }
}

impl std::fmt::Display for DuplicateResponse {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Where an inbound delivery is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum, Helpers)]
#[serde(rename_all = "snake_case")]
#[helpers(translated_labels = "webhooks::enums.inbound_status")]
pub enum InboundStatus {
    /// Stored, not yet queued.
    Received,
    /// Queued for processing.
    Queued,
    /// A handler runs it.
    Processing,
    /// Handled.
    Processed,
    /// The handler failed on its last try.
    Failed,
}

impl InboundStatus {
    /// Every case, in declaration order.
    pub const ALL: [Self; 5] = [
        Self::Received,
        Self::Queued,
        Self::Processing,
        Self::Processed,
        Self::Failed,
    ];

    /// The stored value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Received => "received",
            Self::Queued => "queued",
            Self::Processing => "processing",
            Self::Processed => "processed",
            Self::Failed => "failed",
        }
    }

    /// The case stored as `value`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.as_str() == value)
    }
}

impl std::fmt::Display for InboundStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Where an outbound delivery is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum, Helpers)]
#[serde(rename_all = "snake_case")]
#[helpers(translated_labels = "webhooks::enums.outbound_status")]
pub enum OutboundStatus {
    /// Waiting for its first attempt.
    Pending,
    /// An attempt is under way.
    Sending,
    /// Waiting for its next attempt.
    Retrying,
    /// The receiver answered 2xx.
    Succeeded,
    /// Failed for good.
    Failed,
    /// Cancelled (endpoint disabled or deleted).
    Cancelled,
}

impl OutboundStatus {
    /// Every case, in declaration order.
    pub const ALL: [Self; 6] = [
        Self::Pending,
        Self::Sending,
        Self::Retrying,
        Self::Succeeded,
        Self::Failed,
        Self::Cancelled,
    ];

    /// The stored value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Sending => "sending",
            Self::Retrying => "retrying",
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// The case stored as `value`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.as_str() == value)
    }
}

impl std::fmt::Display for OutboundStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Why an outbound attempt failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum, Helpers)]
#[serde(rename_all = "snake_case")]
#[helpers(translated_labels = "webhooks::enums.attempt_error")]
pub enum AttemptError {
    /// A non-2xx answer.
    HttpStatus,
    /// A 3xx answer that was not followed.
    RedirectNotFollowed,
    /// The time budget ran out.
    Timeout,
    /// The connection failed.
    Connection,
    /// The TLS handshake failed.
    Tls,
    /// The host did not resolve.
    Unresolved,
    /// The SSRF guard refused the destination.
    Blocked,
    /// The destination could not be pinned.
    CannotPin,
    /// Too many redirects.
    TooManyRedirects,
    /// A redirect from https to http.
    RedirectDowngrade,
    /// The request could not be signed.
    Signing,
    /// The worker died mid-attempt.
    WorkerLost,
    /// An unexpected error on this side.
    Unexpected,
}

impl AttemptError {
    /// Every case, in declaration order.
    pub const ALL: [Self; 13] = [
        Self::HttpStatus,
        Self::RedirectNotFollowed,
        Self::Timeout,
        Self::Connection,
        Self::Tls,
        Self::Unresolved,
        Self::Blocked,
        Self::CannotPin,
        Self::TooManyRedirects,
        Self::RedirectDowngrade,
        Self::Signing,
        Self::WorkerLost,
        Self::Unexpected,
    ];

    /// The stored value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::HttpStatus => "http_status",
            Self::RedirectNotFollowed => "redirect_not_followed",
            Self::Timeout => "timeout",
            Self::Connection => "connection",
            Self::Tls => "tls",
            Self::Unresolved => "unresolved",
            Self::Blocked => "blocked",
            Self::CannotPin => "cannot_pin",
            Self::TooManyRedirects => "too_many_redirects",
            Self::RedirectDowngrade => "redirect_downgrade",
            Self::Signing => "signing",
            Self::WorkerLost => "worker_lost",
            Self::Unexpected => "unexpected",
        }
    }

    /// The case stored as `value`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.as_str() == value)
    }
}

impl std::fmt::Display for AttemptError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Why an inbound request was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum, Helpers)]
#[serde(rename_all = "snake_case")]
#[helpers(translated_labels = "webhooks::enums.rejection_reason")]
pub enum RejectionReason {
    /// Unknown (or deleted) endpoint.
    NotFound,
    /// A disabled endpoint (answered like an unknown one).
    EndpointDisabled,
    /// Too many requests.
    RateLimited,
    /// The body is over the limit.
    PayloadTooLarge,
    /// The content type is not accepted.
    UnsupportedContentType,
    /// No signature.
    MissingSignature,
    /// The signature does not verify.
    InvalidSignature,
    /// No timestamp.
    MissingTimestamp,
    /// A malformed timestamp.
    InvalidTimestamp,
    /// A timestamp outside the tolerance.
    StaleTimestamp,
    /// No delivery id.
    MissingId,
    /// The RFC 9421 key belongs to another endpoint.
    KeyNotBound,
    /// The endpoint's scheme is not registered.
    UnknownScheme,
    /// The request was already used.
    Replayed,
    /// The body is not a JSON object or array.
    InvalidPayload,
    /// The delivery id was used with another body.
    IdempotencyKeyReused,
    /// A copy of the delivery is still being stored.
    InProgress,
    /// A duplicate, answered 409.
    Conflict,
    /// The payload sanitizer failed.
    SanitizerFailed,
}

impl RejectionReason {
    /// Every case, in declaration order.
    pub const ALL: [Self; 19] = [
        Self::NotFound,
        Self::EndpointDisabled,
        Self::RateLimited,
        Self::PayloadTooLarge,
        Self::UnsupportedContentType,
        Self::MissingSignature,
        Self::InvalidSignature,
        Self::MissingTimestamp,
        Self::InvalidTimestamp,
        Self::StaleTimestamp,
        Self::MissingId,
        Self::KeyNotBound,
        Self::UnknownScheme,
        Self::Replayed,
        Self::InvalidPayload,
        Self::IdempotencyKeyReused,
        Self::InProgress,
        Self::Conflict,
        Self::SanitizerFailed,
    ];

    /// The stored value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotFound => "not_found",
            Self::EndpointDisabled => "endpoint_disabled",
            Self::RateLimited => "rate_limited",
            Self::PayloadTooLarge => "payload_too_large",
            Self::UnsupportedContentType => "unsupported_content_type",
            Self::MissingSignature => "missing_signature",
            Self::InvalidSignature => "invalid_signature",
            Self::MissingTimestamp => "missing_timestamp",
            Self::InvalidTimestamp => "invalid_timestamp",
            Self::StaleTimestamp => "stale_timestamp",
            Self::MissingId => "missing_id",
            Self::KeyNotBound => "key_not_bound",
            Self::UnknownScheme => "unknown_scheme",
            Self::Replayed => "replayed",
            Self::InvalidPayload => "invalid_payload",
            Self::IdempotencyKeyReused => "idempotency_key_reused",
            Self::InProgress => "in_progress",
            Self::Conflict => "conflict",
            Self::SanitizerFailed => "sanitizer_failed",
        }
    }

    /// The case stored as `value`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.as_str() == value)
    }
}

impl std::fmt::Display for RejectionReason {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// How a secret's text becomes MAC key bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum, Helpers)]
#[serde(rename_all = "snake_case")]
#[helpers(translated_labels = "webhooks::enums.secret_encoding")]
pub enum SecretEncoding {
    /// `whsec_` + base64 (the bytes behind the prefix).
    StandardWebhooks,
    /// The text's own bytes.
    Raw,
}

impl SecretEncoding {
    /// Every case, in declaration order.
    pub const ALL: [Self; 2] = [Self::StandardWebhooks, Self::Raw];

    /// The stored value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StandardWebhooks => "standard_webhooks",
            Self::Raw => "raw",
        }
    }

    /// The case stored as `value`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.as_str() == value)
    }
}

impl std::fmt::Display for SecretEncoding {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Which secret verified a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum, Helpers)]
#[serde(rename_all = "snake_case")]
#[helpers(translated_labels = "webhooks::enums.secret_slot")]
pub enum SecretSlot {
    /// The current secret.
    Current,
    /// The previous secret, within its grace period.
    Previous,
}

impl SecretSlot {
    /// Every case, in declaration order.
    pub const ALL: [Self; 2] = [Self::Current, Self::Previous];

    /// The stored value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Current => "current",
            Self::Previous => "previous",
        }
    }

    /// The case stored as `value`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.as_str() == value)
    }
}

impl std::fmt::Display for SecretSlot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// How serious a doctor finding is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Enum, Helpers)]
#[serde(rename_all = "snake_case")]
pub enum FindingLevel {
    /// Must be fixed.
    Error,
    /// Should be looked at.
    Warning,
}

impl FindingLevel {
    /// Every case, in declaration order.
    pub const ALL: [Self; 2] = [Self::Error, Self::Warning];

    /// The stored value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Error => "error",
            Self::Warning => "warning",
        }
    }

    /// The case stored as `value`.
    #[must_use]
    pub fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|case| case.as_str() == value)
    }
}

impl std::fmt::Display for FindingLevel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl AttemptError {
    /// The attempt error a safe-fetch refusal reason stands for (PHP's `fromReason`).
    #[must_use]
    pub const fn from_reason(reason: Reason) -> Self {
        match reason {
            Reason::Unresolved => Self::Unresolved,
            Reason::CannotPin => Self::CannotPin,
            Reason::TooManyRedirects => Self::TooManyRedirects,
            Reason::RedirectDowngrade => Self::RedirectDowngrade,
            Reason::Timeout => Self::Timeout,
            Reason::Tls => Self::Tls,
            Reason::Connection | Reason::Protocol | Reason::Status | Reason::TooLarge => Self::Connection,
            Reason::InvalidUrl
            | Reason::Scheme
            | Reason::Credentials
            | Reason::NonCanonicalHost
            | Reason::Port
            | Reason::Blocked
            | Reason::NotAllowed => Self::Blocked,
        }
    }
}

impl RejectionReason {
    /// The HTTP status the refusal answers with.
    #[must_use]
    pub const fn status(self) -> u16 {
        match self {
            Self::NotFound | Self::EndpointDisabled => 404,
            Self::RateLimited => 429,
            Self::PayloadTooLarge => 413,
            Self::UnsupportedContentType => 415,
            Self::InvalidPayload => 400,
            Self::IdempotencyKeyReused | Self::InProgress | Self::Conflict => 409,
            Self::SanitizerFailed => 500,
            Self::MissingSignature
            | Self::InvalidSignature
            | Self::MissingTimestamp
            | Self::InvalidTimestamp
            | Self::StaleTimestamp
            | Self::MissingId
            | Self::KeyNotBound
            | Self::UnknownScheme
            | Self::Replayed => 401,
        }
    }

    /// The code a client sees: a disabled endpoint answers exactly like an unknown one.
    #[must_use]
    pub const fn public_code(self) -> &'static str {
        match self {
            Self::EndpointDisabled => Self::NotFound.as_str(),
            other => other.as_str(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    macro_rules! round_trips {
        ($($enum:ty),*) => {$(
            for case in <$enum>::ALL {
                assert_eq!(<$enum>::from_value(case.as_str()), Some(case));
            }
            assert_eq!(<$enum>::from_value("nope"), None);
        )*};
    }

    #[test]
    fn every_case_round_trips_through_its_value() {
        round_trips!(
            Direction,
            DisableReason,
            DuplicateResponse,
            InboundStatus,
            OutboundStatus,
            AttemptError,
            RejectionReason,
            SecretEncoding,
            SecretSlot,
            FindingLevel
        );
    }

    #[test]
    fn every_rejection_has_a_status_and_a_public_code() {
        for reason in RejectionReason::ALL {
            assert!((400..600).contains(&reason.status()), "{reason:?}");
            assert_ne!(reason.public_code(), "");
        }
    }

    #[test]
    fn every_guard_reason_maps_to_an_attempt_error() {
        for reason in Reason::ALL {
            let _ = AttemptError::from_reason(reason).as_str();
        }
    }
}
