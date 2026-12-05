//! The inbound pipeline's refusals, dedupe and storage, as the PHP twin's `PipelineTest`.

mod common;

use common::{Unsigned, raw, send};
use laravel::model::update;
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::json;
use webhooks_for_rust_laravel::data::{CreateInboundEndpoint, InboundEndpointOptions};
use webhooks_for_rust_laravel::enums::{InboundStatus, RejectionReason, SecretSlot};
use webhooks_for_rust_laravel::events::WebhookRejected;
use webhooks_for_rust_laravel::models::{InboundDelivery, InboundEndpoint};
use webhooks_for_rust_laravel::schemes::schemes;
use webhooks_for_rust_laravel::testing::SignedWebhookRequest;
use webhooks_for_rust_laravel::{ProcessInboundDelivery, webhooks};

const JSON: (&str, &str) = ("content-type", "application/json");

async fn only() -> laravel::Result<InboundDelivery> {
    Ok(InboundDelivery::query().first().await?.unwrap())
}

#[laravel::test(app = common::create)]
async fn rejections_render_problem_json_without_internals(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    let response = send(&app, SignedWebhookRequest::new(&endpoint).tamper()).await?;
    response.assert_status(401);
    response
        .assert_exact_json(json!({"title": "The signature is not valid.", "status": 401, "code": "invalid_signature"}));
    testing_for_rust_laravel::json::assert_no_class_names(&response.json());
    assert!(
        response.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("application/problem+json")
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn only_post_is_routed(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    let path = format!("/webhooks/{}", endpoint.url_key);
    app.get(&path).await.assert_status(405);
    app.put(&path).await.assert_status(405);
    Ok(())
}

fn create_small() -> Application {
    common::configure_with(&[("WEBHOOKS_INBOUND_MAX_PAYLOAD_BYTES", "50")]).create()
}

#[laravel::test(app = create_small)]
async fn an_oversized_or_mistyped_body_is_refused_before_verification(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    let padded = format!(r#"{{"pad":"{}"}}"#, "x".repeat(100));
    send(&app, SignedWebhookRequest::new(&endpoint).body(padded))
        .await?
        .assert_status(413);
    let path = format!("/webhooks/{}", endpoint.url_key);
    raw(&app, &path, "hello", &[("content-type", "text/plain")])
        .await
        .assert_status(415);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn unknown_keys_fire_no_event(app: Application) -> laravel::Result<()> {
    let events = laravel::event::fake();
    raw(&app, &format!("/webhooks/{}", "Q".repeat(32)), "{}", &[JSON])
        .await
        .assert_status(404);
    raw(&app, "/webhooks/short", "{}", &[JSON]).await.assert_status(404);
    events.assert_not_dispatched::<WebhookRejected>();
    let (endpoint, _) = common::inbound(None).await?;
    let endpoint = webhooks().await?.inbound().disable(endpoint).await?;
    send(&app, SignedWebhookRequest::new(&endpoint))
        .await?
        .assert_status(404);
    events.assert_dispatched_where::<WebhookRejected>(|event| {
        event.reason == RejectionReason::EndpointDisabled && event.status == 404
    });
    let direct = webhooks()
        .await?
        .inbound()
        .receive(
            "../etc",
            laravel::http::Request::from_http(http::Request::new(bytes::Bytes::new().into())),
        )
        .await?;
    assert_eq!(direct.status().as_u16(), 404);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_long_idempotency_key_is_hashed(app: Application) -> laravel::Result<()> {
    schemes().extend("unsigned-long", Unsigned(Some("x-delivery")))?;
    let endpoint = common::inbound_on("unsigned-long").await?;
    let long = "k".repeat(300);
    let path = format!("/webhooks/{}", endpoint.url_key);
    raw(&app, &path, r#"{"a":1}"#, &[JSON, ("x-delivery", &long)])
        .await
        .assert_status(202);
    let key = only().await?.idempotency_key;
    assert!(key.starts_with("sha256:") && key.len() == 71, "{key}");
    Ok(())
}

fn create_without_header() -> Application {
    common::configure_with(&[("WEBHOOKS_INBOUND_ACCEPT_IDEMPOTENCY_HEADER", "false")]).create()
}

#[laravel::test(app = common::create)]
async fn a_blank_idempotency_key_is_refused(app: Application) -> laravel::Result<()> {
    schemes().extend("unsigned-none", Unsigned(None))?;
    let endpoint = common::inbound_on("unsigned-none").await?;
    let path = format!("/webhooks/{}", endpoint.url_key);
    raw(&app, &path, r#"{"a":1}"#, &[JSON, ("idempotency-key", "   ")])
        .await
        .assert_status(400)
        .assert_json_path("code", "missing_id");
    raw(&app, &path, r#"{"a":1}"#, &[JSON]).await.assert_status(400);
    raw(&app, &path, r#"{"a":1}"#, &[JSON, ("idempotency-key", "k-1")])
        .await
        .assert_status(202);
    assert_eq!(only().await?.idempotency_key, "k-1");
    Ok(())
}

#[laravel::test(app = create_without_header)]
async fn the_idempotency_header_can_be_turned_off(app: Application) -> laravel::Result<()> {
    schemes().extend("unsigned-off", Unsigned(None))?;
    let endpoint = common::inbound_on("unsigned-off").await?;
    let path = format!("/webhooks/{}", endpoint.url_key);
    raw(&app, &path, r#"{"a":1}"#, &[JSON, ("idempotency-key", "k-1")])
        .await
        .assert_status(400);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_forged_idempotency_header_cannot_bypass_the_signed_id(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    let request = SignedWebhookRequest::new(&endpoint).id("msg_signed");
    send(&app, request.clone()).await?.assert_status(202);
    send(&app, request.with_header("Idempotency-Key", "fresh-1"))
        .await?
        .assert_status(200)
        .assert_json_path("status", "duplicate");
    assert_eq!(InboundDelivery::query().count().await?, 1);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_same_key_with_another_body_answers_409(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    send(
        &app,
        SignedWebhookRequest::new(&endpoint)
            .id("msg_x")
            .payload(json!({"a": 1})),
    )
    .await?
    .assert_status(202);
    send(
        &app,
        SignedWebhookRequest::new(&endpoint)
            .id("msg_x")
            .payload(json!({"a": 2})),
    )
    .await?
    .assert_status(409)
    .assert_json_path("code", "idempotency_key_reused");
    assert_eq!(InboundDelivery::query().count().await?, 1);
    Ok(())
}

fn create_conflicting() -> Application {
    common::configure_with(&[("WEBHOOKS_INBOUND_ON_DUPLICATE", "conflict")]).create()
}

#[laravel::test(app = create_conflicting)]
async fn answers_a_duplicate_with_409_when_configured_to(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    let request = SignedWebhookRequest::new(&endpoint).id("msg_dup");
    send(&app, request.clone()).await?.assert_status(202);
    send(&app, request)
        .await?
        .assert_status(409)
        .assert_json_path("code", "conflict");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_delivery_stored_but_not_queued_is_queued_again(app: Application) -> laravel::Result<()> {
    let queue = queue::fake();
    let (endpoint, _) = common::inbound(None).await?;
    let request = SignedWebhookRequest::new(&endpoint).id("msg_lost");
    send(&app, request.clone()).await?.assert_status(202);
    queue.assert_pushed_times::<ProcessInboundDelivery>(1);
    let mut delivery = only().await?;
    assert_eq!(delivery.status, InboundStatus::Queued);
    // As if the dispatch after the insert had failed.
    update!(delivery {
        status: InboundStatus::Received,
        queued_at: None
    })
    .await?;
    send(&app, request).await?.assert_status(200);
    queue.assert_pushed_times::<ProcessInboundDelivery>(2);
    let mut delivery = only().await?;
    assert_eq!(delivery.status, InboundStatus::Queued);
    update!(delivery {
        status: InboundStatus::Received,
        queued_at: None
    })
    .await?;
    assert_eq!(webhooks().await?.outbound().dispatch_due().await?, 0);
    app.travel(61.seconds());
    assert_eq!(webhooks().await?.outbound().dispatch_due().await?, 1);
    let delivery = only().await?;
    assert_eq!(delivery.status, InboundStatus::Queued);
    assert!(delivery.queued_at.is_some());
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_replayed_body_under_a_new_unsigned_id_is_a_duplicate(app: Application) -> laravel::Result<()> {
    schemes().extend("unsigned-gh", Unsigned(Some("x-delivery")))?;
    let endpoint = common::inbound_on("unsigned-gh").await?;
    let path = format!("/webhooks/{}", endpoint.url_key);
    raw(&app, &path, r#"{"a":1}"#, &[JSON, ("x-delivery", "gh-1")])
        .await
        .assert_status(202);
    raw(&app, &path, r#"{"a":1}"#, &[JSON, ("x-delivery", "gh-2")])
        .await
        .assert_status(200)
        .assert_json_path("status", "duplicate");
    raw(&app, &path, r#"{"a":2}"#, &[JSON, ("x-delivery", "gh-3")])
        .await
        .assert_status(202);
    assert_eq!(InboundDelivery::query().count().await?, 2);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn endpoint_overrides_beat_the_config(app: Application) -> laravel::Result<()> {
    let endpoint = webhooks()
        .await?
        .inbound()
        .create(CreateInboundEndpoint::new().options(InboundEndpointOptions {
            max_payload_bytes: Some(30),
            content_types: Some(vec!["application/vnd.acme+json".to_owned()]),
            tolerance_seconds: Some(10),
            ..InboundEndpointOptions::default()
        }))
        .await?
        .endpoint;
    let acme = |request: SignedWebhookRequest| request.with_header("Content-Type", "application/vnd.acme+json");
    let padded = format!(r#"{{"pad":"{}"}}"#, "x".repeat(40));
    send(&app, acme(SignedWebhookRequest::new(&endpoint).body(padded)))
        .await?
        .assert_status(413);
    send(&app, SignedWebhookRequest::new(&endpoint).body(r#"{"a":1}"#))
        .await?
        .assert_status(415);
    send(
        &app,
        acme(SignedWebhookRequest::new(&endpoint).body(r#"{"a":1}"#)).stale_by(11),
    )
    .await?
    .assert_status(401);
    send(
        &app,
        SignedWebhookRequest::new(&endpoint)
            .body(r#"{"a":1}"#)
            .with_header("Content-Type", "application/vnd.acme+json; charset=utf-8"),
    )
    .await?
    .assert_status(202);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn accepts_structured_json_types_by_default(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    send(
        &app,
        SignedWebhookRequest::new(&endpoint).with_header("Content-Type", "application/cloudevents+json"),
    )
    .await?
    .assert_status(202);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn rejections_do_not_touch_last_received_at(app: Application) -> laravel::Result<()> {
    app.travel_to(common::now());
    let (endpoint, _) = common::inbound(None).await?;
    send(&app, SignedWebhookRequest::new(&endpoint).tamper())
        .await?
        .assert_status(401);
    let reload = || async {
        InboundEndpoint::query()
            .filter(InboundEndpoint::id.eq(endpoint.id))
            .first()
            .await
    };
    assert_eq!(reload().await?.unwrap().last_received_at, None);
    send(&app, SignedWebhookRequest::new(&endpoint))
        .await?
        .assert_status(202);
    assert_eq!(reload().await?.unwrap().last_received_at, Some(common::now()));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn invalid_json_answers_400(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    let deep = format!("{}{}", "[".repeat(70), "]".repeat(70));
    for body in [r#"{"a":"#, "42", r#""hi""#, deep.as_str()] {
        send(&app, SignedWebhookRequest::new(&endpoint).body(body))
            .await?
            .assert_status(400)
            .assert_json_path("code", "invalid_payload");
    }
    Ok(())
}

#[laravel::test(app = common::create)]
async fn payloads_decode_big_integers_as_strings_and_are_sanitized(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    send(
        &app,
        SignedWebhookRequest::new(&endpoint).body(r#"{"o":{"__class":"App\\Evil","n":12345678901234567890},"user":{"Password":"p4ss","nested":{"api_key":"k"}},"token":"t"}"#),
    )
    .await?
    .assert_status(202);
    let delivery = only().await?;
    assert_eq!(
        delivery.decoded_payload(),
        Some(json!({
            "o": {"__class": "App\\Evil", "n": "12345678901234567890"},
            "user": {"Password": "[redacted]", "nested": {"api_key": "[redacted]"}},
            "token": "[redacted]",
        }))
    );
    // Encrypted at rest.
    let stored = delivery.payload.clone().unwrap();
    assert!(stored.starts_with("enc:") && !stored.contains("Evil"));
    Ok(())
}

fn create_plain() -> Application {
    common::configure_with(&[("WEBHOOKS_ENCRYPT_PAYLOADS", "false")]).create()
}

#[laravel::test(app = create_plain)]
async fn payloads_can_be_stored_unencrypted(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    send(
        &app,
        SignedWebhookRequest::new(&endpoint).payload(json!({"type": "invoice.paid", "marker": "second"})),
    )
    .await?
    .assert_status(202);
    let delivery = only().await?;
    assert!(delivery.payload.clone().unwrap().starts_with("raw:"));
    assert_eq!(delivery.decoded_payload().unwrap()["marker"], "second");
    Ok(())
}

fn create_strict() -> Application {
    common::configure_with(&[("WEBHOOKS_INBOUND_REJECTED_RATE_LIMIT", "2")]).create()
}

#[laravel::test(app = create_strict)]
async fn rate_limited_rejections_fire_once_per_window(app: Application) -> laravel::Result<()> {
    let events = laravel::event::fake();
    let (endpoint, _) = common::inbound(None).await?;
    for _ in 0..2 {
        send(&app, SignedWebhookRequest::new(&endpoint).tamper())
            .await?
            .assert_status(401);
    }
    for _ in 0..5 {
        let response = send(&app, SignedWebhookRequest::new(&endpoint).tamper()).await?;
        response.assert_status(429);
        assert!(response.headers().contains_key("retry-after"));
    }
    assert_eq!(events.dispatched::<WebhookRejected>().len(), 3);
    events.assert_dispatched_where::<WebhookRejected>(|event| event.reason == RejectionReason::RateLimited);
    Ok(())
}

fn create_hosted() -> Application {
    common::configure_with(&[("WEBHOOKS_INBOUND_URL", "https://hooks.app.test/in/")])
        .with_routing(|routing, _| {
            routing.web(|route| webhooks_for_rust_laravel::http::mount(route, "hooks"));
        })
        .create()
}

#[laravel::test(app = create_hosted)]
async fn a_host_route_can_receive_through_the_manager(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    assert_eq!(
        endpoint.url(),
        format!("https://hooks.app.test/in/{}", endpoint.url_key)
    );
    let data = SignedWebhookRequest::new(&endpoint).to_request().await?;
    let mut call = app.post(format!("/hooks/{}", endpoint.url_key));
    for (name, value) in &data.headers {
        call = call.header(name.as_str(), value.as_str());
    }
    call.body(data.body).await.assert_status(202);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn an_unknown_scheme_answers_401(app: Application) -> laravel::Result<()> {
    let (mut endpoint, _) = common::inbound(None).await?;
    let request = SignedWebhookRequest::new(&endpoint);
    let data = request.to_request().await?;
    update!(endpoint {
        signature_scheme: "nope"
    })
    .await?;
    let mut call = app.post(data.path());
    for (name, value) in &data.headers {
        call = call.header(name.as_str(), value.as_str());
    }
    call.body(data.body)
        .await
        .assert_status(401)
        .assert_json_path("code", "unknown_scheme");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_previous_secret_verifies_during_its_grace(app: Application) -> laravel::Result<()> {
    let (mut endpoint, old) = common::inbound(None).await?;
    let rotated = webhooks()
        .await?
        .inbound()
        .rotate_secret(&mut endpoint, None, None)
        .await?;
    assert_ne!(rotated.secret, old);
    send(&app, SignedWebhookRequest::new(&endpoint).signed_with_previous())
        .await?
        .assert_status(202);
    assert_eq!(only().await?.signature_slot, Some(SecretSlot::Previous));
    app.travel(2.days());
    send(
        &app,
        SignedWebhookRequest::new(&endpoint)
            .signed_with_previous()
            .id("msg_late"),
    )
    .await?
    .assert_status(401);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn verify_checks_the_signature_only(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    let data = SignedWebhookRequest::new(&endpoint)
        .id("msg_verify")
        .to_request()
        .await?;
    let mut builder = http::Request::post(data.uri.as_str());
    for (name, value) in &data.headers {
        builder = builder.header(name.as_str(), value.as_str());
    }
    let request = laravel::http::Request::from_http(builder.body(bytes::Bytes::from(data.body).into()).unwrap());
    let verified = webhooks().await?.inbound().verify(&endpoint, request).await?;
    assert_eq!(verified.delivery_id.as_deref(), Some("msg_verify"));
    assert_eq!(InboundDelivery::query().count().await?, 0);
    let _ = &app;
    Ok(())
}

fn create_large() -> Application {
    common::configure_with(&[("WEBHOOKS_INBOUND_MAX_PAYLOAD_BYTES_CEILING", "4194304")]).create()
}

#[laravel::test(app = create_large)]
async fn a_limit_raised_past_the_framework_default_is_honoured(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let endpoint = webhooks()
        .await?
        .inbound()
        .create(CreateInboundEndpoint::new().options(InboundEndpointOptions {
            max_payload_bytes: Some(4_194_304),
            ..InboundEndpointOptions::default()
        }))
        .await?
        .endpoint;
    // 3 MB: over the framework's 2 MB default, under the endpoint's 4 MB.
    let large = format!(r#"{{"pad":"{}"}}"#, "x".repeat(3 * 1024 * 1024));
    send(&app, SignedWebhookRequest::new(&endpoint).body(large))
        .await?
        .assert_status(202);
    // Past the endpoint's limit: the pipeline's own problem answer.
    let huge = format!(r#"{{"pad":"{}"}}"#, "x".repeat(5 * 1024 * 1024));
    let response = send(&app, SignedWebhookRequest::new(&endpoint).body(huge)).await?;
    response.assert_status(413);
    response.assert_json_path("code", RejectionReason::PayloadTooLarge.public_code());
    Ok(())
}
