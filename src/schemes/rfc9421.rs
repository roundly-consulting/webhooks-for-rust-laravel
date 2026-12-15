//! RFC 9421 HTTP message signatures, verified by sentinel.

use std::sync::Arc;

use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::async_trait;
use sentinel_for_rust_laravel::SentinelConfig;
use sentinel_for_rust_laravel::SentinelError;
use sentinel_for_rust_laravel::enums::SignatureRejection;
use sentinel_for_rust_laravel::events::HttpSignatureRejected;
use sentinel_for_rust_laravel::http::signatures;
use sentinel_for_rust_laravel::nonces;
use sentinel_for_rust_laravel::stores::KeyStores;

use super::{EndpointSecrets, IncomingWebhook, SignatureScheme, VerifiedWebhook};
use crate::enums::{RejectionReason, SecretSlot};
use crate::error::WebhooksError;
use crate::models::InboundEndpoint;
use crate::support::{clock, keys};

/// RFC 9421 HTTP message signatures, verified by sentinel against a signature profile (its
/// `max_age` / `clock_skew` replace the tolerance, its nonce store the replay check). The nonce is
/// verified unused but recorded only through the verdict's `commit`, once the delivery is
/// stored, so a request refused after verification can be resent as is. The key must be imported
/// into sentinel bound to **this** endpoint (owner `inbound_endpoint` + its id).
///
/// The delivery id comes from the `id_header` scheme option (default `webhook-id`); it counts as
/// signed only when the signature covers that header.
#[derive(Debug, Clone, Copy, Default)]
pub struct Rfc9421Scheme;

impl Rfc9421Scheme {
    /// The default id header.
    pub const DEFAULT_ID_HEADER: &'static str = "webhook-id";
    /// The components outbound requests sign (`@query` only when the URL has one).
    pub const OUTBOUND_COMPONENTS: [&'static str; 8] = [
        "@method",
        "@authority",
        "@path",
        "@query",
        "content-digest",
        "content-type",
        "webhook-id",
        "webhook-timestamp",
    ];
}

fn reason(rejection: Option<SignatureRejection>) -> RejectionReason {
    match rejection {
        Some(SignatureRejection::Missing) => RejectionReason::MissingSignature,
        Some(SignatureRejection::Replayed) => RejectionReason::Replayed,
        Some(SignatureRejection::TooOld | SignatureRejection::NotYetValid | SignatureRejection::Expired) => {
            RejectionReason::StaleTimestamp
        }
        _ => RejectionReason::InvalidSignature,
    }
}

async fn announce(rejection: SignatureRejection, key_id: Option<String>, method: &str, path: &str) {
    let event = HttpSignatureRejected {
        reason: rejection,
        key_id,
        method: method.to_owned(),
        path: path.to_owned(),
    };
    if let Err(error) = laravel::event::dispatch(event).await {
        laravel::report(error);
    }
}

fn lift(error: SentinelError) -> WebhooksError {
    match error.signature_rejection() {
        Some(rejection) => WebhooksError::rejected(reason(Some(rejection))),
        None => WebhooksError::Sentinel(error),
    }
}

#[async_trait]
// One verification in sentinel's order: authenticate, replay check, key binding, the id.
#[allow(clippy::too_many_lines)]
impl SignatureScheme for Rfc9421Scheme {
    async fn verify(
        &self,
        request: &IncomingWebhook,
        _secrets: &EndpointSecrets,
    ) -> Result<VerifiedWebhook, WebhooksError> {
        let Some(message) = &request.request else {
            return Err(WebhooksError::rejected(RejectionReason::MissingSignature));
        };
        let config = SentinelConfig::current();
        let webhooks = crate::config::WebhooksConfig::current();
        let configured = webhooks.rfc9421_profile.clone();
        let profile_name = request.option("profile").map_or(configured, str::to_owned);
        let profile = signatures::profile(&config, Some(&profile_name)).map_err(WebhooksError::Sentinel)?;
        let stores = KeyStores::current();
        let now = clock::now().as_second();
        let authenticated = match signatures::authenticate(&stores, message, profile, now).await {
            Ok(authenticated) => authenticated,
            Err(error) => {
                if let SentinelError::SignatureRejected { reason, key_id } = &error {
                    announce(*reason, key_id.clone(), &message.method, &message.path).await;
                }
                return Err(lift(error));
            }
        };
        let verified = &authenticated.signature;
        if let Some(nonce) = &verified.nonce
            && nonces::seen(&authenticated.scope, nonce)
                .await
                .map_err(WebhooksError::Sentinel)?
        {
            announce(
                SignatureRejection::Replayed,
                Some(verified.key_id.clone()),
                &message.method,
                &message.path,
            )
            .await;
            return Err(WebhooksError::rejected(RejectionReason::Replayed));
        }
        let owner = match (&verified.owner_type, &verified.owner_id) {
            (Some(kind), Some(id)) if kind == <InboundEndpoint as laravel::model::Model>::META.morph => {
                match crate::ids::parse_webhook_id(id) {
                    Some(id) => {
                        InboundEndpoint::query()
                            .filter(InboundEndpoint::id.eq(id))
                            .first()
                            .await?
                    }
                    None => None,
                }
            }
            _ => None,
        };
        if owner.is_none_or(|owner| owner.url_key != request.endpoint_key) {
            return Err(WebhooksError::rejected(RejectionReason::KeyNotBound));
        }
        let id_header = request
            .option("id_header")
            .unwrap_or(Self::DEFAULT_ID_HEADER)
            .to_ascii_lowercase();
        let mut id = request.header(&id_header).map(str::to_owned);
        let mut signed = verified
            .components
            .iter()
            .any(|component| component.to_ascii_lowercase() == id_header);
        // An `Idempotency-Key` only stands in for the id when it is accepted and not blank.
        let idempotency_key = webhooks.accept_idempotency_header
            && keys::normalised(request.header("idempotency-key").map(keys::header_key).as_deref()).is_some();
        if id.as_deref().is_none_or(str::is_empty)
            && !idempotency_key
            && let Some(nonce) = &verified.nonce
        {
            // No id header and no usable Idempotency-Key: the signed nonce is the delivery id.
            id = Some(format!("nonce:{nonce}"));
            signed = true;
        }
        let created = Timestamp::from_second(verified.created).ok();
        let replay_protected = verified.nonce.is_some();
        let commit = verified.nonce.clone().map(|nonce| {
            let scope = authenticated.scope.clone();
            let until = authenticated.until;
            let key_id = verified.key_id.clone();
            let (method, path) = (message.method.clone(), message.path.clone());
            Arc::new(move || {
                let (scope, nonce, key_id, method, path) = (
                    scope.clone(),
                    nonce.clone(),
                    key_id.clone(),
                    method.clone(),
                    path.clone(),
                );
                Box::pin(async move {
                    let rejection = if clock::now().as_second() >= until {
                        Some(SignatureRejection::TooOld)
                    } else if !nonces::remember(&scope, &nonce, Timestamp::from_second(until).unwrap_or(Timestamp::MAX))
                        .await
                        .map_err(WebhooksError::Sentinel)?
                    {
                        Some(SignatureRejection::Replayed)
                    } else {
                        None
                    };
                    if let Some(rejection) = rejection {
                        announce(rejection, Some(key_id), &method, &path).await;
                        return Err(WebhooksError::rejected(reason(Some(rejection))));
                    }
                    Ok(())
                })
                    as std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), WebhooksError>> + Send>>
            }) as super::Commit
        });
        Ok(VerifiedWebhook {
            delivery_id: id.filter(|id| !id.is_empty()),
            timestamp: created,
            event_type: None,
            id_is_signed: signed,
            slot: SecretSlot::Current,
            replay_protected,
            commit,
        })
    }

    fn signs_with_sentinel_key(&self) -> bool {
        true
    }
}
