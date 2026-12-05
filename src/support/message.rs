//! A request as sentinel reads it, its body included.

use bytes::Bytes;
use http_body_util::{BodyExt, Limited};
use laravel::http::Request;
use sentinel_for_rust_laravel::http::components::Message;

use crate::config::WebhooksConfig;
use crate::error::WebhooksError;

/// Reads `request` (its body up to `WEBHOOKS_INBOUND_PAYLOAD_CEILING`).
pub(crate) async fn read(request: Request) -> Result<Message, WebhooksError> {
    let limit = WebhooksConfig::current().inbound_payload_ceiling.get();
    let mut message = Message::incoming(&request, Bytes::new(), false);
    let (_, body) = request.into_http().into_parts();
    let cap = usize::try_from(limit).unwrap_or(usize::MAX);
    let Ok(collected) = Limited::new(body, cap).collect().await else {
        return Err(WebhooksError::PayloadTooLarge {
            bytes: cap.saturating_add(1),
            limit,
        });
    };
    message.body = collected.to_bytes();
    Ok(message)
}
