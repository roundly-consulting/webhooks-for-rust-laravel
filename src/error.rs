//! The package's errors (the PHP twin's exception family), translated (`webhooks::exceptions.*`).

use package_toolkit_for_rust_laravel::config::ConfigError;
use package_toolkit_for_rust_laravel::translation::{trans, trans_with};
use safe_fetch_for_rust_laravel::{BlockedBy, Reason, SafeFetchError};
use sentinel_for_rust_laravel::SentinelError;

use crate::enums::RejectionReason;

fn line(key: &str) -> String {
    trans(&format!("webhooks::exceptions.{key}"))
}

fn line_with(key: &str, replace: &[(&str, &str)]) -> String {
    trans_with(&format!("webhooks::exceptions.{key}"), replace)
}

/// `value` cut to `width` characters, the last one `…` (PHP's `mb_strimwidth`).
pub(crate) fn strim(value: &str, width: usize) -> String {
    if value.chars().count() <= width {
        return value.to_owned();
    }
    let mut cut: String = value.chars().take(width.saturating_sub(1)).collect();
    cut.push('…');
    cut
}

/// Everything the package can fail with. No message carries a secret, a URL or a payload.
#[derive(Debug, Clone, thiserror::Error, laravel::errors::Status)]
pub enum WebhooksError {
    /// No such endpoint (or another owner's) (`EndpointNotFoundException`).
    #[error("{}", line("endpoint_not_found"))]
    #[status(404)]
    EndpointNotFound,
    /// A delivery is still under way (`DeliveryInProgressException`).
    #[error("{}", line("delivery_in_progress"))]
    #[status(409)]
    DeliveryInProgress,
    /// The endpoint is disabled or deleted (`EndpointNotAcceptingException::disabled`).
    #[error("{}", line("endpoint_disabled"))]
    #[status(409)]
    EndpointDisabled,
    /// The endpoint does not subscribe to the event type (`EndpointNotAcceptingException::notSubscribed`).
    #[error("{}", line_with("endpoint_not_subscribed", &[("type", event_type)]))]
    #[status(422)]
    EndpointNotSubscribed {
        /// The event type.
        event_type: String,
    },
    /// The SSRF guard refused the URL (`DestinationBlockedException`).
    #[error("{}", line("destination_blocked"))]
    #[status(422)]
    DestinationBlocked {
        /// The guard's reason.
        reason: Reason,
        /// The rule that blocked it, when one did.
        blocked_by: Option<BlockedBy>,
        /// Whether the host merely did not resolve (it may later).
        unresolved: bool,
    },
    /// Retention removed the stored body (`PayloadPrunedException`).
    #[error("{}", line("payload_pruned"))]
    #[status(409)]
    PayloadPruned,
    /// Not a usable webhook URL (`InvalidEndpointException::url`).
    #[error("{}", line("invalid_url"))]
    #[status(422)]
    InvalidUrl,
    /// A custom header that isn't allowed (`InvalidEndpointException::header`).
    #[error("{}", line_with("invalid_header", &[("why", why)]))]
    #[status(422)]
    InvalidHeader {
        /// `name`, `value`, `reserved`, `too_many` or `too_large`.
        why: &'static str,
    },
    /// Invalid event subscriptions (`InvalidEndpointException::eventTypes`).
    #[error("{}", line("invalid_event_types"))]
    #[status(422)]
    InvalidEventTypes,
    /// An unusable imported secret (`InvalidEndpointException::secret`).
    #[error("{}", line("invalid_secret"))]
    #[status(422)]
    InvalidSecret,
    /// An invalid endpoint option (`InvalidEndpointException::option`).
    #[error("{}", line_with("invalid_option", &[("option", option)]))]
    #[status(422)]
    InvalidOption {
        /// The option.
        option: String,
    },
    /// A scheme that verifies but cannot sign (`InvalidEndpointException::schemeCannotSign`).
    #[error("{}", line_with("scheme_cannot_sign", &[("name", name)]))]
    #[status(422)]
    SchemeCannotSign {
        /// The scheme.
        name: String,
    },
    /// A malformed event type (`InvalidEventTypeException::malformed`).
    #[error("{}", line_with("event_type_malformed", &[("type", &strim(event_type, 100))]))]
    #[status(422)]
    MalformedEventType {
        /// The event type.
        event_type: String,
    },
    /// An event type outside the configured list (`InvalidEventTypeException::unknown`).
    #[error("{}", line_with("event_type_unknown", &[("type", event_type)]))]
    #[status(422)]
    UnknownEventType {
        /// The event type.
        event_type: String,
    },
    /// The encoded payload is over the limit (`PayloadTooLargeException`).
    #[error("{}", line_with("payload_too_large", &[("bytes", &bytes.to_string()), ("limit", &limit.to_string())]))]
    #[status(413)]
    PayloadTooLarge {
        /// The encoded size.
        bytes: usize,
        /// The limit.
        limit: i64,
    },
    /// A rotation grace longer than allowed (`SecretRotationException::graceTooLong`).
    #[error("{}", line_with("grace_too_long", &[("seconds", &seconds.to_string())]))]
    #[status(422)]
    GraceTooLong {
        /// The longest grace.
        seconds: i64,
    },
    /// A rotation grace that ends in the past (`SecretRotationException::graceInThePast`).
    #[error("{}", line("grace_in_the_past"))]
    #[status(422)]
    GraceInThePast,
    /// The endpoint cannot be signed (`SigningUnavailableException`).
    #[error("{}", line("signing_unavailable"))]
    SigningUnavailable,
    /// No handler under the alias (`UnknownHandlerException::named`).
    #[error("{}", line_with("unknown_handler", &[("alias", &strim(alias, 100))]))]
    #[status(422)]
    UnknownHandler {
        /// The alias.
        alias: String,
    },
    /// An alias the registry refuses (`UnknownHandlerException::notAHandler`).
    #[error("{}", line_with("not_a_handler", &[("alias", alias)]))]
    #[status(422)]
    NotAHandler {
        /// The alias.
        alias: String,
    },
    /// No scheme under the name (`UnknownSchemeException::named`).
    #[error("{}", line_with("unknown_scheme", &[("name", &strim(name, 64))]))]
    #[status(422)]
    UnknownScheme {
        /// The name.
        name: String,
    },
    /// A name the registry refuses (`UnknownSchemeException::notAScheme`).
    #[error("{}", line_with("not_a_scheme", &[("name", name)]))]
    #[status(422)]
    NotAScheme {
        /// The name.
        name: String,
    },
    /// The request's signature was refused (`WebhookSignatureException`).
    #[error("{}", line_with("signature_rejected", &[("reason", reason.as_str())]))]
    #[status(401)]
    SignatureRejected {
        /// Why.
        reason: RejectionReason,
    },
    /// The payload sanitizer failed (`PayloadSanitizerException`).
    #[error("{}", line("sanitizer_failed"))]
    SanitizerFailed,
    /// The owner's key does not fit the configured key type (`keyTypeMismatch`).
    #[error("{}", line_with("key_type_mismatch", &[("owner", owner), ("type", key_type)]))]
    #[status(422)]
    KeyTypeMismatch {
        /// The owner's morph name.
        owner: String,
        /// The configured key type.
        key_type: String,
    },
    /// The configuration is invalid.
    #[error("{0}")]
    InvalidConfiguration(String),
    /// The CSPRNG failed.
    #[error("The system random number generator is unavailable.")]
    RandomUnavailable,
    /// Encryption failed (no `APP_KEY`).
    #[error("The payload could not be encrypted.")]
    EncryptionUnavailable,
    /// A sentinel failure (an idempotency or nonce store error).
    #[error("{0}")]
    Sentinel(SentinelError),
    /// A database or framework failure.
    #[error("{0}")]
    Framework(laravel::Error),
}

impl From<laravel::Error> for WebhooksError {
    fn from(error: laravel::Error) -> Self {
        Self::lift(error)
    }
}

impl From<SentinelError> for WebhooksError {
    fn from(error: SentinelError) -> Self {
        Self::Sentinel(error)
    }
}

impl From<ConfigError> for WebhooksError {
    fn from(error: ConfigError) -> Self {
        Self::InvalidConfiguration(error.to_string())
    }
}

impl WebhooksError {
    /// The guard's refusal as a blocked destination; any other failure as an invalid URL.
    #[must_use]
    pub fn blocked(error: &SafeFetchError) -> Self {
        match error.reason() {
            Some(reason) => Self::DestinationBlocked {
                reason,
                blocked_by: error.blocked_by(),
                unresolved: matches!(error, SafeFetchError::Unavailable(_)),
            },
            None => Self::InvalidUrl,
        }
    }

    /// The error as it is, when a framework error wraps one.
    #[must_use]
    pub fn lift(error: laravel::Error) -> Self {
        error.downcast_ref::<Self>().cloned().unwrap_or(Self::Framework(error))
    }

    /// A signature refusal.
    #[must_use]
    pub const fn rejected(reason: RejectionReason) -> Self {
        Self::SignatureRejected { reason }
    }

    /// The refusal reason, when this is a signature refusal.
    #[must_use]
    pub const fn rejection(&self) -> Option<RejectionReason> {
        match self {
            Self::SignatureRejected { reason } => Some(*reason),
            _ => None,
        }
    }

    /// Whether a unique index refused the write.
    pub(crate) fn is_unique_violation(&self) -> bool {
        matches!(self, Self::Framework(error) if laravel::db::is_unique_violation(error))
    }
}
