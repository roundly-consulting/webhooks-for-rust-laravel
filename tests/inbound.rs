//! The inbound pipeline: `POST /webhooks/{key}`, verified, deduplicated, stored and handled.

mod common;

use std::sync::{Arc, Mutex};

use laravel::testing::TestResponse;
use laravel::testing::prelude::*;
use serde_json::json;
use webhooks_for_rust_laravel::enums::{InboundStatus, SecretSlot};
use webhooks_for_rust_laravel::handlers::{InboundWebhook, handlers};
use webhooks_for_rust_laravel::models::InboundDelivery;
use webhooks_for_rust_laravel::testing::SignedWebhookRequest;

async fn post(app: &Application, request: SignedWebhookRequest) -> laravel::Result<TestResponse> {
    let data = request.to_request().await?;
    let mut call = app.post(data.path());
    for (name, value) in &data.headers {
        call = call.header(name.as_str(), value.as_str());
    }
    Ok(call.body(data.body).await)
}

#[laravel::test(app = common::create)]
async fn a_signed_webhook_is_stored_and_handled(app: Application) -> laravel::Result<()> {
    let seen: Arc<Mutex<Vec<InboundWebhook>>> = Arc::default();
    let recorded = seen.clone();
    handlers().register_fn("billing-1", move |webhook| {
        let recorded = recorded.clone();
        async move {
            recorded.lock().unwrap().push(webhook);
            Ok(())
        }
    })?;
    let (endpoint, _) = common::inbound(Some("billing-1")).await?;
    let response = post(
        &app,
        SignedWebhookRequest::new(&endpoint).payload(json!({"type": "invoice.paid", "data": {"id": 7}})),
    )
    .await?;
    response.assert_status(202);
    let delivery = InboundDelivery::query().first().await?.unwrap();
    assert_eq!(delivery.status, InboundStatus::Processed);
    assert_eq!(delivery.signature_slot, Some(SecretSlot::Current));
    let seen = seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].event_type.as_deref(), Some("invoice.paid"));
    assert_eq!(seen[0].get("data.id"), Some(&json!(7)));
    Ok(())
}
