//! An endpoint's valid secrets, handed to a scheme without exposing them.

use std::fmt;

use sentinel_for_rust_laravel::enums::Algorithm;
use sentinel_for_rust_laravel::macs;

use crate::enums::{SecretEncoding, SecretSlot};
use crate::support::secrets::key_bytes;

/// An endpoint's currently valid secrets (current first, then the previous one during a
/// rotation's grace). A scheme asks whether a MAC matches, or for the MACs of a message; every MAC
/// runs through sentinel (constant time over every secret, no early exit). `Debug` shows only
/// how many there are.
#[derive(Clone)]
pub struct EndpointSecrets {
    secrets: Vec<String>,
}

impl fmt::Debug for EndpointSecrets {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("EndpointSecrets")
            .field("secrets", &self.secrets.len())
            .finish()
    }
}

impl EndpointSecrets {
    /// The secrets, current first.
    #[must_use]
    pub fn new(secrets: Vec<String>) -> Self {
        Self { secrets }
    }

    /// Which secret the raw HMAC-SHA256 of `message` matches, or `None`.
    #[must_use]
    pub fn matches(&self, message: &[u8], mac: &[u8], encoding: SecretEncoding) -> Option<SecretSlot> {
        self.matches_with(message, mac, encoding, Algorithm::HmacSha256)
    }

    /// Which secret the raw MAC of `message` under `algorithm` matches, or `None`. A secret that
    /// does not decode under the encoding never matches.
    #[must_use]
    pub fn matches_with(
        &self,
        message: &[u8],
        mac: &[u8],
        encoding: SecretEncoding,
        algorithm: Algorithm,
    ) -> Option<SecretSlot> {
        let mut keys: Vec<Vec<u8>> = Vec::new();
        let mut positions: Vec<usize> = Vec::new();
        for (index, secret) in self.secrets.iter().take(macs::MAX_SECRETS).enumerate() {
            if let Some(bytes) = key_bytes(secret, encoding) {
                keys.push(bytes);
                positions.push(index);
            }
        }
        if keys.is_empty() {
            return None;
        }
        let refs: Vec<&[u8]> = keys.iter().map(Vec::as_slice).collect();
        let matched = macs::verify_with_secrets(message, mac, &refs, algorithm)
            .ok()
            .flatten()?;
        match positions.get(matched)? {
            0 => Some(SecretSlot::Current),
            _ => Some(SecretSlot::Previous),
        }
    }

    /// The raw HMAC-SHA256 of `message` under each secret that decodes, current first.
    #[must_use]
    pub fn sign(&self, message: &[u8], encoding: SecretEncoding) -> Vec<Vec<u8>> {
        self.sign_with(message, encoding, Algorithm::HmacSha256)
    }

    /// The raw MAC of `message` under `algorithm` and each secret that decodes, current first.
    #[must_use]
    pub fn sign_with(&self, message: &[u8], encoding: SecretEncoding, algorithm: Algorithm) -> Vec<Vec<u8>> {
        self.secrets
            .iter()
            .filter_map(|secret| key_bytes(secret, encoding))
            .filter_map(|bytes| macs::sign_with_secret(message, &bytes, algorithm).ok())
            .collect()
    }

    /// How many secrets there are.
    #[must_use]
    pub fn count(&self) -> usize {
        self.secrets.len()
    }
}
