//! The package's own scheme: Standard Webhooks v1.

use std::sync::LazyLock;

use crypto_for_rust_laravel::codec::base64;
use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::async_trait;
use regex::Regex;

use super::{EndpointSecrets, IncomingWebhook, OutgoingWebhook, SignatureHeaders, SignatureScheme, VerifiedWebhook};
use crate::enums::{RejectionReason, SecretEncoding};
use crate::error::WebhooksError;

static TIMESTAMP: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[0-9]{1,12}$").ok());
static ID: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[\x21-\x7e]{1,255}$").ok());

/// The package's own scheme, Standard Webhooks v1 compatible:
///
/// ```text
/// signed_content = webhook-id + "." + webhook-timestamp + "." + body
/// signature      = "v1," + base64(HMAC-SHA256(key, signed_content))
/// ```
///
/// `key` is the base64-decoded secret after `whsec_` (or a non-`whsec_` secret's own bytes).
/// `webhook-signature` carries one or more space-separated `v1,` entries (both secrets during a
/// rotation grace); unknown versions are ignored.
#[derive(Debug, Clone, Copy, Default)]
pub struct DefaultScheme;

impl DefaultScheme {
    /// The id header.
    pub const ID: &'static str = "webhook-id";
    /// The timestamp header.
    pub const TIMESTAMP: &'static str = "webhook-timestamp";
    /// The signature header.
    pub const SIGNATURE: &'static str = "webhook-signature";
    /// The most `v1,` entries read.
    pub const MAX_ENTRIES: usize = 8;
    /// The longest signature header.
    pub const MAX_HEADER_BYTES: usize = 4096;

    /// `id.timestamp.body`.
    #[must_use]
    pub fn signed_content(id: &str, timestamp: &str, body: &[u8]) -> Vec<u8> {
        let mut content = Vec::with_capacity(id.len() + timestamp.len() + body.len() + 2);
        content.extend_from_slice(id.as_bytes());
        content.push(b'.');
        content.extend_from_slice(timestamp.as_bytes());
        content.push(b'.');
        content.extend_from_slice(body);
        content
    }
}

fn rejected(reason: RejectionReason) -> WebhooksError {
    WebhooksError::rejected(reason)
}

fn is(pattern: &LazyLock<Option<Regex>>, value: &str) -> bool {
    pattern.as_ref().is_some_and(|pattern| pattern.is_match(value))
}

#[async_trait]
impl SignatureScheme for DefaultScheme {
    async fn verify(
        &self,
        request: &IncomingWebhook,
        secrets: &EndpointSecrets,
    ) -> Result<VerifiedWebhook, WebhooksError> {
        let signature = request.header(Self::SIGNATURE);
        let timestamp = request.header(Self::TIMESTAMP);
        let id = request.header(Self::ID);
        let Some(signature) = signature.filter(|signature| !signature.trim().is_empty()) else {
            return Err(rejected(RejectionReason::MissingSignature));
        };
        let Some(timestamp) = timestamp.filter(|timestamp| !timestamp.is_empty()) else {
            return Err(rejected(RejectionReason::MissingTimestamp));
        };
        let Some(id) = id.filter(|id| !id.is_empty()) else {
            return Err(rejected(RejectionReason::MissingId));
        };
        if !is(&TIMESTAMP, timestamp) {
            return Err(rejected(RejectionReason::InvalidTimestamp));
        }
        let seconds: i64 = timestamp
            .parse()
            .map_err(|_| rejected(RejectionReason::InvalidTimestamp))?;
        // The tolerance first, on the raw seconds: a time past year 9999 is stale (as in PHP),
        // not malformed.
        if request.received_at.as_second().abs_diff(seconds) > request.tolerance_seconds.unsigned_abs() {
            return Err(rejected(RejectionReason::StaleTimestamp));
        }
        let signed_at = Timestamp::from_second(seconds).map_err(|_| rejected(RejectionReason::InvalidTimestamp))?;
        // Any visible ASCII (the spec does not narrow the id; the MAC covers it either way).
        if !is(&ID, id) || signature.len() > Self::MAX_HEADER_BYTES {
            return Err(rejected(RejectionReason::InvalidSignature));
        }
        let entries: Vec<&str> = signature.split(' ').filter(|entry| !entry.is_empty()).collect();
        if entries.len() > Self::MAX_ENTRIES {
            return Err(rejected(RejectionReason::InvalidSignature));
        }
        let message = Self::signed_content(id, timestamp, &request.body);
        for entry in entries {
            let Some(encoded) = entry.strip_prefix("v1,") else {
                continue;
            };
            // Strict standard base64; anything else is an empty MAC, which never matches and
            // costs the same as a wrong one.
            let mac = base64::decode(encoded).unwrap_or_default();
            if let Some(slot) = secrets.matches(&message, &mac, SecretEncoding::StandardWebhooks) {
                return Ok(VerifiedWebhook::new(
                    Some(id.to_owned()),
                    Some(signed_at),
                    None,
                    true,
                    slot,
                ));
            }
        }
        Err(rejected(RejectionReason::InvalidSignature))
    }

    fn can_sign(&self) -> bool {
        true
    }

    fn sign(&self, message: &OutgoingWebhook, secrets: &EndpointSecrets) -> Result<SignatureHeaders, WebhooksError> {
        let timestamp = message.timestamp.as_second().to_string();
        let macs = secrets.sign(
            &Self::signed_content(&message.id, &timestamp, message.body.as_bytes()),
            SecretEncoding::StandardWebhooks,
        );
        let signature = macs
            .iter()
            .map(|mac| format!("v1,{}", base64::encode(mac)))
            .collect::<Vec<_>>()
            .join(" ");
        Ok(SignatureHeaders {
            headers: vec![
                (Self::ID.to_owned(), message.id.clone()),
                (Self::TIMESTAMP.to_owned(), timestamp),
                (Self::SIGNATURE.to_owned(), signature),
            ],
        })
    }

    fn secret_encoding(&self) -> SecretEncoding {
        SecretEncoding::StandardWebhooks
    }

    fn is_default(&self) -> bool {
        true
    }
}
