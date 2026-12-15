//! The inbound pipeline.

use bytes::Bytes;
use http_body_util::{BodyExt, Limited};
use laravel::http::{Request, Response};
use sentinel_for_rust_laravel::SentinelError;
use sentinel_for_rust_laravel::enums::IdempotencyRejection;
use sentinel_for_rust_laravel::http::components::Message;
use serde_json::Value;

use super::{AcceptInboundDelivery, AcceptedDelivery, VerifyInboundRequest};
use crate::config::WebhooksConfig;
use crate::enums::{DuplicateResponse, RejectionReason};
use crate::error::WebhooksError;
use crate::events::{WebhookRejected, fire};
use crate::http::problem;
use crate::models::{InboundDelivery, InboundEndpoint};
use crate::schemes::{Rfc9421Scheme, VerifiedWebhook, schemes};
use crate::support::{idempotent, json, keys, limiter};

/// The inbound pipeline, in a fixed order: the first failure wins, and none of them stores or
/// queues anything:
///
/// 1. key shape (404);
/// 2. endpoint lookup: unknown, deleted and disabled all 404;
/// 3. rejection guard per endpoint + IP (429);
/// 4. size (413);
/// 5. content type (415), then the per-endpoint limit on verified deliveries (429, spent only
///    by a verified delivery);
/// 6. signature + timestamp (401; an RFC 9421 nonce checked unused, not yet recorded);
/// 7. JSON decode, arrays and objects only (400);
/// 8. replay / idempotency (200 duplicate or 409);
/// 9. store + commit the nonce + queue (202).
///
/// Processing never happens here, only on the queue.
#[derive(Debug, Clone, Copy, Default)]
pub struct ReceiveWebhook;

struct Sender {
    ip: String,
    user_agent: Option<String>,
}

impl ReceiveWebhook {
    /// Runs the pipeline for a request posted to the URL key `key`.
    ///
    /// # Errors
    ///
    /// A database, cache or queue failure (every refusal is a response).
    // The PHP pipeline's steps, in their order, read best as one function.
    // The pipeline's steps in the PHP twin's order, each a refusal or the next step.
    #[allow(clippy::too_many_lines)]
    pub async fn execute(&self, key: &str, request: Request) -> Result<Response, WebhooksError> {
        let config = WebhooksConfig::current();
        if !keys::valid_url_key(key) {
            return Ok(problem::response(RejectionReason::NotFound, &[], None));
        }
        let endpoint = InboundEndpoint::not_trashed()
            .filter(InboundEndpoint::url_key.eq(key))
            .first()
            .await?;
        // Unknown keys fire nothing: a stranger can't spam the host's listeners.
        let Some(endpoint) = endpoint else {
            return Ok(problem::response(RejectionReason::NotFound, &[], None));
        };
        let sender = Sender {
            ip: request.ip().to_string(),
            user_agent: request
                .header("user-agent")
                .map(|agent| agent.chars().take(255).collect()),
        };
        if !endpoint.enabled {
            return self
                .refuse(
                    &config,
                    &endpoint,
                    &sender,
                    RejectionReason::EndpointDisabled,
                    false,
                    None,
                )
                .await;
        }
        if let Some(wait) = limiter::rejections_exhausted(&config, endpoint.id, &sender.ip).await? {
            let flag = format!("rej:{}:{}", crate::ids::text(endpoint.id), sender.ip);
            return self.rate_limited(&config, &endpoint, &sender, &flag, wait).await;
        }
        let limit = endpoint
            .max_payload_bytes
            .unwrap_or_else(|| config.inbound_max_payload_bytes.get())
            .min(config.inbound_payload_ceiling.get());
        let declared = request.header("content-length").map(str::to_owned);
        if let Some(declared) = declared
            && !declared.is_empty()
            && declared.bytes().all(|byte| byte.is_ascii_digit())
            && declared.parse::<i64>().map_or(true, |declared| declared > limit)
        {
            return self
                .refuse(
                    &config,
                    &endpoint,
                    &sender,
                    RejectionReason::PayloadTooLarge,
                    true,
                    None,
                )
                .await;
        }
        let content_type = request.header("content-type").map(str::to_owned);
        // The request as sentinel reads it; the body joins it once read.
        let mut message = Message::incoming(&request, Bytes::new(), false);
        let Some(body) = read_body(request, limit).await else {
            return self
                .refuse(
                    &config,
                    &endpoint,
                    &sender,
                    RejectionReason::PayloadTooLarge,
                    true,
                    None,
                )
                .await;
        };
        message.body = body.clone();
        if !accepts_content_type(
            content_type.as_deref(),
            &endpoint.content_types().unwrap_or_else(|| config.content_types()),
        ) {
            return self
                .refuse(
                    &config,
                    &endpoint,
                    &sender,
                    RejectionReason::UnsupportedContentType,
                    true,
                    None,
                )
                .await;
        }
        let per_minute = endpoint
            .rate_limit_per_minute
            .unwrap_or_else(|| config.inbound_rate_limit.get());
        if let Some(wait) = limiter::deliveries_exhausted(&config, endpoint.id, per_minute).await? {
            let flag = format!("del:{}", crate::ids::text(endpoint.id));
            return self.rate_limited(&config, &endpoint, &sender, &flag, wait).await;
        }
        let headers = first_headers(&message);
        let id_header_value = |name: &str| {
            headers
                .iter()
                .find(|(header, _)| header == name)
                .map(|(_, value)| value.clone())
        };
        // Its single use (an RFC 9421 nonce) is committed only with the stored delivery.
        let verified = match VerifyInboundRequest.verify(&endpoint, message, true).await {
            Ok(verified) => verified,
            Err(WebhooksError::SignatureRejected { reason }) => {
                return self
                    .signature_refused(&config, &endpoint, &sender, &headers, reason)
                    .await;
            }
            Err(error) => return Err(error),
        };
        limiter::hit_delivery(&config, endpoint.id).await?;
        let Some(payload) = json::decode(&body) else {
            return self
                .refuse(&config, &endpoint, &sender, RejectionReason::InvalidPayload, true, None)
                .await;
        };
        let idempotency_key = match verified.delivery_id.as_deref().filter(|id| !id.is_empty()) {
            Some(id) => keys::normalised(Some(id)),
            None if config.accept_idempotency_header => keys::normalised(
                id_header_value("idempotency-key")
                    .map(|value| keys::header_key(&value))
                    .as_deref(),
            ),
            None => None,
        };
        // No delivery id at all (a scheme without one, and no Idempotency-Key): malformed.
        let Some(idempotency_key) = idempotency_key else {
            return self
                .refuse(
                    &config,
                    &endpoint,
                    &sender,
                    RejectionReason::MissingId,
                    false,
                    Some(400),
                )
                .await;
        };
        let result = self
            .store(
                &config,
                &endpoint,
                &verified,
                &idempotency_key,
                payload,
                &headers,
                &body,
            )
            .await;
        let accepted = match result {
            Ok(accepted) => accepted,
            Err(WebhooksError::Sentinel(SentinelError::Idempotency { rejection, .. })) => match rejection {
                IdempotencyRejection::Reused => {
                    return self
                        .refuse(
                            &config,
                            &endpoint,
                            &sender,
                            RejectionReason::IdempotencyKeyReused,
                            false,
                            None,
                        )
                        .await;
                }
                IdempotencyRejection::InProgress => {
                    return Ok(problem::response(
                        RejectionReason::InProgress,
                        &[("Retry-After", "1".to_owned())],
                        None,
                    ));
                }
                IdempotencyRejection::Unavailable
                    if AcceptInboundDelivery::is_stored(&endpoint, &idempotency_key).await? =>
                {
                    // An earlier request stored the delivery but the store could not keep its
                    // result: the retry is a duplicate.
                    return Ok(duplicate(&config));
                }
                _ => {
                    return Err(WebhooksError::Sentinel(SentinelError::Idempotency {
                        rejection,
                        retry_after: None,
                    }));
                }
            },
            Err(WebhooksError::SanitizerFailed) => {
                return Ok(problem::response(RejectionReason::SanitizerFailed, &[], None));
            }
            // A concurrent copy committed the nonce first (or the window closed meanwhile): this
            // copy stored nothing, and is answered like any replay.
            Err(WebhooksError::SignatureRejected { reason }) => {
                return self
                    .signature_refused(&config, &endpoint, &sender, &headers, reason)
                    .await;
            }
            Err(error) => return Err(error),
        };
        if accepted.duplicate {
            // A duplicate of a delivery stored while the queue was down queues it now.
            AcceptInboundDelivery::requeue_stalled(&endpoint, &idempotency_key, &accepted.id).await?;
            return Ok(duplicate(&config));
        }
        Ok(problem::accepted(&accepted.id))
    }

    /// The idempotency run: once per delivery id per endpoint, fingerprinted by the body digest.
    /// An id the signature doesn't cover gets a second guard on the body itself, so a captured
    /// delivery resent under a fresh id header is still a duplicate, unless the scheme already
    /// refuses a second use of the request (a verified RFC 9421 nonce).
    #[allow(clippy::too_many_arguments)] // one step of the pipeline, with the pipeline's state
    async fn store(
        &self,
        config: &WebhooksConfig,
        endpoint: &InboundEndpoint,
        verified: &VerifiedWebhook,
        idempotency_key: &str,
        payload: Value,
        headers: &[(String, String)],
        body: &[u8],
    ) -> Result<AcceptedDelivery, WebhooksError> {
        let digest = keys::sha256(body);
        let scope = format!("webhooks:in:{}", crate::ids::text(endpoint.id));
        let mut ttl = config.dedupe_ttl.get();
        let stored = std::sync::Mutex::new(None::<AcceptedDelivery>);
        let accept = async || -> Result<AcceptedDelivery, WebhooksError> {
            let accepted = AcceptInboundDelivery
                .execute(endpoint, verified, idempotency_key, payload, headers, body)
                .await?;
            *stored.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(accepted.clone());
            Ok(accepted)
        };
        let run = async || -> Result<AcceptedDelivery, WebhooksError> {
            let (accepted, replayed) =
                idempotent::run_value(idempotency_key, &scope, &digest, config.dedupe_ttl.get(), accept).await?;
            Ok(AcceptedDelivery {
                duplicate: replayed || accepted.duplicate,
                ..accepted
            })
        };
        let signed_id = verified.id_is_signed && verified.delivery_id.as_deref().is_some_and(|id| !id.is_empty());
        let outcome = if verified.replay_protected || signed_id {
            run().await
        } else {
            let no_timestamp = verified.timestamp.is_none();
            if !no_timestamp {
                // A timestamp checked against the tolerance refuses the captured request once it
                // is past it; an RFC 9421 `created` is bounded by the profile's max_age instead.
                let rfc9421 = schemes()
                    .resolve(&endpoint.signature_scheme)
                    .is_ok_and(|scheme| scheme.signs_with_sentinel_key());
                if !rfc9421 {
                    ttl = (2 * endpoint.tolerance_seconds.unwrap_or_else(|| config.tolerance.get())).max(60);
                }
            }
            let guarded = async || -> Result<AcceptedDelivery, WebhooksError> {
                if no_timestamp && let Some(twin) = stored_twin(endpoint, &digest).await? {
                    return Ok(twin);
                }
                run().await
            };
            idempotent::run_value(
                &format!("body:{digest}"),
                &format!("{scope}:body"),
                &digest,
                ttl,
                guarded,
            )
            .await
            .map(|(accepted, replayed)| AcceptedDelivery {
                duplicate: replayed || accepted.duplicate,
                ..accepted
            })
        };
        match outcome {
            Ok(accepted) => Ok(accepted),
            Err(error) => {
                // Stored and queued by this request, then the idempotency store failed to keep
                // the result: the delivery is accepted all the same (a retry is a duplicate).
                let stored = stored.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                match stored {
                    Some(accepted) if !accepted.duplicate => {
                        laravel::report(error);
                        Ok(accepted)
                    }
                    _ => Err(error),
                }
            }
        }
    }

    /// A replayed request is a duplicate when its delivery is stored; every other refusal counts
    /// against the rejection guard.
    async fn signature_refused(
        &self,
        config: &WebhooksConfig,
        endpoint: &InboundEndpoint,
        sender: &Sender,
        headers: &[(String, String)],
        reason: RejectionReason,
    ) -> Result<Response, WebhooksError> {
        if reason == RejectionReason::Replayed && replay_of_stored(endpoint, headers).await? {
            return Ok(duplicate(config));
        }
        self.refuse(config, endpoint, sender, reason, true, None).await
    }

    async fn refuse(
        &self,
        config: &WebhooksConfig,
        endpoint: &InboundEndpoint,
        sender: &Sender,
        reason: RejectionReason,
        hit: bool,
        status: Option<u16>,
    ) -> Result<Response, WebhooksError> {
        if hit {
            limiter::hit_rejection(config, endpoint.id, &sender.ip).await?;
        }
        announce(endpoint, sender, reason, status.unwrap_or_else(|| reason.status())).await;
        Ok(problem::response(reason, &[], status))
    }

    async fn rate_limited(
        &self,
        config: &WebhooksConfig,
        endpoint: &InboundEndpoint,
        sender: &Sender,
        flag: &str,
        wait: i64,
    ) -> Result<Response, WebhooksError> {
        if limiter::first_in_window(config, flag).await? {
            announce(endpoint, sender, RejectionReason::RateLimited, 429).await;
        }
        Ok(problem::response(
            RejectionReason::RateLimited,
            &[("Retry-After", wait.to_string())],
            None,
        ))
    }
}

async fn announce(endpoint: &InboundEndpoint, sender: &Sender, reason: RejectionReason, status: u16) {
    fire(WebhookRejected {
        endpoint_id: endpoint.id,
        reason,
        status,
        ip: Some(sender.ip.clone()),
        user_agent: sender.user_agent.clone(),
    })
    .await;
}

fn duplicate(config: &WebhooksConfig) -> Response {
    if config.duplicate_response() == DuplicateResponse::Accept {
        problem::duplicate()
    } else {
        problem::response(RejectionReason::Conflict, &[], None)
    }
}

/// A delivery of this endpoint with the same body, still in the log.
async fn stored_twin(endpoint: &InboundEndpoint, digest: &str) -> Result<Option<AcceptedDelivery>, WebhooksError> {
    Ok(InboundDelivery::not_trashed()
        .filter(InboundDelivery::endpoint_id.eq(endpoint.id))
        .filter(InboundDelivery::payload_digest.eq(digest))
        .first()
        .await?
        .map(|twin| AcceptedDelivery {
            id: twin.public_id,
            duplicate: true,
        }))
}

/// An RFC 9421 nonce seen before is a duplicate only when its delivery is stored. The delivery
/// may be stored under its id header, its `Idempotency-Key` or (neither sent) its nonce.
async fn replay_of_stored(endpoint: &InboundEndpoint, headers: &[(String, String)]) -> Result<bool, WebhooksError> {
    let header = |name: &str| {
        headers
            .iter()
            .find(|(header, _)| header == name)
            .map(|(_, value)| value.as_str())
    };
    let id_header = endpoint
        .options()
        .into_iter()
        .find(|(name, _)| name == "id_header")
        // As the scheme reads it: trimmed, and blank means the default.
        .map(|(_, value)| value.trim().to_ascii_lowercase())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| Rfc9421Scheme::DEFAULT_ID_HEADER.to_owned());
    let mut candidates: Vec<String> = Vec::new();
    candidates.extend(keys::normalised(header(&id_header)));
    // As the pipeline reads it: an `Idempotency-Key` counts only when accepted.
    if WebhooksConfig::current().accept_idempotency_header {
        candidates.extend(keys::normalised(
            header("idempotency-key").map(keys::header_key).as_deref(),
        ));
    }
    for nonce in keys::nonces(header("signature-input").unwrap_or_default()) {
        candidates.extend(keys::normalised(Some(&format!("nonce:{nonce}"))));
    }
    if candidates.is_empty() {
        return Ok(false);
    }
    Ok(InboundDelivery::not_trashed()
        .filter(InboundDelivery::endpoint_id.eq(endpoint.id))
        .filter(InboundDelivery::idempotency_key.is_in(candidates))
        .exists()
        .await?)
}

/// The body, read at most `limit` bytes; `None` when it is over the limit (or unreadable).
async fn read_body(request: Request, limit: i64) -> Option<Bytes> {
    let (_, body) = request.into_http().into_parts();
    let limit = usize::try_from(limit).unwrap_or(usize::MAX);
    Limited::new(body, limit)
        .collect()
        .await
        .ok()
        .map(http_body_util::Collected::to_bytes)
}

pub(crate) fn accepts_content_type(header: Option<&str>, allowed: &[String]) -> bool {
    let Some(header) = header else {
        return false;
    };
    let media = header.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    // PHP's pattern: the allowed type quoted, each `*` one or more token characters.
    allowed
        .iter()
        .any(|allowed| *allowed == media || wildcard_matches(allowed.as_bytes(), media.as_bytes()))
}

/// A media type character the PHP twin's `[a-z0-9!#$&^_.+-]` admits.
fn is_token(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"!#$&^_.+-".contains(&byte)
}

/// A media type pattern where each `*` stands for one or more token characters.
///
/// The header is attacker-controlled and read before any signature check, so this walks it
/// once, keeping the set of pattern positions still alive (a Thompson simulation): time is
/// linear in the header for a given pattern, never quadratic.
fn wildcard_matches(pattern: &[u8], subject: &[u8]) -> bool {
    // A `*` is a mandatory token character followed by a loop over more of them.
    #[derive(Clone, Copy)]
    enum Step {
        Byte(u8),
        Token,
        Tokens,
    }
    let mut steps: Vec<Step> = Vec::with_capacity(pattern.len() * 2);
    for &byte in pattern {
        if byte == b'*' {
            steps.extend([Step::Token, Step::Tokens]);
        } else {
            steps.push(Step::Byte(byte));
        }
    }
    let accept = steps.len();
    // Adds `state` and every state a looping step can skip to.
    let close = |set: &mut Vec<bool>, mut state: usize| {
        while state <= accept && !set[state] {
            set[state] = true;
            if matches!(steps.get(state), Some(Step::Tokens)) {
                state += 1;
            } else {
                break;
            }
        }
    };
    let mut current = vec![false; accept + 1];
    let mut next = vec![false; accept + 1];
    close(&mut current, 0);
    for &byte in subject {
        next.fill(false);
        for (state, alive) in current.iter().enumerate() {
            if !*alive {
                continue;
            }
            match steps.get(state) {
                Some(Step::Byte(expected)) if *expected == byte => close(&mut next, state + 1),
                Some(Step::Token) if is_token(byte) => close(&mut next, state + 1),
                Some(Step::Tokens) if is_token(byte) => close(&mut next, state),
                _ => {}
            }
        }
        if !next.contains(&true) {
            return false;
        }
        std::mem::swap(&mut current, &mut next);
    }
    current[accept]
}

/// Lower-cased header names, the first value of each.
fn first_headers(message: &Message) -> Vec<(String, String)> {
    let mut headers: Vec<(String, String)> = Vec::new();
    for (name, value) in &message.headers {
        if !headers.iter().any(|(known, _)| known == name) {
            headers.push((name.clone(), value.clone()));
        }
    }
    headers
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn accepts(header: &str, allowed: &[&str]) -> bool {
        let allowed: Vec<String> = allowed.iter().map(|&text| text.to_owned()).collect();
        accepts_content_type(Some(header), &allowed)
    }

    #[test]
    fn wildcards_match_as_the_php_pattern_does() {
        assert!(accepts("application/vnd.acme+json", &["application/*+json"]));
        assert!(accepts("application/a+b+json; charset=utf-8", &["application/*+json"]));
        assert!(!accepts("application/+json", &["application/*+json"]));
        assert!(!accepts("application/x y+json", &["application/*+json"]));
        assert!(!accepts("application/vnd+jsonx", &["application/*+json"]));
        assert!(accepts("text/plain", &["*/*"]));
        assert!(!accepts("text/", &["*/*"]));
        assert!(accepts("a/b-c-d", &["*/*-*"]));
        assert!(!accepts("a/b-", &["*/*-*"]));
        assert!(!accepts("application/json", &[]));
    }

    #[test]
    fn a_huge_content_type_is_matched_in_linear_time() {
        let header = format!("application/{}", "a".repeat(200_000));
        let started = Instant::now();
        assert!(!accepts(&header, &["application/*+json"]));
        assert!(accepts(&format!("{header}+json"), &["application/*+json"]));
        assert!(
            // Quadratic took ~10 s here in a release build (minutes in debug); linear is a
            // fraction of a second, with room for a loaded CI runner.
            started.elapsed() < Duration::from_secs(5),
            "{:?}",
            started.elapsed()
        );
    }
}
