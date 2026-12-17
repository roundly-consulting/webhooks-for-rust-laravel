//! One attempt of an outbound delivery.

use std::time::{Duration, Instant};

use bytes::{Bytes, BytesMut};
use http_client_rate_limits_for_rust_laravel::{RateLimitError, rate_limits};
use laravel::http::client;
use laravel::model::{create, update};
use laravel::time::Timestamp;
use safe_fetch_for_rust_laravel::{GuardedRequest, Reason, SafeFetchError, urls};
use sentinel_for_rust_laravel::http::signatures::{self, SigningOptions};
use sentinel_for_rust_laravel::stores::KeyStores;

use super::{DisableOutboundEndpoint, RecordEndpointFailure, ScheduleRetry};
use crate::config::WebhooksConfig;
use crate::enums::{AttemptError, DisableReason, OutboundStatus};
use crate::error::WebhooksError;
use crate::events::{DeliveryFailed, DeliverySucceeded, fire};
use crate::models::{OutboundAttempt, OutboundDelivery, OutboundEndpoint};
use crate::schemes::{DefaultScheme, EndpointSecrets, OutgoingWebhook, Rfc9421Scheme, schemes};
use crate::support::backoff::Backoff;
use crate::support::{body, clock, committed, headers, policy, stored};

/// Seconds a claim outlives the request's own time budget.
const CLAIM_SLACK: i64 = 30;

/// The redirect statuses that keep the method and the body (the only ones followed).
const FOLLOWED: [u16; 2] = [307, 308];

/// Headers that survive a redirect to another origin (the signature is made again per hop).
const CROSS_ORIGIN: [&str; 4] = [
    "user-agent",
    "content-type",
    DefaultScheme::ID,
    DefaultScheme::TIMESTAMP,
];

/// How an attempt ended for its job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Delivered {
    /// Recorded (or nothing to do).
    Done,
    /// A throttle handed the job back to the queue, for this many seconds.
    Released(i64),
}

/// What one attempt produced.
#[derive(Debug, Clone, Default)]
struct Outcome {
    status: Option<i64>,
    response_body: Option<String>,
    truncated: bool,
    retry_after: Option<i64>,
    remote_address: Option<String>,
    error: Option<AttemptError>,
    error_message: Option<String>,
    terminal: bool,
    duration_ms: i64,
}

impl Outcome {
    fn succeeded(&self) -> bool {
        self.error.is_none() && self.status.is_some_and(|status| (200..300).contains(&status))
    }

    fn failure(error: AttemptError, message: String, terminal: bool, clock: Instant) -> Self {
        Self {
            error: Some(error),
            error_message: Some(message),
            terminal,
            duration_ms: elapsed(clock),
            ..Self::default()
        }
    }
}

/// An answer before its excerpt is read.
struct Answer {
    status: u16,
    retry_after: Option<i64>,
    remote_address: Option<String>,
    excerpt: (Option<String>, bool),
}

/// Why an attempt produced no answer.
enum Failed {
    Guard(SafeFetchError),
    Client(client::Error),
    Signing,
    TimedOut,
    Refused(Reason),
    Throttled(RateLimitError),
    Unexpected(String),
}

impl Failed {
    /// An unexpected failure: reported (as the PHP twin's `report()`), recorded by its name only.
    fn unexpected(name: &str, error: impl Into<laravel::Error>) -> Self {
        laravel::report(error);
        Self::Unexpected(name.to_owned())
    }
}

/// One attempt of an outbound delivery, run by the `DeliverWebhook` job:
///
/// 1. claim the row with the job's dispatch token (a duplicate or superseded job finds nothing);
/// 2. a disabled or deleted endpoint cancels the delivery, with no request;
/// 3. throttle per endpoint (http-client-rate-limits), before any DNS lookup; a throttle parks
///    the row and uses no attempt;
/// 4. vet and pin the destination on every hop (safe-fetch), sign with a fresh timestamp, POST
///    the stored body, read a capped answer and flag a cut;
/// 5. record the attempt and classify: 2xx succeeds, 410 disables, a blocked destination fails
///    for good, anything else retries with backoff (`Retry-After` honoured) until
///    `max_attempts`; an unexpected failure too (`unexpected`), which never counts against the
///    endpoint.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct AttemptDelivery;

impl AttemptDelivery {
    /// Runs one attempt. `parkable`: a released job really goes back onto a queue (not under
    /// `sync`, where a release is a no-op and the delivery would vanish).
    pub(crate) async fn execute(
        &self,
        delivery_id: crate::ids::WebhookId,
        token: &str,
        parkable: bool,
    ) -> Result<Delivered, WebhooksError> {
        let config = WebhooksConfig::current();
        let Some(mut delivery) = Self::claim(delivery_id, token, &config).await? else {
            return Ok(Delivered::Done);
        };
        let endpoint = match OutboundEndpoint::not_trashed()
            .filter(OutboundEndpoint::id.eq(delivery.endpoint_id))
            .first()
            .await
        {
            Ok(endpoint) => endpoint,
            Err(error) if stored::undecodable(&error) => {
                // A row whose encrypted columns no longer decrypt (a rotated APP_KEY, a corrupt
                // value): still an attempt, recorded `unexpected` and retried until
                // `max_attempts` ends it, as the PHP twin's lazy cast does. Left unrecorded, the
                // claimed row would loop through the sweep forever.
                laravel::report(error);
                let outcome = Outcome::failure(
                    AttemptError::Unexpected,
                    "DecryptException".to_owned(),
                    false,
                    Instant::now(),
                );
                if Self::still_owned(delivery.id, token).await? {
                    self.record(&mut delivery, None, clock::now(), outcome, &config).await?;
                }
                return Ok(Delivered::Done);
            }
            Err(error) => return Err(error.into()),
        };
        let Some(mut endpoint) = endpoint.filter(|endpoint| endpoint.enabled) else {
            update!(delivery {
                status: OutboundStatus::Cancelled,
                claimed_until: None::<Timestamp>,
                dispatch_token: None::<String>,
                next_attempt_at: None::<Timestamp>,
            })
            .await?;
            return Ok(Delivered::Done);
        };

        let started = clock::now();
        let clock = Instant::now();
        let outcome = match self.send(&delivery, &endpoint, &config).await {
            Ok(answer) => Self::outcome(answer, clock),
            Err(Failed::Throttled(RateLimitError::JobReleased { delay_seconds, .. })) => {
                let delay = i64::try_from(delay_seconds).unwrap_or(i64::MAX);
                Self::park(&mut delivery, delay, parkable, &config).await?;
                return Ok(if parkable {
                    Delivered::Released(delay.max(1))
                } else {
                    Delivered::Done
                });
            }
            Err(Failed::Throttled(RateLimitError::RateLimitExceeded { delay_ms, .. })) => {
                Self::park(&mut delivery, (delay_ms + 999) / 1000, false, &config).await?;
                return Ok(Delivered::Done);
            }
            Err(Failed::Throttled(error)) => {
                laravel::report(error);
                Outcome::failure(AttemptError::Unexpected, "RateLimitError".to_owned(), false, clock)
            }
            Err(Failed::Guard(error)) => Self::guard_failure(error, clock),
            Err(Failed::Client(error)) => Self::connection_failure(error, clock),
            Err(Failed::TimedOut) => Outcome::failure(
                AttemptError::Timeout,
                AttemptError::Timeout.as_str().to_owned(),
                false,
                clock,
            ),
            Err(Failed::Refused(reason)) => {
                Outcome::failure(AttemptError::from_reason(reason), reason.to_string(), true, clock)
            }
            Err(Failed::Signing) => {
                Outcome::failure(AttemptError::Signing, "signing_unavailable".to_owned(), true, clock)
            }
            Err(Failed::Unexpected(name)) => Outcome::failure(AttemptError::Unexpected, name, false, clock),
        };

        // An attempt that outlived its claim may have been recorded `worker_lost` and dispatched
        // again by the sweep meanwhile: then it is no longer this job's to record.
        if !Self::still_owned(delivery.id, token).await? {
            return Ok(Delivered::Done);
        }
        self.record(&mut delivery, Some(&mut endpoint), started, outcome, &config)
            .await?;
        Ok(Delivered::Done)
    }

    /// The worker died, or the job failed past its error budget: hand the row to the sweep.
    pub(crate) async fn abandon(delivery_id: crate::ids::WebhookId, token: &str) -> Result<(), WebhooksError> {
        update!(OutboundDelivery::not_trashed()
            .filter(OutboundDelivery::id.eq(delivery_id))
            .filter(OutboundDelivery::dispatch_token.eq(token))
            .filter(OutboundDelivery::status.is_in([OutboundStatus::Pending, OutboundStatus::Retrying, OutboundStatus::Sending])) {
            status: OutboundStatus::Retrying,
            next_attempt_at: Some(clock::plus(clock::now(), 60)),
            claimed_until: None::<Timestamp>,
            dispatch_token: None::<String>,
        })
        .await?;
        Ok(())
    }

    async fn claim(
        delivery_id: crate::ids::WebhookId,
        token: &str,
        config: &WebhooksConfig,
    ) -> Result<Option<OutboundDelivery>, WebhooksError> {
        let now = clock::now();
        let until = clock::plus(
            now,
            config.connect_timeout.get() + config.total_timeout.get() + CLAIM_SLACK,
        );
        let claimed = update!(OutboundDelivery::not_trashed()
            .filter(OutboundDelivery::id.eq(delivery_id))
            .filter(OutboundDelivery::dispatch_token.eq(token))
            .filter(OutboundDelivery::status.is_in([OutboundStatus::Pending, OutboundStatus::Retrying]))
            .filter(OutboundDelivery::claimed_until.is_null() | OutboundDelivery::claimed_until.lt(now)) {
            status: OutboundStatus::Sending,
            claimed_until: Some(until),
        })
        .await?;
        if claimed != 1 {
            return Ok(None);
        }
        Ok(OutboundDelivery::query()
            .filter(OutboundDelivery::id.eq(delivery_id))
            .first()
            .await?)
    }

    /// Re-takes the claim for the moment of recording, only while this job's token still holds
    /// the row in `sending`.
    async fn still_owned(delivery_id: crate::ids::WebhookId, token: &str) -> Result<bool, WebhooksError> {
        let owned = update!(OutboundDelivery::not_trashed()
            .filter(OutboundDelivery::id.eq(delivery_id))
            .filter(OutboundDelivery::dispatch_token.eq(token))
            .filter(OutboundDelivery::status.eq(OutboundStatus::Sending)) {
            claimed_until: Some(clock::plus(clock::now(), CLAIM_SLACK)),
        })
        .await?;
        Ok(owned == 1)
    }

    async fn send(
        &self,
        delivery: &OutboundDelivery,
        endpoint: &OutboundEndpoint,
        config: &WebhooksConfig,
    ) -> Result<Answer, Failed> {
        let per_minute = endpoint
            .rate_limit_per_minute
            .unwrap_or_else(|| config.outbound_rate_limit.get());
        let limiter = rate_limits()
            .await
            .map_err(|error| Failed::unexpected("RateLimitError", error))?;
        let limit = limiter
            .releasing_job()
            .per_minute(u32::try_from(per_minute).unwrap_or(u32::MAX).max(1))
            .by(format!("webhooks:out:{}", crate::ids::text(endpoint.id)))
            .adaptive(true)
            .max_wait(Duration::from_secs(u64::try_from(config.max_delay.get()).unwrap_or(0)));
        let budget = Duration::from_secs(u64::try_from(config.total_timeout.get()).unwrap_or(30));
        let transfer = limit.handle(async {
            // The whole transfer, the body included, within the time budget. Boxed: the transfer
            // future is large (clippy `large_futures` on Laravel Rust 0.4).
            tokio::time::timeout(budget, Box::pin(self.transfer(delivery, endpoint, config)))
                .await
                .unwrap_or(Err(Failed::TimedOut))
        });
        let (answer, response_headers) = match transfer.await {
            Ok(result) => result?,
            Err(error) => return Err(Failed::Throttled(error)),
        };
        if let Err(error) = limit.adapt(&response_headers).await {
            tracing::warn!(%error, "webhooks: the outbound rate limit could not adapt");
        }
        let retry_after = limiter
            .retry_after(&response_headers)
            .map(|wait| i64::try_from(wait.as_secs()).unwrap_or(i64::MAX));
        Ok(Answer { retry_after, ..answer })
    }

    /// The stored body. Never `""` signed in its place: a body that no longer decrypts (or was
    /// pruned meanwhile) is an unexpected failure, and nothing is sent.
    fn body(delivery: &OutboundDelivery) -> Result<String, Failed> {
        delivery.sent_body().ok_or_else(|| {
            if delivery.body.is_some() {
                Failed::unexpected("DecryptException", WebhooksError::EncryptionUnavailable)
            } else {
                Failed::unexpected("PayloadPrunedException", WebhooksError::PayloadPruned)
            }
        })
    }

    /// The request itself: signed, sent through the SSRF guard (redirects followed hop by hop,
    /// each one vetted and signed again) or, with the guard off, straight and never redirected.
    async fn transfer(
        &self,
        delivery: &OutboundDelivery,
        endpoint: &OutboundEndpoint,
        config: &WebhooksConfig,
    ) -> Result<(Answer, http::HeaderMap), Failed> {
        let body = Self::body(delivery)?;
        let message = OutgoingWebhook {
            id: delivery.webhook_id(),
            timestamp: clock::now(),
            body,
            event_type: delivery.event_type.clone(),
        };
        // One spelling (the stored names are lower case): an endpoint's own `user-agent`
        // replaces the package's instead of joining it as a second value.
        let mut base: Vec<(String, String)> = vec![("user-agent".to_owned(), config.agent())];
        for (name, value) in headers::sendable(&endpoint.custom_headers(), config) {
            base.retain(|(known, _)| *known != name);
            base.push((name, value));
        }
        let cap = usize::try_from(config.max_response_bytes.get()).unwrap_or(1);
        let mut url = endpoint.url.as_str().to_owned();
        let max_hops = if config.ssrf_enabled && config.follow_redirects {
            config.max_redirects.get()
        } else {
            0
        };
        let guard_policy = if config.ssrf_enabled {
            let policy = policy::policy(config)
                .await
                .map_err(|error| Failed::unexpected("DestinationPolicy", error))?;
            // Redirects are followed here, hop by hop (each one signed again); the excerpt is
            // capped here too, so a large answer never fails the attempt.
            Some(
                policy
                    .redirects(safe_fetch_for_rust_laravel::RedirectPolicy::none())
                    .max_response_bytes(None)
                    .map_err(|error| Failed::unexpected("DestinationPolicy", error))?,
            )
        } else {
            None
        };
        let mut first_origin: Option<String> = None;
        let mut hops = 0;
        loop {
            let origin = origin_of(&url);
            let cross_origin = first_origin.get_or_insert_with(|| origin.clone()) != &origin;
            let mut request_headers: Vec<(String, String)> = base
                .iter()
                .filter(|(name, _)| !cross_origin || CROSS_ORIGIN.contains(&name.as_str()))
                .cloned()
                .collect();
            request_headers.extend(self.sign(&message, endpoint, config, &url, &request_headers).await?);
            let Some(policy) = &guard_policy else {
                return unguarded(&url, &request_headers, &message.body, cap).await;
            };
            let request = GuardedRequest::post(url.clone())
                .policy(policy.clone())
                .headers(request_headers)
                .body(Bytes::from(message.body.clone()), "application/json")
                .timeout(Duration::from_secs(
                    u64::try_from(config.total_timeout.get()).unwrap_or(30),
                ));
            let mut stream = request.stream().await.map_err(Failed::Guard)?;
            let status = stream.status().as_u16();
            let location = stream
                .header("location")
                .map(str::trim)
                .filter(|location| !location.is_empty())
                .map(str::to_owned);
            if let Some(location) = location.filter(|_| FOLLOWED.contains(&status)) {
                if hops < max_hops {
                    let next = urls::resolve_redirect(stream.url(), &location).map_err(Failed::Guard)?;
                    if stream.url().to_ascii_lowercase().starts_with("https:")
                        && next.to_ascii_lowercase().starts_with("http:")
                    {
                        return Err(Failed::Refused(Reason::RedirectDowngrade));
                    }
                    url = next;
                    hops += 1;
                    continue;
                }
                if max_hops > 0 {
                    return Err(Failed::Refused(Reason::TooManyRedirects));
                }
            }
            let remote_address = stream.destination().addresses().first().map(ToString::to_string);
            let response_headers = stream.headers().clone();
            let mut read = BytesMut::new();
            // The time budget covers the body: a body that stalls or breaks off fails the
            // attempt as a transport failure, as the PHP twin's client does.
            while read.len() <= cap {
                match stream.next_chunk().await.map_err(Failed::Guard)? {
                    Some(chunk) => read.extend_from_slice(&chunk),
                    None => break,
                }
            }
            let longer = read.len() > cap;
            return Ok((
                Answer {
                    status,
                    retry_after: None,
                    remote_address,
                    excerpt: body::excerpt(&read, cap, longer),
                },
                response_headers,
            ));
        }
    }

    /// The signature headers for one hop.
    async fn sign(
        &self,
        message: &OutgoingWebhook,
        endpoint: &OutboundEndpoint,
        config: &WebhooksConfig,
        url: &str,
        request_headers: &[(String, String)],
    ) -> Result<Vec<(String, String)>, Failed> {
        let Ok(scheme) = schemes().resolve(&endpoint.signature_scheme) else {
            return Err(Failed::Signing);
        };
        if scheme.can_sign() {
            let secrets = EndpointSecrets::new(endpoint.active_secrets());
            return scheme
                .sign(message, &secrets)
                .map(|signed| signed.headers)
                .map_err(|_| Failed::Signing);
        }
        let key_id = endpoint
            .options()
            .into_iter()
            .find(|(name, _)| name == "key_id")
            .map(|(_, value)| value)
            .filter(|key_id| !key_id.is_empty())
            .or_else(|| config.outbound_key_id());
        let (true, Some(key_id)) = (scheme.signs_with_sentinel_key(), key_id) else {
            return Err(Failed::Signing);
        };
        let timestamp = message.timestamp.as_second().to_string();
        let mut builder = http::Request::post(url)
            .header("content-type", "application/json")
            .header(DefaultScheme::ID, &message.id)
            .header(DefaultScheme::TIMESTAMP, &timestamp);
        for (name, value) in request_headers {
            builder = builder.header(name.as_str(), value.as_str());
        }
        let request = builder
            .body(Bytes::from(message.body.clone()))
            .map_err(|_| Failed::Signing)?;
        let signed = signatures::sign(
            &KeyStores::current(),
            request,
            &key_id,
            &SigningOptions::new().components(Rfc9421Scheme::OUTBOUND_COMPONENTS),
        )
        .await
        .map_err(|_| Failed::Signing)?;
        let mut added = vec![
            (DefaultScheme::ID.to_owned(), message.id.clone()),
            (DefaultScheme::TIMESTAMP.to_owned(), timestamp),
        ];
        for name in ["content-digest", "signature-input", "signature"] {
            if let Some(value) = signed.headers().get(name).and_then(|value| value.to_str().ok()) {
                added.push((name.to_owned(), value.to_owned()));
            }
        }
        Ok(added)
    }

    fn outcome(answer: Answer, clock: Instant) -> Outcome {
        let status = answer.status;
        let error = match status {
            200..=299 => None,
            300..=399 => Some(AttemptError::RedirectNotFollowed),
            _ => Some(AttemptError::HttpStatus),
        };
        Outcome {
            status: Some(i64::from(status)),
            response_body: answer.excerpt.0,
            truncated: answer.excerpt.1,
            retry_after: answer.retry_after,
            remote_address: answer.remote_address,
            error,
            error_message: error.map(|_| format!("HTTP {status}")),
            terminal: false,
            duration_ms: elapsed(clock),
        }
    }

    fn guard_failure(error: SafeFetchError, clock: Instant) -> Outcome {
        match &error {
            SafeFetchError::Rejected(_) => {
                let reason = error.reason().unwrap_or(Reason::Blocked);
                let message = match error.blocked_by() {
                    Some(rule) => format!("{reason} ({rule})"),
                    None => reason.to_string(),
                };
                return Outcome::failure(AttemptError::from_reason(reason), message, true, clock);
            }
            SafeFetchError::Unavailable(_) | SafeFetchError::FetchFailed(_) => {
                let reason = error.reason().unwrap_or(Reason::Connection);
                return Outcome::failure(AttemptError::from_reason(reason), reason.to_string(), false, clock);
            }
            _ => {}
        }
        match error {
            SafeFetchError::Http(error) => Self::connection_failure(error, clock),
            other => {
                laravel::report(other);
                Outcome::failure(AttemptError::Unexpected, "SafeFetchError".to_owned(), false, clock)
            }
        }
    }

    /// A transport failure, classified by its kind, never by the vendor's message.
    fn connection_failure(error: client::Error, clock: Instant) -> Outcome {
        let kind = match &error {
            client::Error::Connection(connection) if connection.is_timeout() => AttemptError::Timeout,
            client::Error::Connection(_) => {
                let chain = chain(&error);
                if chain.contains("dns error") || chain.contains("failed to lookup address") {
                    AttemptError::Unresolved
                } else if chain.contains("certificate") || chain.contains("tls") || chain.contains("ssl") {
                    AttemptError::Tls
                } else {
                    AttemptError::Connection
                }
            }
            _ => {
                laravel::report(error);
                return Outcome::failure(AttemptError::Unexpected, "HttpClientError".to_owned(), false, clock);
            }
        };
        Outcome::failure(kind, kind.as_str().to_owned(), false, clock)
    }

    /// Records the attempt and the delivery's next state in one transaction: a failure between
    /// the two writes leaves neither, so the claim expires and the sweep recovers the row
    /// (`worker_lost`) under a free attempt number.
    async fn record(
        &self,
        delivery: &mut OutboundDelivery,
        endpoint: Option<&mut OutboundEndpoint>,
        started: Timestamp,
        outcome: Outcome,
        config: &WebhooksConfig,
    ) -> Result<(), WebhooksError> {
        let number = delivery.attempts + 1;
        let gone = outcome.status == Some(410) && config.disable_on_gone && endpoint.is_some();
        let next = if outcome.succeeded() || gone || outcome.terminal || number >= delivery.max_attempts {
            None
        } else {
            let delay = Backoff::resolve().await.delay(config, number, outcome.retry_after);
            Some((delay, clock::plus(clock::now(), delay)))
        };
        let now = clock::now();
        let status = if outcome.succeeded() {
            OutboundStatus::Succeeded
        } else if next.is_some() {
            OutboundStatus::Retrying
        } else {
            OutboundStatus::Failed
        };
        let succeeded_at = if status == OutboundStatus::Succeeded {
            Some(now)
        } else {
            delivery.succeeded_at
        };
        let failed_at = if status == OutboundStatus::Failed {
            Some(now)
        } else {
            delivery.failed_at
        };
        let mut written = delivery.clone();
        let error = outcome.error;
        let message = outcome.error_message.clone();
        let (attempt, written) = committed::transaction(async move || {
            let attempt = create!(OutboundAttempt {
                delivery_id: written.id,
                series: written.series,
                number: number,
                manual: written.series > 1,
                started_at: started,
                duration_ms: Some(outcome.duration_ms),
                response_status: outcome.status,
                response_body: outcome.response_body,
                response_truncated: outcome.truncated,
                retry_after_seconds: outcome.retry_after,
                remote_address: outcome.remote_address,
                error_code: outcome.error,
                error_message: outcome.error_message,
                next_attempt_at: next.map(|(_, at)| at),
            })
            .await?;
            update!(written {
                attempts: number,
                last_attempt_at: Some(started),
                last_response_status: outcome.status,
                last_duration_ms: Some(outcome.duration_ms),
                last_error_code: outcome.error,
                last_error_message: message,
                claimed_until: None::<Timestamp>,
                status: status,
                succeeded_at: succeeded_at,
                failed_at: failed_at,
                next_attempt_at: next.map(|(_, at)| at),
                dispatch_token: None::<String>,
            })
            .await?;
            Ok((attempt, written))
        })
        .await?;
        *delivery = written;
        Self::announce(delivery, endpoint, attempt, (gone, error, next, now)).await
    }

    /// What follows a recorded attempt: the endpoint's health, the events, the retry.
    async fn announce(
        delivery: &mut OutboundDelivery,
        endpoint: Option<&mut OutboundEndpoint>,
        attempt: OutboundAttempt,
        (gone, error, next, now): (bool, Option<AttemptError>, Option<(i64, Timestamp)>, Timestamp),
    ) -> Result<(), WebhooksError> {
        match (delivery.status, endpoint) {
            (OutboundStatus::Succeeded, endpoint) => {
                if let Some(endpoint) = endpoint {
                    update!(OutboundEndpoint::query().filter(OutboundEndpoint::id.eq(endpoint.id)) {
                        consecutive_failures: 0_i64,
                        last_success_at: Some(now),
                    })
                    .await?;
                }
                fire(DeliverySucceeded {
                    delivery: delivery.clone(),
                    attempt,
                })
                .await;
            }
            (OutboundStatus::Failed, endpoint) => {
                Self::failed(delivery, attempt).await;
                if let Some(endpoint) = endpoint {
                    if gone {
                        DisableOutboundEndpoint
                            .execute(endpoint, DisableReason::Gone, None)
                            .await?;
                    } else if !matches!(error, Some(AttemptError::Unexpected | AttemptError::Signing)) {
                        // A fault on this side of the wire (no way to sign, an unexpected
                        // failure) says nothing about the receiver's endpoint.
                        RecordEndpointFailure.execute(endpoint).await?;
                    }
                }
            }
            (_, _) => {
                let (delay, at) = next.unwrap_or((0, now));
                fire(DeliveryFailed {
                    delivery: delivery.clone(),
                    attempt,
                    r#final: false,
                    next_attempt_at: Some(at),
                })
                .await;
                ScheduleRetry.execute(delivery, delay).await?;
            }
        }
        Ok(())
    }

    async fn failed(delivery: &OutboundDelivery, attempt: OutboundAttempt) {
        fire(DeliveryFailed {
            delivery: delivery.clone(),
            attempt,
            r#final: true,
            next_attempt_at: None,
        })
        .await;
    }

    /// A throttled attempt: back to waiting, no attempt used. Kept token: the released job claims
    /// again. Cleared token: the sweep dispatches it when due.
    async fn park(
        delivery: &mut OutboundDelivery,
        delay: i64,
        keep_token: bool,
        config: &WebhooksConfig,
    ) -> Result<(), WebhooksError> {
        let next = clock::plus(clock::now(), delay.max(1));
        let token = if keep_token {
            delivery.dispatch_token.clone()
        } else {
            None
        };
        update!(delivery {
            status: if delivery.attempts == 0 {
                OutboundStatus::Pending
            } else {
                OutboundStatus::Retrying
            },
            claimed_until: None::<Timestamp>,
            next_attempt_at: Some(next),
            dispatch_token: token,
            // The released job runs at `next`: only unclaimed well after that is it lost.
            redispatch_at: keep_token.then(|| clock::plus(next, config.outbound_requeue_after.get())),
        })
        .await?;
        Ok(())
    }
}

/// With the SSRF guard off: one plain request, never redirected, its answer read through a cap.
async fn unguarded(
    url: &str,
    request_headers: &[(String, String)],
    body: &str,
    cap: usize,
) -> Result<(Answer, http::HeaderMap), Failed> {
    let mut pending = client::post(url)
        .configure_transport(|transport| transport.redirect(client::reqwest::redirect::Policy::none()))
        .body(Bytes::from(body.to_owned()), "application/json");
    for (name, value) in request_headers {
        pending = pending.header(name, value);
    }
    let response = pending.stream().await.map_err(Failed::Client)?;
    let status = response.status().as_u16();
    let response_headers = response.headers().clone();
    let mut chunks = response.chunks();
    let mut read = BytesMut::new();
    while read.len() <= cap {
        match laravel::stream::StreamExt::next(&mut chunks).await {
            Some(chunk) => read.extend_from_slice(&chunk.map_err(Failed::Client)?),
            None => break,
        }
    }
    let longer = read.len() > cap;
    Ok((
        Answer {
            status,
            retry_after: None,
            remote_address: None,
            excerpt: body::excerpt(&read, cap, longer),
        },
        response_headers,
    ))
}

fn origin_of(url: &str) -> String {
    url::Url::parse(url).map_or_else(|_| url.to_owned(), |parsed| parsed.origin().ascii_serialization())
}

fn chain(error: &(dyn std::error::Error + 'static)) -> String {
    let mut text = String::new();
    let mut source: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(cause) = source {
        text.push_str(&cause.to_string().to_ascii_lowercase());
        text.push(' ');
        source = cause.source();
    }
    text
}

fn elapsed(clock: Instant) -> i64 {
    i64::try_from(clock.elapsed().as_millis()).unwrap_or(i64::MAX)
}
