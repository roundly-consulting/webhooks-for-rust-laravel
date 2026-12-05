//! Verifies an inbound request's signature only.

use bytes::Bytes;
use sentinel_for_rust_laravel::http::components::Message;

use crate::config::WebhooksConfig;
use crate::enums::RejectionReason;
use crate::error::WebhooksError;
use crate::models::InboundEndpoint;
use crate::schemes::{EndpointSecrets, IncomingWebhook, VerifiedWebhook, schemes};
use crate::support::clock;

/// Verifies a request's signature and timestamp with the endpoint's scheme, and nothing else: no
/// dedupe, no size check, nothing stored. What the pipeline's signature step runs, and what
/// `inbound().verify(..)` offers a host that mounts its own flow.
#[derive(Debug, Clone, Copy, Default)]
pub struct VerifyInboundRequest;

impl VerifyInboundRequest {
    /// Verifies `message` (the request as sentinel reads it, with its body) and records its
    /// single use (an RFC 9421 nonce).
    ///
    /// # Errors
    ///
    /// [`WebhooksError::SignatureRejected`] with the reason.
    pub async fn execute(
        &self,
        endpoint: &InboundEndpoint,
        message: Message,
    ) -> Result<VerifiedWebhook, WebhooksError> {
        self.verify(endpoint, message, false).await
    }

    /// Verifies; with `defer_commit` the verdict's commit is the caller's to run.
    pub(crate) async fn verify(
        &self,
        endpoint: &InboundEndpoint,
        message: Message,
        defer_commit: bool,
    ) -> Result<VerifiedWebhook, WebhooksError> {
        let Ok(scheme) = schemes().resolve(&endpoint.signature_scheme) else {
            return Err(WebhooksError::rejected(RejectionReason::UnknownScheme));
        };
        let config = WebhooksConfig::current();
        let mut headers: Vec<(String, String)> = Vec::new();
        for (name, value) in &message.headers {
            if !headers.iter().any(|(known, _)| known == name) {
                headers.push((name.clone(), value.clone()));
            }
        }
        let incoming = IncomingWebhook {
            headers,
            body: Bytes::clone(&message.body),
            received_at: clock::now(),
            endpoint_key: endpoint.url_key.clone(),
            tolerance_seconds: endpoint.tolerance_seconds.unwrap_or_else(|| config.tolerance.get()),
            scheme_options: endpoint.options(),
            request: Some(message),
        };
        let verified = scheme
            .verify(&incoming, &EndpointSecrets::new(endpoint.active_secrets()))
            .await?;
        if defer_commit {
            Ok(verified)
        } else {
            verified.committed().await
        }
    }
}
