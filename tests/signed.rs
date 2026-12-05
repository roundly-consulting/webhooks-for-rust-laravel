//! `SignedWebhookRequest` and the default scheme's header checks over HTTP, as the PHP twin's
//! `SignedWebhookRequestTest` and the header cases of `PipelineTest`.

mod common;

use common::send;
use laravel::testing::prelude::*;
use webhooks_for_rust_laravel::WebhooksError;
use webhooks_for_rust_laravel::models::InboundDelivery;
use webhooks_for_rust_laravel::testing::SignedWebhookRequest;

#[laravel::test(app = common::create)]
async fn missing_headers_are_refused_by_name(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    for (missing, code) in [
        ("webhook-signature", "missing_signature"),
        ("webhook-timestamp", "missing_timestamp"),
        ("webhook-id", "missing_id"),
    ] {
        send(&app, SignedWebhookRequest::new(&endpoint).without_header(missing))
            .await?
            .assert_status(401)
            .assert_json_path("code", code);
    }
    send(&app, SignedWebhookRequest::new(&endpoint).unsigned())
        .await?
        .assert_status(401)
        .assert_json_path("code", "missing_signature");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn malformed_timestamps_and_signatures_are_refused(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    let data = SignedWebhookRequest::new(&endpoint).to_request().await?;
    let signature = data
        .headers
        .iter()
        .find(|(name, _)| name == "webhook-signature")
        .unwrap()
        .1
        .clone();
    let replacing = |replaced: &'static str, value: String| {
        let data = data.clone();
        let app = &app;
        async move {
            let mut call = app.post(data.path());
            for (name, header) in &data.headers {
                if name != replaced {
                    call = call.header(name.as_str(), header.as_str());
                }
            }
            call.header(replaced, value).body(data.body).await
        }
    };
    for timestamp in ["now", "-1794139200", "1794139200.5", "1794139200000"] {
        replacing("webhook-timestamp", timestamp.to_owned())
            .await
            .assert_status(401)
            .assert_json_path("code", "invalid_timestamp");
    }
    let post = |value: String| replacing("webhook-signature", value);
    post(format!("v1a,{}", &signature[3..]))
        .await
        .assert_status(401)
        .assert_json_path("code", "invalid_signature");
    post(format!("{} {signature}", ["v1,AAAA"; 8].join(" ")))
        .await
        .assert_status(401);
    post(format!("v1,{} {signature}", "A".repeat(4100)))
        .await
        .assert_status(401);
    post(format!("v1,AAAA v1,not-base64! {signature}"))
        .await
        .assert_status(202);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn any_visible_ascii_delivery_id_is_accepted(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    for id in [
        "evt.123",
        "urn:evt:1",
        "{0b0a7b1e-4c55-4b8e-9d0e-6f1c3f6a2b10}",
        "a/b+c=d",
    ] {
        send(&app, SignedWebhookRequest::new(&endpoint).id(id))
            .await?
            .assert_status(202);
    }
    let ids: Vec<Option<String>> = InboundDelivery::query()
        .get()
        .await?
        .into_iter()
        .map(|delivery| delivery.external_id)
        .collect();
    assert!(ids.contains(&Some("urn:evt:1".to_owned())));
    for id in ["msg 1", &"a".repeat(256)] {
        send(&app, SignedWebhookRequest::new(&endpoint).id(id))
            .await?
            .assert_status(401);
    }
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_builder_signs_with_an_explicit_secret_time_and_key(app: Application) -> laravel::Result<()> {
    app.travel_to(common::now());
    let (endpoint, secret) = common::inbound(None).await?;
    send(
        &app,
        SignedWebhookRequest::new(&endpoint)
            .secret(secret)
            .at(common::now())
            .idempotency_key("idem-1"),
    )
    .await?
    .assert_status(202);
    send(
        &app,
        SignedWebhookRequest::new(&endpoint).secret("whsec_d3JvbmctYnV0LXdlbGwtZm9ybWVkLXNlY3JldC1rZXk="),
    )
    .await?
    .assert_status(401);
    let previous = SignedWebhookRequest::new(&endpoint)
        .signed_with_previous()
        .to_request()
        .await;
    assert!(matches!(previous, Err(WebhooksError::InvalidSecret)));
    Ok(())
}
