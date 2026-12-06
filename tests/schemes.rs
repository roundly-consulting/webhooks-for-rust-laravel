//! The signature schemes against the PHP twin's vectors, and RFC 9421 end to end.

mod common;

use common::{Server, ok};
use laravel::queue;
use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use sentinel_for_rust_laravel::data::keys::ImportKey;
use sentinel_for_rust_laravel::enums::Algorithm;
use sentinel_for_rust_laravel::http::signatures::{self, SigningOptions};
use sentinel_for_rust_laravel::sentinel;
use sentinel_for_rust_laravel::stores::KeyStores;
use serde_json::Value;
use webhooks_for_rust_laravel::data::{
    CreateInboundEndpoint, CreateOutboundEndpoint, InboundEndpointOptions, OutboundEndpointOptions,
};
use webhooks_for_rust_laravel::enums::{OutboundStatus, RejectionReason};
use webhooks_for_rust_laravel::models::{InboundEndpoint, OutboundDelivery};
use webhooks_for_rust_laravel::schemes::{
    DefaultScheme, EndpointSecrets, IncomingWebhook, OutgoingWebhook, Rfc9421Scheme, SignatureScheme, schemes,
};
use webhooks_for_rust_laravel::testing::SignedWebhookRequest;
use webhooks_for_rust_laravel::{WebhooksError, webhooks};

use common::PARTNER_SECRET;

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item.as_str().unwrap().to_owned())
        .collect()
}

fn incoming(headers: &Value, body: &str, now: i64, tolerance: i64) -> IncomingWebhook {
    IncomingWebhook {
        headers: headers
            .as_object()
            .unwrap()
            .iter()
            .map(|(name, value)| (name.clone(), value.as_str().unwrap().to_owned()))
            .collect(),
        body: body.as_bytes().to_vec().into(),
        received_at: Timestamp::from_second(now).unwrap(),
        endpoint_key: String::new(),
        tolerance_seconds: tolerance,
        scheme_options: Vec::new(),
        request: None,
    }
}

#[laravel::test(app = common::create)]
#[allow(clippy::unused_async)] // The test harness wants an async fn.
async fn the_default_scheme_signs_the_php_vectors(_app: Application) -> laravel::Result<()> {
    let fixture = common::golden("default-scheme.json");
    for vector in fixture["vectors"].as_array().unwrap() {
        let secrets = EndpointSecrets::new(strings(&vector["secrets"]));
        let message = OutgoingWebhook {
            id: vector["id"].as_str().unwrap().to_owned(),
            timestamp: Timestamp::from_second(vector["timestamp"].as_str().unwrap().parse().unwrap()).unwrap(),
            body: vector["body"].as_str().unwrap().to_owned(),
            event_type: "invoice.paid".to_owned(),
        };
        let signed = DefaultScheme.sign(&message, &secrets)?;
        let signature = signed
            .headers
            .iter()
            .find(|(name, _)| name == DefaultScheme::SIGNATURE)
            .unwrap();
        assert_eq!(signature.1, vector["signature"].as_str().unwrap(), "{}", vector["name"]);
    }
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_default_scheme_gives_the_php_verdicts(_app: Application) -> laravel::Result<()> {
    let fixture = common::golden("default-scheme-verdicts.json");
    let secrets = EndpointSecrets::new(strings(&fixture["secrets"]));
    let (now, tolerance) = (fixture["now"].as_i64().unwrap(), fixture["tolerance"].as_i64().unwrap());
    let body = fixture["body"].as_str().unwrap();
    for vector in fixture["vectors"].as_array().unwrap() {
        let verdict = DefaultScheme
            .verify(&incoming(&vector["headers"], body, now, tolerance), &secrets)
            .await;
        let expected = &vector["expected"];
        match (verdict, expected.get("reason")) {
            (Ok(verified), None) => {
                assert_eq!(
                    verified.delivery_id.as_deref(),
                    expected["id"].as_str(),
                    "{}",
                    vector["name"]
                );
                assert_eq!(
                    verified.timestamp.map(laravel::time::Timestamp::as_second),
                    expected["timestamp"].as_i64()
                );
                assert_eq!(verified.id_is_signed, expected["id_signed"].as_bool().unwrap());
                assert_eq!(
                    verified.slot.as_str(),
                    expected["slot"].as_str().unwrap(),
                    "{}",
                    vector["name"]
                );
            }
            (Err(error), Some(reason)) => {
                assert_eq!(
                    error.rejection().map(RejectionReason::as_str),
                    reason.as_str(),
                    "{}",
                    vector["name"]
                );
            }
            (other, _) => panic!("{}: {other:?}", vector["name"]),
        }
    }
    Ok(())
}

#[laravel::test(app = common::create)]
async fn rfc9421_outbound_signatures_match_php(app: Application) -> laravel::Result<()> {
    let fixture = common::golden("rfc9421.json");
    app.travel_to(Timestamp::from_second(fixture["created"].as_i64().unwrap()).unwrap());
    sentinel()
        .await?
        .import_key(
            ImportKey::new(
                "http",
                "partner",
                Algorithm::HmacSha256,
                fixture["key"].as_str().unwrap(),
            )
            .signing(),
        )
        .await?;
    assert_eq!(strings(&fixture["components"]), Rfc9421Scheme::OUTBOUND_COMPONENTS);
    let request = http::Request::post(fixture["url"].as_str().unwrap())
        .header("user-agent", "Laravel Webhooks")
        .header("content-type", "application/json")
        .header("webhook-id", "msg_01JCDEF0000000000000000000")
        .header("webhook-timestamp", "1794139200")
        .body(bytes::Bytes::from(fixture["body"].as_str().unwrap().to_owned()))
        .unwrap();
    let options = SigningOptions::new()
        .components(Rfc9421Scheme::OUTBOUND_COMPONENTS)
        .ring("http")
        .nonce(false);
    let signed = signatures::sign(&KeyStores::current(), request, "partner", &options).await?;
    for name in ["content-digest", "signature-input", "signature"] {
        assert_eq!(
            signed.headers()[name].to_str().unwrap(),
            fixture["headers"][name].as_str().unwrap(),
            "{name}"
        );
    }
    Ok(())
}

async fn bound_endpoint() -> laravel::Result<InboundEndpoint> {
    let created = webhooks()
        .await?
        .inbound()
        .create(CreateInboundEndpoint::new().scheme("rfc9421"))
        .await?;
    // The receiver's copy: verify-only, bound to the endpoint.
    sentinel()
        .await?
        .import_key(
            ImportKey::new("http", "partner", Algorithm::HmacSha256, PARTNER_SECRET)
                .owner(ModelRef::of(&created.endpoint)),
        )
        .await?;
    Ok(created.endpoint)
}

async fn post(app: &Application, request: SignedWebhookRequest) -> laravel::Result<TestResponse> {
    let data = request.to_request().await?;
    let mut call = app.post(data.path());
    for (name, value) in &data.headers {
        call = call.header(name.as_str(), value.as_str());
    }
    Ok(call.body(data.body).await)
}

#[laravel::test(app = common::create_signing)]
async fn rfc9421_inbound_requests_verify_against_the_bound_key(app: Application) -> laravel::Result<()> {
    if !common::sentinel_binds_endpoints() {
        return Ok(()); // `string_keys` pins the refusal
    }
    let endpoint = bound_endpoint().await?;
    post(&app, SignedWebhookRequest::new(&endpoint).key_id("partner"))
        .await?
        .assert_status(202);
    post(&app, SignedWebhookRequest::new(&endpoint).key_id("partner").tamper())
        .await?
        .assert_status(401);
    // Unsigned: the nonce-less, signature-less request is refused.
    post(&app, SignedWebhookRequest::new(&endpoint).unsigned())
        .await?
        .assert_status(401);
    let missing = SignedWebhookRequest::new(&endpoint).to_request().await;
    assert!(matches!(missing, Err(WebhooksError::SigningUnavailable)));
    // Another endpoint's key is not this endpoint's.
    let other = webhooks()
        .await?
        .inbound()
        .create(CreateInboundEndpoint::new().scheme("rfc9421"))
        .await?
        .endpoint;
    let response = post(&app, SignedWebhookRequest::new(&other).key_id("partner")).await?;
    response.assert_status(401);
    response.assert_json_path("code", RejectionReason::KeyNotBound.public_code());
    Ok(())
}

#[laravel::test(app = common::create_signing)]
async fn rfc9421_outbound_deliveries_are_signed_with_the_sentinel_key(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let _queue = queue::fake();
    let server = Server::start(vec![("/hook", ok("ok"))]).await;
    let api = webhooks().await?;
    let created = api
        .outbound()
        .create(
            CreateOutboundEndpoint::new(server.url("/hook"))
                .events(["*"])
                .scheme("rfc9421")
                .options(OutboundEndpointOptions {
                    scheme_options: Some(vec![("key_id".to_owned(), "partner".to_owned())]),
                    ..OutboundEndpointOptions::default()
                }),
        )
        .await?;
    let delivery = api
        .outbound()
        .send(&created.endpoint, "invoice.paid", serde_json::json!({}), None)
        .await?;
    let delivery = common::attempt(&app, delivery.id).await?;
    assert_eq!(delivery.status, OutboundStatus::Succeeded);
    let seen = &server.seen()[0];
    assert!(seen.headers["signature-input"].contains("keyid=\"partner\""));
    assert!(seen.headers["signature-input"].contains("\"webhook-id\""));
    assert!(seen.headers.contains_key("content-digest"));
    assert_eq!(seen.headers["webhook-id"], delivery.webhook_id());
    // Without a key id every attempt fails `signing`, on this side of the wire.
    let unkeyed = api
        .outbound()
        .create(
            CreateOutboundEndpoint::new(server.url("/hook"))
                .events(["*"])
                .scheme("rfc9421"),
        )
        .await?;
    let delivery = api
        .outbound()
        .send(&unkeyed.endpoint, "invoice.paid", serde_json::json!({}), None)
        .await?;
    let delivery = common::attempt(&app, delivery.id).await?;
    assert_eq!(delivery.status, OutboundStatus::Failed);
    assert_eq!(
        delivery.last_error_code,
        Some(webhooks_for_rust_laravel::enums::AttemptError::Signing)
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_custom_scheme_verifies_and_signs(app: Application) -> laravel::Result<()> {
    #[derive(Debug)]
    struct Plain;

    #[webhooks_for_rust_laravel::async_trait]
    impl SignatureScheme for Plain {
        async fn verify(
            &self,
            request: &IncomingWebhook,
            secrets: &EndpointSecrets,
        ) -> Result<webhooks_for_rust_laravel::schemes::VerifiedWebhook, WebhooksError> {
            let mac =
                webhooks_for_rust_laravel::schemes::hex::decode(request.header("x-signature").unwrap_or_default())
                    .unwrap_or_default();
            let slot = secrets
                .matches(
                    &request.body,
                    &mac,
                    webhooks_for_rust_laravel::enums::SecretEncoding::Raw,
                )
                .ok_or(WebhooksError::rejected(RejectionReason::InvalidSignature))?;
            Ok(webhooks_for_rust_laravel::schemes::VerifiedWebhook::new(
                request.header("x-delivery-id").map(str::to_owned),
                None,
                None,
                false,
                slot,
            ))
        }
    }

    schemes().extend("plain-test", Plain)?;
    let created = webhooks()
        .await?
        .inbound()
        .create(
            CreateInboundEndpoint::new()
                .scheme("plain-test")
                .options(InboundEndpointOptions::default()),
        )
        .await?;
    let sign = |message: &OutgoingWebhook, secrets: &EndpointSecrets| {
        let mac = secrets.sign(
            message.body.as_bytes(),
            webhooks_for_rust_laravel::enums::SecretEncoding::Raw,
        );
        webhooks_for_rust_laravel::schemes::SignatureHeaders {
            headers: vec![
                (
                    "X-Signature".to_owned(),
                    webhooks_for_rust_laravel::schemes::hex::encode(&mac[0]),
                ),
                ("X-Delivery-Id".to_owned(), message.id.clone()),
            ],
        }
    };
    post(&app, SignedWebhookRequest::new(&created.endpoint).sign_using(sign))
        .await?
        .assert_status(202);
    post(
        &app,
        SignedWebhookRequest::new(&created.endpoint).sign_using(sign).tamper(),
    )
    .await?
    .assert_status(401);
    let cannot = SignedWebhookRequest::new(&created.endpoint).to_request().await;
    assert!(matches!(cannot, Err(WebhooksError::SchemeCannotSign { .. })));
    assert_eq!(OutboundDelivery::query().count().await?, 0);
    schemes().forget("plain-test");
    Ok(())
}

#[laravel::test(app = common::create_signing)]
async fn a_padded_id_header_option_still_finds_the_stored_twin(app: Application) -> laravel::Result<()> {
    if !common::sentinel_binds_endpoints() {
        return Ok(()); // `string_keys` pins the refusal
    }
    let created = webhooks()
        .await?
        .inbound()
        .create(
            CreateInboundEndpoint::new()
                .scheme("rfc9421")
                .options(InboundEndpointOptions {
                    scheme_options: Some(vec![("id_header".to_owned(), " Webhook-Id ".to_owned())]),
                    ..InboundEndpointOptions::default()
                }),
        )
        .await?;
    sentinel()
        .await?
        .import_key(
            ImportKey::new("http", "partner", Algorithm::HmacSha256, PARTNER_SECRET)
                .owner(ModelRef::of(&created.endpoint)),
        )
        .await?;
    let data = SignedWebhookRequest::new(&created.endpoint)
        .key_id("partner")
        .to_request()
        .await?;
    let send = async || {
        let mut call = app.post(data.path());
        for (name, value) in &data.headers {
            call = call.header(name.as_str(), value.as_str());
        }
        call.body(data.body.clone()).await
    };
    send().await.assert_status(202);
    // The same request again: its nonce is used, but its delivery is stored, so a duplicate.
    send().await.assert_status(200);
    Ok(())
}
