//! Keys and ids: inbound URL keys, delivery ids, idempotency keys and the wire ids.

use std::sync::LazyLock;

use crypto_for_rust_laravel::hash::{Digest, HashAlgorithm};
use regex::Regex;

use crate::error::WebhooksError;

/// The outbound wire id prefix (`webhook-id: msg_…`).
pub(crate) const ID_PREFIX: &str = "msg_";

static NONCE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r#";\s*nonce="((?:[^"\\]|\\.)*)""#).ok());

/// SHA-256 of `data`, as lower-case hex (PHP's `Crypto::digest()->hex()`).
pub(crate) fn sha256(data: impl AsRef<[u8]>) -> String {
    Digest::new(HashAlgorithm::Sha256).hex(data)
}

/// A fresh inbound URL key: 32 random alphanumeric characters (~190 bits).
pub(crate) fn url_key() -> Result<String, WebhooksError> {
    crypto_for_rust_laravel::random::alphanumeric(32).map_err(|_| WebhooksError::RandomUnavailable)
}

/// Whether `key` has a URL key's shape.
pub(crate) fn valid_url_key(key: &str) -> bool {
    key.len() == 32 && key.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

/// A fresh ULID (upper case), timed by the package clock.
pub(crate) fn ulid() -> Result<String, WebhooksError> {
    let millis = u64::try_from(laravel::now().timestamp().as_millisecond()).unwrap_or(0);
    let bytes = crypto_for_rust_laravel::random::bytes(10).map_err(|_| WebhooksError::RandomUnavailable)?;
    let mut random = [0_u8; 16];
    random[6..].copy_from_slice(&bytes);
    Ok(ulid::Ulid::from_parts(millis, u128::from_be_bytes(random)).to_string())
}

/// The public id of an outbound delivery: a fresh ULID, or — for a caller's own `id` — one
/// derived from the endpoint and the id, so a repeat finds the first delivery.
pub(crate) fn public_id(endpoint_id: crate::ids::WebhookId, id: Option<&str>) -> Result<String, WebhooksError> {
    let Some(id) = id else {
        return ulid();
    };
    let digest = sha256(format!("webhooks:send:{}:{id}", crate::ids::text(endpoint_id)));
    let mut bytes = [0_u8; 16];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(digest.get(index * 2..index * 2 + 2).unwrap_or("00"), 16).unwrap_or(0);
    }
    Ok(ulid::Ulid::from_bytes(bytes).to_string())
}

/// An idempotency key as stored: 1–255 printable ASCII bytes as is, else `sha256:<hex>`;
/// `None` for a blank key.
pub(crate) fn normalised(key: Option<&str>) -> Option<String> {
    let key = key?;
    if key.trim().is_empty() {
        return None;
    }
    if key.len() <= 255 && key.bytes().all(|byte| (0x20..=0x7e).contains(&byte)) {
        Some(key.to_owned())
    } else {
        Some(format!("sha256:{}", sha256(key)))
    }
}

/// An `Idempotency-Key` header's key: an RFC 9651 string (`"…"`) or a bare token.
pub(crate) fn header_key(value: &str) -> String {
    let value = value.trim();
    let value = if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
        &value[1..value.len() - 1]
    } else {
        value
    };
    value.trim().to_owned()
}

/// The `nonce` parameters of a `Signature-Input` header (RFC 9651 strings, unescaped).
pub(crate) fn nonces(signature_input: &str) -> Vec<String> {
    let Some(pattern) = NONCE.as_ref() else {
        return Vec::new();
    };
    pattern
        .captures_iter(signature_input)
        .filter_map(|captures| captures.get(1))
        .map(|nonce| {
            let mut out = String::new();
            let mut escaped = false;
            for character in nonce.as_str().chars() {
                if escaped || character != '\\' {
                    out.push(character);
                    escaped = false;
                } else {
                    escaped = true;
                }
            }
            out
        })
        .collect()
}

#[cfg(all(test, any(feature = "ulid-ids", feature = "uuid-ids")))]
mod tests {
    use super::*;

    #[cfg(feature = "ulid-ids")]
    #[test]
    fn a_ulid_endpoint_derives_public_ids_from_the_php_spelling() {
        // PHP's models mint lower-case ULIDs; the digest takes that spelling, so both runtimes give
        // a caller's own id the same public id.
        let endpoint = crate::ids::parse_webhook_id("01HZY3M5Q8V2N4K6R9T0W1X2Y3").unwrap();
        let lower = sha256("webhooks:send:01hzy3m5q8v2n4k6r9t0w1x2y3:order-1");
        let upper = sha256("webhooks:send:01HZY3M5Q8V2N4K6R9T0W1X2Y3:order-1");
        let id = public_id(endpoint, Some("order-1")).unwrap();
        let bytes: Vec<u8> = (0..16)
            .map(|index| u8::from_str_radix(&lower[index * 2..index * 2 + 2], 16).unwrap())
            .collect();
        assert_eq!(id, ulid::Ulid::from_bytes(bytes.try_into().unwrap()).to_string());
        assert_ne!(lower, upper);
    }

    #[cfg(feature = "uuid-ids")]
    #[test]
    fn a_uuid_endpoint_derives_public_ids_from_its_text() {
        let spelled = "0193b6a2-6f1e-7c3a-9d2b-4c5e6f708192";
        let endpoint = crate::ids::parse_webhook_id(spelled).unwrap();
        let digest = sha256(format!("webhooks:send:{spelled}:order-1"));
        let bytes: Vec<u8> = (0..16)
            .map(|index| u8::from_str_radix(&digest[index * 2..index * 2 + 2], 16).unwrap())
            .collect();
        assert_eq!(
            public_id(endpoint, Some("order-1")).unwrap(),
            ulid::Ulid::from_bytes(bytes.try_into().unwrap()).to_string()
        );
    }
}
