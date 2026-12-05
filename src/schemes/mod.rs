//! Signature schemes: the trait, the built-in ones and the process-wide registry.

mod default;
mod registry;
mod rfc9421;
mod secrets;

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use bytes::Bytes;
use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::async_trait;
use sentinel_for_rust_laravel::http::components::Message;

pub use default::DefaultScheme;
pub use registry::{Schemes, schemes};
pub use rfc9421::Rfc9421Scheme;
pub use secrets::EndpointSecrets;

/// Hex helpers for schemes (the PHP twin's `Crypto::hexEncode` / `hexDecode`).
pub mod hex {
    /// Lower-case hex.
    #[must_use]
    pub fn encode(bytes: &[u8]) -> String {
        crypto_for_rust_laravel::codec::hex::encode(bytes)
    }

    /// The bytes behind `text`, or `None` when it is not hex.
    #[must_use]
    pub fn decode(text: &str) -> Option<Vec<u8>> {
        crypto_for_rust_laravel::codec::hex::decode(text).ok()
    }
}

use crate::enums::{SecretEncoding, SecretSlot};
use crate::error::WebhooksError;

/// A signature format. A scheme never sees a secret: it asks [`EndpointSecrets`] whether a MAC
/// it computed the message for is valid, or for the MACs of a message.
#[async_trait]
pub trait SignatureScheme: Send + Sync + 'static {
    /// Verifies an inbound request.
    ///
    /// # Errors
    ///
    /// [`WebhooksError::SignatureRejected`] with the reason.
    async fn verify(
        &self,
        request: &IncomingWebhook,
        secrets: &EndpointSecrets,
    ) -> Result<VerifiedWebhook, WebhooksError>;

    /// Whether the scheme signs outbound deliveries ([`SignatureScheme::sign`]).
    fn can_sign(&self) -> bool {
        false
    }

    /// The headers that sign one outbound attempt.
    ///
    /// # Errors
    ///
    /// [`WebhooksError::SigningUnavailable`] for a scheme that only verifies.
    fn sign(&self, message: &OutgoingWebhook, secrets: &EndpointSecrets) -> Result<SignatureHeaders, WebhooksError> {
        let _ = (message, secrets);
        Err(WebhooksError::SigningUnavailable)
    }

    /// How the scheme reads an imported secret (the bytes behind `whsec_`, or the string's own).
    fn secret_encoding(&self) -> SecretEncoding {
        SecretEncoding::Raw
    }

    /// Whether outbound requests are signed with a sentinel key (RFC 9421) instead of
    /// [`SignatureScheme::sign`].
    #[doc(hidden)]
    fn signs_with_sentinel_key(&self) -> bool {
        false
    }

    /// Whether this is the Standard Webhooks scheme (its unsigned requests still carry the id
    /// and timestamp headers).
    #[doc(hidden)]
    fn is_default(&self) -> bool {
        false
    }
}

/// What a scheme verifies: lower-cased headers (the first value of each), the exact raw body,
/// when it arrived, the endpoint's URL key and scheme options, and the request as sentinel sees
/// it (for schemes that sign request components, such as RFC 9421).
#[derive(Debug, Clone)]
pub struct IncomingWebhook {
    /// Lower-cased header names, the first value of each.
    pub headers: Vec<(String, String)>,
    /// The exact body.
    pub body: Bytes,
    /// When it arrived.
    pub received_at: Timestamp,
    /// The endpoint's URL key.
    pub endpoint_key: String,
    /// The timestamp tolerance.
    pub tolerance_seconds: i64,
    /// The endpoint's scheme options.
    pub scheme_options: Vec<(String, String)>,
    /// The request, as sentinel's signatures read it.
    pub request: Option<Message>,
}

impl IncomingWebhook {
    /// A header's (first) value.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(header, _)| *header == name)
            .map(|(_, value)| value.as_str())
    }

    /// A scheme option, trimmed; `None` when blank.
    #[must_use]
    pub fn option(&self, name: &str) -> Option<&str> {
        self.scheme_options
            .iter()
            .find(|(option, _)| option == name)
            .map(|(_, value)| value.trim())
            .filter(|value| !value.is_empty())
    }
}

/// Records a verified request's single use (an RFC 9421 nonce).
pub type Commit = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = Result<(), WebhooksError>> + Send>> + Send + Sync>;

/// A scheme's verdict on an accepted request: the delivery id it carries (and whether the
/// signature covers it), the signed timestamp, the event type when the format names one, which
/// secret matched, and whether the scheme itself refuses a second use of this exact request.
///
/// `commit`, when set, records that one use: the pipeline calls it only once the delivery is
/// stored, so a request refused on the way can be resent unchanged.
#[derive(Clone)]
pub struct VerifiedWebhook {
    /// The delivery id.
    pub delivery_id: Option<String>,
    /// The signed timestamp.
    pub timestamp: Option<Timestamp>,
    /// The event type, when the format names one.
    pub event_type: Option<String>,
    /// Whether the signature covers the delivery id.
    pub id_is_signed: bool,
    /// Which secret matched.
    pub slot: SecretSlot,
    /// Whether the scheme itself refuses a second use.
    pub replay_protected: bool,
    /// Records the single use.
    pub commit: Option<Commit>,
}

impl fmt::Debug for VerifiedWebhook {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("VerifiedWebhook")
            .field("delivery_id", &self.delivery_id)
            .field("timestamp", &self.timestamp)
            .field("event_type", &self.event_type)
            .field("id_is_signed", &self.id_is_signed)
            .field("slot", &self.slot)
            .field("replay_protected", &self.replay_protected)
            .field("commit", &self.commit.is_some())
            .finish()
    }
}

impl VerifiedWebhook {
    /// A verdict without a commit.
    #[must_use]
    pub fn new(
        delivery_id: Option<String>,
        timestamp: Option<Timestamp>,
        event_type: Option<String>,
        id_is_signed: bool,
        slot: SecretSlot,
    ) -> Self {
        Self {
            delivery_id,
            timestamp,
            event_type,
            id_is_signed,
            slot,
            replay_protected: false,
            commit: None,
        }
    }

    /// Records the request's single use now, and the same verdict without anything left to commit.
    ///
    /// # Errors
    ///
    /// [`WebhooksError::SignatureRejected`] (`replayed`, `stale_timestamp`) when another copy
    /// committed first or the window has closed.
    pub async fn committed(self) -> Result<Self, WebhooksError> {
        if let Some(commit) = &self.commit {
            commit().await?;
        }
        Ok(Self { commit: None, ..self })
    }
}

/// What a scheme signs for one attempt: the delivery id, this attempt's timestamp and the exact
/// body bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutgoingWebhook {
    /// The `webhook-id`.
    pub id: String,
    /// This attempt's timestamp.
    pub timestamp: Timestamp,
    /// The exact body.
    pub body: String,
    /// The event type.
    pub event_type: String,
}

/// The headers a scheme adds to an outbound request.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SignatureHeaders {
    /// Name → value, in order.
    pub headers: Vec<(String, String)>,
}
