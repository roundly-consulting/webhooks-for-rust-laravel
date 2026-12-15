//! Stores a verified delivery and queues its processing.

use laravel::model::{create, update};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::WebhooksConfig;
use crate::enums::{Direction, InboundStatus};
use crate::error::WebhooksError;
use crate::models::{InboundDelivery, InboundEndpoint, object};
use crate::sanitizer::{SanitizeContext, sanitize};
use crate::schemes::VerifiedWebhook;
use crate::support::{clock, json, keys, queues, stored};

/// An inbound delivery the pipeline accepted: its public id, and whether it duplicates one
/// already stored. Round-trips through sentinel's idempotency store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub(crate) struct AcceptedDelivery {
    pub id: String,
    pub duplicate: bool,
}

/// Stores a verified delivery (sanitized payload, allowlisted headers) and queues its
/// processing. Runs inside the idempotency run, so it happens once per delivery id. The unique
/// `(endpoint_id, idempotency_key)` index is the backstop when the idempotency store forgot the
/// id: the stored delivery is returned instead of a second one.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct AcceptInboundDelivery;

fn cut(text: &str, characters: usize) -> String {
    text.chars().take(characters).collect()
}

impl AcceptInboundDelivery {
    pub(crate) async fn execute(
        &self,
        endpoint: &InboundEndpoint,
        verified: &VerifiedWebhook,
        idempotency_key: &str,
        payload: Value,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<AcceptedDelivery, WebhooksError> {
        let config = WebhooksConfig::current();
        if let Some(existing) = Self::stored(endpoint, idempotency_key).await? {
            return Ok(AcceptedDelivery {
                id: existing.public_id,
                duplicate: true,
            });
        }
        // A scheme's type (an unsigned header, say) fits the column like the payload's.
        let event_type = verified
            .event_type
            .as_deref()
            .map(|event_type| cut(event_type, 191))
            .or_else(|| match payload.get("type") {
                Some(Value::String(event_type)) => Some(cut(event_type, 191)),
                _ => None,
            });
        let context = SanitizeContext {
            direction: Direction::Inbound,
            endpoint: package_toolkit_for_rust_laravel::reference::ModelRef::of(endpoint),
            event_type: event_type.clone(),
        };
        // Never store (or hand on) an unsanitized payload.
        let sanitized = sanitize(payload, &context).await?;
        let stored_payload = stored::write(&json::encode(&sanitized), &config)?;
        let now = clock::now();
        let mut kept: Vec<(String, String)> = Vec::new();
        for name in config.stored_headers() {
            if let Some((_, value)) = headers.iter().find(|(header, _)| *header == name) {
                kept.push((name, cut(value, 1000)));
            }
        }
        let public_id = keys::ulid()?;
        let row = (
            public_id.clone(),
            endpoint.id,
            idempotency_key.to_owned(),
            verified.delivery_id.as_deref().map(|id| cut(id, 255)),
            event_type,
            object(&kept),
            stored_payload,
            i64::try_from(body.len()).unwrap_or(i64::MAX),
            keys::sha256(body),
            verified.slot,
        );
        let commit = verified.clone();
        // The row and the request's single use (an RFC 9421 nonce) together: a copy that lost
        // the commit leaves no row, and a row that could not be written uses no nonce.
        let saved = laravel::db::transaction(async move |_| {
            let (public_id, endpoint_id, key, external_id, event_type, headers, payload, bytes, digest, slot) = row;
            let delivery = create!(InboundDelivery {
                public_id: public_id,
                endpoint_id: endpoint_id,
                idempotency_key: key,
                external_id: external_id,
                event_type: event_type,
                status: InboundStatus::Received,
                headers: Some(headers),
                payload: Some(payload),
                payload_bytes: bytes,
                payload_digest: digest,
                signature_slot: Some(slot),
                received_at: now,
            })
            .await?;
            commit.committed().await.map_err(laravel::Error::from)?;
            Ok(delivery)
        })
        .await
        .map_err(WebhooksError::lift);
        let delivery = match saved {
            Ok(delivery) => delivery,
            Err(error) if error.is_unique_violation() => {
                let existing = Self::stored(endpoint, idempotency_key).await?;
                return Ok(AcceptedDelivery {
                    id: existing.map_or_default(|existing| existing.public_id),
                    duplicate: true,
                });
            }
            Err(error) => return Err(error),
        };
        let mut touched = endpoint.clone();
        update!(touched {
            last_received_at: Some(now)
        })
        .await?;
        Self::queue(&delivery).await;
        Ok(AcceptedDelivery {
            id: delivery.public_id,
            duplicate: false,
        })
    }

    /// Whether a delivery under the key is stored.
    pub(crate) async fn is_stored(endpoint: &InboundEndpoint, idempotency_key: &str) -> Result<bool, WebhooksError> {
        Ok(Self::stored(endpoint, idempotency_key).await?.is_some())
    }

    async fn stored(
        endpoint: &InboundEndpoint,
        idempotency_key: &str,
    ) -> Result<Option<InboundDelivery>, WebhooksError> {
        Ok(InboundDelivery::not_trashed()
            .filter(InboundDelivery::endpoint_id.eq(endpoint.id))
            .filter(InboundDelivery::idempotency_key.eq(idempotency_key))
            .first()
            .await?)
    }

    /// A delivery stored but never queued (the queue was down) is queued by its duplicate: the
    /// one the duplicate was matched to.
    pub(crate) async fn requeue_stalled(
        endpoint: &InboundEndpoint,
        idempotency_key: &str,
        public_id: &str,
    ) -> Result<(), WebhooksError> {
        let delivery = if public_id.is_empty() {
            Self::stored(endpoint, idempotency_key).await?
        } else {
            InboundDelivery::not_trashed()
                .filter(InboundDelivery::endpoint_id.eq(endpoint.id))
                .filter(InboundDelivery::public_id.eq(public_id))
                .first()
                .await?
        };
        if let Some(delivery) = delivery
            && delivery.status == InboundStatus::Received
            && delivery.queued_at.is_none()
        {
            Self::queue(&delivery).await;
        }
        Ok(())
    }

    /// Queues the delivery's processing; when the queue is down the sweep queues it later.
    pub(crate) async fn queue(delivery: &InboundDelivery) {
        let config = WebhooksConfig::current();
        if let Err(error) = queues::inbound(delivery, false, &config).await {
            // Stored but not queued: the sweep queues it after `WEBHOOKS_INBOUND_REQUEUE_AFTER`.
            laravel::report(error);
            return;
        }
        if let Err(error) = queues::mark_queued(delivery.id).await {
            laravel::report(error);
        }
    }
}
