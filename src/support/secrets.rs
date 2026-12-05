//! Endpoint secrets: generated as `whsec_` + base64, or imported from the other side.

use crypto_for_rust_laravel::codec::base64;

use crate::config::WebhooksConfig;
use crate::enums::SecretEncoding;
use crate::error::WebhooksError;

/// The Standard Webhooks secret prefix.
pub(crate) const PREFIX: &str = "whsec_";

/// The longest secret an endpoint may import.
pub(crate) const MAX_IMPORTED_BYTES: usize = 1024;

/// A fresh `whsec_` secret of the configured length.
pub(crate) fn generate(config: &WebhooksConfig) -> Result<String, WebhooksError> {
    let length = usize::try_from(config.secret_bytes.get()).unwrap_or(32);
    let bytes = crypto_for_rust_laravel::random::bytes(length).map_err(|_| WebhooksError::RandomUnavailable)?;
    Ok(format!("{PREFIX}{}", base64::encode(bytes)))
}

/// An imported secret, checked: 1–1024 bytes, no control characters, usable as a key.
pub(crate) fn imported(secret: &str, encoding: SecretEncoding) -> Result<String, WebhooksError> {
    if secret.is_empty()
        || secret.len() > MAX_IMPORTED_BYTES
        || secret.bytes().any(|byte| byte < 0x20 || byte == 0x7f)
        || key_bytes(secret, encoding).is_none()
    {
        return Err(WebhooksError::InvalidSecret);
    }
    Ok(secret.to_owned())
}

/// The MAC key bytes behind `secret`; `None` when there are none.
pub(crate) fn key_bytes(secret: &str, encoding: SecretEncoding) -> Option<Vec<u8>> {
    if secret.is_empty() {
        return None;
    }
    // Standard Webhooks: the bytes behind `whsec_`. A secret without the prefix (imported from a
    // sender that hands out plain strings) is its own bytes.
    let encoded = match encoding {
        SecretEncoding::Raw => return Some(secret.as_bytes().to_vec()),
        SecretEncoding::StandardWebhooks => match secret.strip_prefix(PREFIX) {
            Some(encoded) => encoded,
            None => return Some(secret.as_bytes().to_vec()),
        },
    };
    base64::decode(encoded).ok().filter(|bytes| !bytes.is_empty())
}
