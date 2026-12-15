//! Test helpers: a correctly signed inbound request for an endpoint.

use std::sync::Arc;

use laravel::time::Timestamp;
use sentinel_for_rust_laravel::http::signatures::{self, SigningOptions};
use sentinel_for_rust_laravel::stores::KeyStores;
use serde_json::{Value, json};

use crate::data::SignedRequestData;
use crate::error::WebhooksError;
use crate::models::InboundEndpoint;
use crate::schemes::{DefaultScheme, EndpointSecrets, OutgoingWebhook, Rfc9421Scheme, SignatureHeaders, schemes};
use crate::support::{clock, json as php_json, keys};

/// Signs a custom scheme's request (for a scheme without `sign`).
pub type Signer = Arc<dyn Fn(&OutgoingWebhook, &EndpointSecrets) -> SignatureHeaders + Send + Sync>;

/// Builds a request signed exactly as a sender would sign it for `endpoint`: the default scheme,
/// any scheme that signs, RFC 9421 (with a sentinel key) or a closure. Turn it wrong on purpose
/// with [`tamper`](Self::tamper), [`stale_by`](Self::stale_by), [`unsigned`](Self::unsigned) or
/// [`without_header`](Self::without_header).
///
/// ```no_run
/// # use laravel::testing::prelude::*;
/// # use serde_json::json;
/// # use webhooks_for_rust_laravel::models::InboundEndpoint;
/// # use webhooks_for_rust_laravel::testing::SignedWebhookRequest;
/// # async fn demo(app: &Application, endpoint: &InboundEndpoint) -> laravel::Result<()> {
/// let data = SignedWebhookRequest::new(endpoint).payload(json!({"type": "invoice.paid"})).to_request().await?;
/// let mut request = app.post(data.path());
/// for (name, value) in &data.headers {
///     request = request.header(name.as_str(), value.as_str());
/// }
/// request.body(data.body).await.assert_status(202);
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct SignedWebhookRequest {
    endpoint: InboundEndpoint,
    body: Option<String>,
    payload: Value,
    id: Option<String>,
    at: Option<Timestamp>,
    secret: Option<String>,
    headers: Vec<(String, String)>,
    tamper: bool,
    stale_by: i64,
    previous: bool,
    key_id: Option<String>,
    unsigned: bool,
    without: Vec<String>,
    signer: Option<Signer>,
}

impl std::fmt::Debug for SignedWebhookRequest {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SignedWebhookRequest")
            .field("endpoint", &self.endpoint.id)
            .field("tamper", &self.tamper)
            .field("unsigned", &self.unsigned)
            .finish_non_exhaustive()
    }
}

fn set(headers: &mut Vec<(String, String)>, name: &str, value: String) {
    // Header names are case-insensitive: `content-type` replaces the default `Content-Type`.
    match headers.iter_mut().find(|(known, _)| known.eq_ignore_ascii_case(name)) {
        Some(entry) => entry.1 = value,
        None => headers.push((name.to_owned(), value)),
    }
}

/// Flips one character of the first signature, after its version prefix.
fn flip(signature: &str) -> String {
    let position = signature.find(',').map_or(0, |comma| comma + 2);
    let mut characters: Vec<char> = signature.chars().collect();
    if let Some(character) = characters.get_mut(position) {
        *character = if *character == 'A' { 'B' } else { 'A' };
    }
    characters.into_iter().collect()
}

impl SignedWebhookRequest {
    /// A request for `endpoint`: `{"type": "test.event", "data": {}}`, signed now with its
    /// current secret.
    #[must_use]
    pub fn new(endpoint: &InboundEndpoint) -> Self {
        Self {
            endpoint: endpoint.clone(),
            body: None,
            payload: json!({ "type": "test.event", "data": [] }),
            id: None,
            at: None,
            secret: None,
            headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
            tamper: false,
            stale_by: 0,
            previous: false,
            key_id: None,
            unsigned: false,
            without: Vec::new(),
            signer: None,
        }
    }

    /// The payload (JSON-encoded as the PHP twin encodes it).
    #[must_use]
    pub fn payload(mut self, payload: Value) -> Self {
        self.payload = payload;
        self.body = None;
        self
    }

    /// The exact body bytes (no JSON encoding).
    #[must_use]
    pub fn body(mut self, body: impl Into<String>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// The delivery id (default `msg_<ulid>`).
    #[must_use]
    pub fn id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    /// The signing time (default now).
    #[must_use]
    pub const fn at(mut self, at: Timestamp) -> Self {
        self.at = Some(at);
        self
    }

    /// Signs with this secret instead of the endpoint's.
    #[must_use]
    pub fn secret(mut self, secret: impl Into<String>) -> Self {
        self.secret = Some(secret.into());
        self
    }

    /// Adds (or replaces) a header.
    #[must_use]
    pub fn with_header(mut self, name: &str, value: impl Into<String>) -> Self {
        set(&mut self.headers, name, value.into());
        self
    }

    /// Flips one byte of the signature.
    #[must_use]
    pub const fn tamper(mut self) -> Self {
        self.tamper = true;
        self
    }

    /// Signs with a timestamp this many seconds in the past.
    #[must_use]
    pub const fn stale_by(mut self, seconds: i64) -> Self {
        self.stale_by = seconds;
        self
    }

    /// Signs with the endpoint's previous secret (rotation grace).
    #[must_use]
    pub const fn signed_with_previous(mut self) -> Self {
        self.previous = true;
        self
    }

    /// The sentinel key an RFC 9421 endpoint's request is signed with.
    #[must_use]
    pub fn key_id(mut self, key_id: impl Into<String>) -> Self {
        self.key_id = Some(key_id.into());
        self
    }

    /// Signs a custom scheme's request with this closure.
    #[must_use]
    pub fn sign_using(
        mut self,
        signer: impl Fn(&OutgoingWebhook, &EndpointSecrets) -> SignatureHeaders + Send + Sync + 'static,
    ) -> Self {
        self.signer = Some(Arc::new(signer));
        self
    }

    /// No signature at all (the default scheme still sends its id and timestamp).
    #[must_use]
    pub const fn unsigned(mut self) -> Self {
        self.unsigned = true;
        self
    }

    /// Drops a header after signing (`without_header("webhook-timestamp")`).
    #[must_use]
    pub fn without_header(mut self, name: &str) -> Self {
        self.without.push(name.to_ascii_lowercase());
        self
    }

    /// Sends an `Idempotency-Key` header.
    #[must_use]
    pub fn idempotency_key(self, key: impl Into<String>) -> Self {
        self.with_header("Idempotency-Key", key)
    }

    /// The request: its URI, headers and body.
    ///
    /// # Errors
    ///
    /// The request can't be signed as asked: a scheme that can't sign (and no
    /// [`sign_using`](Self::sign_using)), no secret, or no RFC 9421 key.
    pub async fn to_request(&self) -> Result<SignedRequestData, WebhooksError> {
        let body = self.body.clone().unwrap_or_else(|| php_json::encode(&self.payload));
        let id = match &self.id {
            Some(id) => id.clone(),
            None => format!("{}{}", keys::ID_PREFIX, keys::ulid()?),
        };
        let timestamp = clock::plus(self.at.map_or_else(clock::now, clock::whole), -self.stale_by);
        let uri = self.endpoint.url();
        let scheme = schemes().resolve(&self.endpoint.signature_scheme).ok();
        let data = if self.unsigned {
            let mut headers = self.headers.clone();
            // By the default scheme's own headers: what an unsigned Standard Webhooks request sends.
            if scheme.as_ref().is_some_and(|scheme| scheme.is_default()) {
                set(&mut headers, DefaultScheme::ID, id);
                set(
                    &mut headers,
                    DefaultScheme::TIMESTAMP,
                    timestamp.as_second().to_string(),
                );
            }
            SignedRequestData { uri, headers, body }
        } else if scheme.as_ref().is_some_and(|scheme| scheme.signs_with_sentinel_key()) {
            self.rfc9421(uri, &id, &timestamp.as_second().to_string(), body).await?
        } else {
            let message = OutgoingWebhook {
                id,
                timestamp,
                body,
                event_type: self.event_type(),
            };
            let secrets = EndpointSecrets::new(vec![self.chosen_secret()?]);
            let signed = match (&self.signer, &scheme) {
                (Some(signer), _) => signer(&message, &secrets),
                (None, Some(scheme)) if scheme.can_sign() => scheme.sign(&message, &secrets)?,
                _ => {
                    return Err(WebhooksError::SchemeCannotSign {
                        name: self.endpoint.signature_scheme.clone(),
                    });
                }
            };
            let mut headers = self.headers.clone();
            for (name, value) in signed.headers {
                set(&mut headers, &name, value);
            }
            let mut body = message.body;
            let default = self.signer.is_none() && scheme.as_ref().is_some_and(|scheme| scheme.is_default());
            if self.tamper && default {
                if let Some((_, value)) = headers.iter_mut().find(|(name, _)| name == DefaultScheme::SIGNATURE) {
                    *value = flip(value);
                }
            } else if self.tamper {
                // Another scheme's signature format is its own: change the signed bytes instead.
                body.push(' ');
            }
            SignedRequestData { uri, headers, body }
        };
        let without = &self.without;
        Ok(SignedRequestData {
            headers: data
                .headers
                .into_iter()
                .filter(|(name, _)| !without.contains(&name.to_ascii_lowercase()))
                .collect(),
            ..data
        })
    }

    fn chosen_secret(&self) -> Result<String, WebhooksError> {
        if let Some(secret) = &self.secret {
            return Ok(secret.clone());
        }
        let secret = if self.previous {
            self.endpoint.previous_secret.as_deref().cloned()
        } else {
            self.endpoint.secret.as_deref().cloned()
        };
        secret
            .filter(|secret| !secret.is_empty())
            .ok_or(WebhooksError::InvalidSecret)
    }

    fn event_type(&self) -> String {
        if self.body.is_some() {
            return "test.event".to_owned();
        }
        match self.payload.get("type") {
            Some(Value::String(kind)) if !kind.is_empty() => kind.clone(),
            _ => "test.event".to_owned(),
        }
    }

    async fn rfc9421(
        &self,
        uri: String,
        id: &str,
        timestamp: &str,
        body: String,
    ) -> Result<SignedRequestData, WebhooksError> {
        let key_id = self
            .key_id
            .clone()
            .or_else(|| {
                self.endpoint
                    .options()
                    .into_iter()
                    .find(|(name, _)| name == "key_id")
                    .map(|(_, value)| value)
            })
            .filter(|key_id| !key_id.is_empty())
            .ok_or(WebhooksError::SigningUnavailable)?;
        let mut headers = self.headers.clone();
        set(&mut headers, DefaultScheme::ID, id.to_owned());
        set(&mut headers, DefaultScheme::TIMESTAMP, timestamp.to_owned());
        let mut builder = http::Request::post(uri.as_str());
        for (name, value) in &headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        let request = builder
            .body(bytes::Bytes::from(body.clone()))
            .map_err(|_| WebhooksError::SigningUnavailable)?;
        let signed = signatures::sign(
            &KeyStores::current(),
            request,
            &key_id,
            &SigningOptions::new().components(Rfc9421Scheme::OUTBOUND_COMPONENTS),
        )
        .await?;
        for name in ["content-digest", "signature-input", "signature"] {
            if let Some(value) = signed.headers().get(name).and_then(|value| value.to_str().ok()) {
                let canonical = match name {
                    "content-digest" => "Content-Digest",
                    "signature-input" => "Signature-Input",
                    _ => "Signature",
                };
                set(&mut headers, canonical, value.to_owned());
            }
        }
        if self.tamper
            && let Some((_, value)) = headers.iter_mut().find(|(name, _)| name == "Signature")
        {
            *value = flip(value);
        }
        Ok(SignedRequestData { uri, headers, body })
    }
}

impl SignedRequestData {
    /// The URI's path (and query), for a test client that posts to a path.
    #[must_use]
    pub fn path(&self) -> String {
        match self.uri.split_once("://") {
            Some((_, rest)) => rest
                .find('/')
                .map_or_else(|| "/".to_owned(), |slash| rest[slash..].to_owned()),
            None => self.uri.clone(),
        }
    }
}
