//! Outbound deliveries: signed, sent through the SSRF guard, recorded, retried and disabled.

mod common;

use std::time::Duration;

use common::{Answer, Server, ok, redirect, status};
use laravel::event;
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::json;
use webhooks_for_rust_laravel::data::{CreateOutboundEndpoint, OutboundEndpointOptions};
use webhooks_for_rust_laravel::enums::{AttemptError, DisableReason, OutboundStatus};
use webhooks_for_rust_laravel::events::{DeliveryFailed, DeliverySucceeded, EndpointDisabled};
use webhooks_for_rust_laravel::models::{OutboundAttempt, OutboundDelivery, OutboundEndpoint};
use webhooks_for_rust_laravel::schemes::{DefaultScheme, EndpointSecrets, IncomingWebhook, SignatureScheme};
use webhooks_for_rust_laravel::{WebhooksError, webhooks};

fn app_1() -> Application {
    common::configure_with(&[
        ("WEBHOOKS_OUTBOUND_DISABLE_AFTER", "2"),
        ("WEBHOOKS_OUTBOUND_MAX_ATTEMPTS", "1"),
    ])
    .create()
}

fn app_2() -> Application {
    common::configure_with(&[("WEBHOOKS_OUTBOUND_FOLLOW_REDIRECTS", "true")]).create()
}

fn app_3() -> Application {
    common::configure_with(&[
        ("WEBHOOKS_OUTBOUND_FOLLOW_REDIRECTS", "true"),
        ("WEBHOOKS_OUTBOUND_MAX_REDIRECTS", "1"),
    ])
    .create()
}

fn app_4() -> Application {
    common::configure_with(&[
        ("WEBHOOKS_OUTBOUND_TIMEOUT", "1"),
        ("WEBHOOKS_OUTBOUND_CONNECT_TIMEOUT", "1"),
        ("WEBHOOKS_OUTBOUND_MAX_RESPONSE_BYTES", "4"),
    ])
    .create()
}

fn app_5() -> Application {
    common::configure_with(&[("WEBHOOKS_SSRF_GUARD", "false")]).create()
}

async fn send(endpoint: &OutboundEndpoint) -> laravel::Result<OutboundDelivery> {
    Ok(webhooks()
        .await?
        .outbound()
        .send(endpoint, "invoice.paid", json!({"invoice": 42}), None)
        .await?)
}

async fn endpoint_with(
    url: &str,
    change: impl FnOnce(CreateOutboundEndpoint) -> CreateOutboundEndpoint,
) -> laravel::Result<(OutboundEndpoint, String)> {
    let created = webhooks()
        .await?
        .outbound()
        .create(change(CreateOutboundEndpoint::new(url).events(["*"])))
        .await?;
    Ok((created.endpoint, created.secret))
}

async fn attempts(delivery: &OutboundDelivery) -> laravel::Result<Vec<OutboundAttempt>> {
    OutboundAttempt::query()
        .filter(OutboundAttempt::delivery_id.eq(delivery.id))
        .order_by(OutboundAttempt::id)
        .get()
        .await
}

#[laravel::test(app = common::create)]
async fn a_send_is_signed_verifiable_and_delivered(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let events = event::fake();
    let server = Server::start(vec![("/hook", ok("thanks"))]).await;
    let (endpoint, secret) = endpoint_with(&server.url("/hook"), |input| input.header("X-Tenant", "acme")).await?;
    let delivery = send(&endpoint).await?;
    let delivery = OutboundDelivery::query()
        .filter(OutboundDelivery::id.eq(delivery.id))
        .first()
        .await?
        .unwrap();
    assert_eq!(delivery.status, OutboundStatus::Succeeded);
    let seen = server.seen();
    assert_eq!(seen.len(), 1);
    let request = &seen[0];
    assert_eq!(request.headers["webhook-id"], delivery.webhook_id());
    assert_eq!(request.headers["x-tenant"], "acme");
    assert_eq!(request.headers["content-type"], "application/json");
    // The receiver's side: the default scheme verifies what was sent.
    let incoming = IncomingWebhook {
        headers: request
            .headers
            .iter()
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect(),
        body: request.body.clone().into(),
        received_at: laravel::now().timestamp(),
        endpoint_key: String::new(),
        tolerance_seconds: 300,
        scheme_options: Vec::new(),
        request: None,
    };
    let verified = DefaultScheme
        .verify(&incoming, &EndpointSecrets::new(vec![secret]))
        .await?;
    assert_eq!(verified.delivery_id.as_deref(), Some(delivery.webhook_id().as_str()));
    let recorded = attempts(&delivery).await?;
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].response_status, Some(200));
    assert_eq!(recorded[0].response_body.as_deref(), Some("thanks"));
    assert_eq!(recorded[0].remote_address.as_deref(), Some("127.0.0.1"));
    events.assert_dispatched::<DeliverySucceeded>();
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_server_error_retries_with_backoff_then_fails(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let queue = queue::fake();
    let events = event::fake();
    let server = Server::start(vec![(
        "/hook",
        Answer::Plain(503, vec![("retry-after".into(), "120".into())], b"busy".to_vec()),
    )])
    .await;
    let (endpoint, _) = endpoint_with(&server.url("/hook"), |input| input).await?;
    let delivery = send(&endpoint).await?;
    queue.assert_pushed::<webhooks_for_rust_laravel::DeliverWebhook>();
    let first = common::attempt(&app, delivery.id).await?;
    assert_eq!(first.status, OutboundStatus::Retrying);
    assert_eq!(first.last_error_code, Some(AttemptError::HttpStatus));
    assert_eq!(first.last_response_status, Some(503));
    assert_eq!(attempts(&first).await?[0].retry_after_seconds, Some(120));
    // The 120 s Retry-After beats the 30 s first backoff.
    let due = first.next_attempt_at.unwrap().as_second() - laravel::now().timestamp().as_second();
    assert!((119..=121).contains(&due), "{due}");
    events.assert_dispatched::<DeliveryFailed>();
    let mut last = first;
    for _ in 0..30 {
        if last.status == OutboundStatus::Failed {
            break;
        }
        if last.dispatch_token.is_none() {
            // A delay longer than the queue holds waits for the sweep.
            app.travel(1.days());
            assert_eq!(webhooks().await?.outbound().dispatch_due().await?, 1);
        }
        last = common::attempt(&app, delivery.id).await?;
    }
    assert_eq!(last.status, OutboundStatus::Failed);
    assert_eq!(last.attempts, last.max_attempts);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn gone_disables_the_endpoint(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let events = event::fake();
    let server = Server::start(vec![("/hook", status(410))]).await;
    let (endpoint, _) = endpoint_with(&server.url("/hook"), |input| input).await?;
    let delivery = send(&endpoint).await?;
    let delivery = OutboundDelivery::query()
        .filter(OutboundDelivery::id.eq(delivery.id))
        .first()
        .await?
        .unwrap();
    assert_eq!(delivery.status, OutboundStatus::Failed);
    let endpoint = webhooks().await?.outbound().find(endpoint.id).await?;
    assert!(!endpoint.enabled);
    assert_eq!(endpoint.disabled_reason, Some(DisableReason::Gone));
    events.assert_dispatched::<EndpointDisabled>();
    let refused = webhooks()
        .await?
        .outbound()
        .send(&endpoint, "invoice.paid", json!({}), None)
        .await;
    assert!(matches!(refused, Err(WebhooksError::EndpointDisabled)));
    Ok(())
}

#[laravel::test(app = app_1)]
async fn consecutive_failures_disable_the_endpoint(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let _queue = queue::fake();
    let server = Server::start(vec![("/hook", status(500))]).await;
    let (endpoint, _) = endpoint_with(&server.url("/hook"), |input| input).await?;
    let first = send(&endpoint).await?;
    let second = send(&endpoint).await?;
    common::attempt(&app, first.id).await?;
    common::attempt(&app, second.id).await?;
    let endpoint = webhooks().await?.outbound().find(endpoint.id).await?;
    assert!(!endpoint.enabled);
    assert_eq!(endpoint.disabled_reason, Some(DisableReason::ConsecutiveFailures));
    assert_eq!(endpoint.consecutive_failures, 2);
    Ok(())
}

#[laravel::test(app = app_2)]
async fn a_307_is_followed_and_signed_again(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let server = Server::start_with(|port| {
        vec![
            ("/start".to_owned(), redirect(307, "/next")),
            (
                "/next".to_owned(),
                redirect(308, &format!("http://other.test:{port}/end")),
            ),
            ("/end".to_owned(), ok("arrived")),
        ]
    })
    .await;
    let (endpoint, _) = endpoint_with(&server.url("/start"), |input| input.header("X-Tenant", "acme")).await?;
    let delivery = send(&endpoint).await?;
    let delivery = OutboundDelivery::query()
        .filter(OutboundDelivery::id.eq(delivery.id))
        .first()
        .await?
        .unwrap();
    assert_eq!(delivery.status, OutboundStatus::Succeeded);
    let seen = server.seen();
    assert_eq!(
        seen.iter().map(|seen| seen.path.as_str()).collect::<Vec<_>>(),
        ["/start", "/next", "/end"]
    );
    assert_eq!(seen[1].headers["x-tenant"], "acme");
    // Another origin keeps the webhook headers, never the custom ones.
    assert!(!seen[2].headers.contains_key("x-tenant"));
    assert_eq!(seen[2].headers["webhook-id"], delivery.webhook_id());
    assert!(seen[2].headers.contains_key("webhook-signature"));
    assert_eq!(seen[2].body, seen[0].body);
    Ok(())
}

#[laravel::test(app = app_3)]
async fn redirects_are_bounded_and_302_is_not_followed(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let _queue = queue::fake();
    let server = Server::start(vec![
        ("/loop", redirect(307, "/loop")),
        ("/found", redirect(302, "/elsewhere")),
    ])
    .await;
    let (looping, _) = endpoint_with(&server.url("/loop"), |input| input).await?;
    let delivery = send(&looping).await?;
    let delivery = common::attempt(&app, delivery.id).await?;
    assert_eq!(delivery.last_error_code, Some(AttemptError::TooManyRedirects));
    assert_eq!(delivery.status, OutboundStatus::Failed);
    let (found, _) = endpoint_with(&server.url("/found"), |input| input).await?;
    let delivery = send(&found).await?;
    let delivery = common::attempt(&app, delivery.id).await?;
    assert_eq!(delivery.last_error_code, Some(AttemptError::RedirectNotFollowed));
    assert_eq!(delivery.status, OutboundStatus::Retrying);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_blocked_destination_is_refused_at_create_and_on_send(app: Application) -> laravel::Result<()> {
    let fake = common::local_fake(&app);
    let api = webhooks().await?;
    let refused = api
        .outbound()
        .create(CreateOutboundEndpoint::new("http://169.254.169.254/latest").events(["*"]))
        .await;
    assert!(
        matches!(refused, Err(WebhooksError::DestinationBlocked { .. })),
        "{refused:?}"
    );
    let _queue = queue::fake();
    // Accepted while public, then re-pointed at the metadata address before the attempt.
    fake.dns().resolve("hooks.example.com", ["93.184.216.34"]);
    let (endpoint, _) = endpoint_with("http://hooks.example.com/in", |input| input).await?;
    let delivery = send(&endpoint).await?;
    fake.dns().resolve("hooks.example.com", ["169.254.169.254"]);
    let delivery = common::attempt(&app, delivery.id).await?;
    assert_eq!(delivery.last_error_code, Some(AttemptError::Blocked));
    assert_eq!(delivery.status, OutboundStatus::Failed);
    Ok(())
}

#[laravel::test(app = app_4)]
async fn the_timeout_covers_the_body_and_answers_are_capped(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let _queue = queue::fake();
    let server = Server::start(vec![
        ("/slow", common::slow(5, Duration::from_millis(400))),
        ("/long", ok("a long answer")),
    ])
    .await;
    let (slow, _) = endpoint_with(&server.url("/slow"), |input| input).await?;
    let delivery = send(&slow).await?;
    let delivery = common::attempt(&app, delivery.id).await?;
    assert_eq!(
        delivery.last_error_code,
        Some(AttemptError::Timeout),
        "{delivery:?} {:?}",
        attempts(&delivery).await?
    );
    let (long, _) = endpoint_with(&server.url("/long"), |input| input).await?;
    let delivery = send(&long).await?;
    let delivery = common::attempt(&app, delivery.id).await?;
    assert_eq!(delivery.status, OutboundStatus::Succeeded);
    let recorded = attempts(&delivery).await?;
    assert_eq!(recorded[0].response_body.as_deref(), Some("a lo"));
    assert!(recorded[0].response_truncated);
    Ok(())
}

#[laravel::test(app = app_5)]
async fn without_the_guard_the_request_goes_straight(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let server = Server::start(vec![("/hook", ok("ok")), ("/moved", redirect(307, "/hook"))]).await;
    let url = format!("http://127.0.0.1:{}", server.port);
    let (endpoint, _) = endpoint_with(&format!("{url}/hook"), |input| input).await?;
    let delivery = send(&endpoint).await?;
    let delivery = common::attempt(&app, delivery.id).await?;
    assert_eq!(delivery.status, OutboundStatus::Succeeded);
    assert_eq!(attempts(&delivery).await?[0].remote_address, None);
    let (moved, _) = endpoint_with(&format!("{url}/moved"), |input| input).await?;
    let delivery = send(&moved).await?;
    let delivery = common::attempt(&app, delivery.id).await?;
    assert_eq!(delivery.last_error_code, Some(AttemptError::RedirectNotFollowed));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_rate_limited_endpoint_parks_the_attempt(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let _queue = queue::fake();
    let server = Server::start(vec![("/hook", ok("ok"))]).await;
    let (endpoint, _) = endpoint_with(&server.url("/hook"), |input| {
        input.options(OutboundEndpointOptions {
            rate_limit_per_minute: Some(1),
            ..OutboundEndpointOptions::default()
        })
    })
    .await?;
    let first = send(&endpoint).await?;
    let second = send(&endpoint).await?;
    assert_eq!(common::attempt(&app, first.id).await?.status, OutboundStatus::Succeeded);
    let parked = common::attempt(&app, second.id).await?;
    // Under `sync` a release would vanish: the row is parked for the sweep instead.
    assert_eq!(parked.status, OutboundStatus::Pending);
    assert!(parked.next_attempt_at.is_some());
    assert_eq!(parked.attempts, 0, "a throttle never uses an attempt");
    assert_eq!(server.seen().len(), 1);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn an_idempotent_send_queues_once(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let _queue = queue::fake();
    let server = Server::start(vec![("/hook", ok("ok"))]).await;
    let (endpoint, _) = endpoint_with(&server.url("/hook"), |input| input).await?;
    let api = webhooks().await?;
    let first = api
        .outbound()
        .send(&endpoint, "invoice.paid", json!({"a": 1}), Some("evt_1"))
        .await?;
    let again = api
        .outbound()
        .send(&endpoint, "invoice.paid", json!({"a": 2}), Some("evt_1"))
        .await?;
    assert_eq!(first.id, again.id);
    assert_eq!(OutboundDelivery::query().count().await?, 1);
    let unsubscribed = api
        .outbound()
        .create(CreateOutboundEndpoint::new(server.url("/hook")).events(["order.*"]))
        .await?;
    let refused = api
        .outbound()
        .send(&unsubscribed.endpoint, "invoice.paid", json!({}), None)
        .await;
    assert!(matches!(refused, Err(WebhooksError::EndpointNotSubscribed { .. })));
    let malformed = api.outbound().send(&endpoint, "Bad Type", json!({}), None).await;
    assert!(matches!(malformed, Err(WebhooksError::MalformedEventType { .. })));
    Ok(())
}
