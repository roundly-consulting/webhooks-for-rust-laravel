//! The resources against the PHP twin's fixture, and the owner reference: no class names, swappable.

// Only the PHP-golden test needs most of these, and it is integer-keyed.
#![cfg_attr(
    any(
        feature = "ulid-keys",
        feature = "uuid-keys",
        feature = "ulid-ids",
        feature = "uuid-ids"
    ),
    allow(unused_imports, dead_code)
)]

mod common;

use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use serde_json::{Value, json};
use webhooks_for_rust_laravel::enums::{AttemptError, InboundStatus, OutboundStatus, SecretSlot};
use webhooks_for_rust_laravel::models::{
    InboundDelivery, InboundEndpoint, OutboundAttempt, OutboundDelivery, OutboundEndpoint,
};
use webhooks_for_rust_laravel::resources::{
    InboundDeliveryResource, InboundEndpointResource, OutboundAttemptResource, OutboundDeliveryResource,
    OutboundEndpointResource,
};

const AT: i64 = 1_794_139_200;

fn at(offset: i64) -> Timestamp {
    Timestamp::from_second(AT + offset).unwrap()
}

// The PHP goldens are the integer-keyed contract (PHP skips them on other key types).
#[cfg(not(any(
    feature = "ulid-keys",
    feature = "uuid-keys",
    feature = "ulid-ids",
    feature = "uuid-ids"
)))]
#[laravel::test(app = common::create)]
async fn resources_render_as_php_does(app: Application) -> laravel::Result<()> {
    app.travel_to(at(0));
    let golden = common::golden("resources.json");
    let team = common::team("Acme").await?;
    let inbound = create!(InboundEndpoint::factory() {
        name: Some("Billing"),
        url_key: "aZ09".repeat(8),
        handler: Some("billing"),
        owner_type: Some("Team"),
        owner_id: Some(team.id),
        secret_rotated_at: Some(at(-86_400)),
        previous_secret_expires_at: Some(at(86_400)),
        last_received_at: Some(at(-3_600)),
    })
    .await?;
    let outbound = create!(OutboundEndpoint::factory() {
        name: Some("Receiver"),
        description: Some("Their billing hook"),
        url: "https://user:pass@hooks.example.com:8443/in/secret-token?sig=abc",
        url_host: "hooks.example.com",
        event_types: json!(["invoice.*", "customer.created"]),
        headers: Some(json!({"x-tenant": "acme", "authorization": "Bearer t"})),
        owner_type: Some("Team"),
        owner_id: Some(team.id),
        consecutive_failures: 2,
        last_failure_at: Some(at(-300)),
        last_success_at: Some(at(-86_400)),
    })
    .await?;
    // The stored form (the PHP twin's `StoredText` cast): `raw:` + the JSON.
    let payload = r#"raw:{"type":"invoice.paid","data":{"id":42}}"#;
    let inbound_delivery = create!(InboundDelivery::factory() {
        endpoint: &inbound,
        public_id: "01JCDEF0000000000000000001",
        idempotency_key: "msg_1",
        event_type: Some("invoice.paid"),
        status: InboundStatus::Failed,
        payload: Some(payload),
        signature_slot: Some(SecretSlot::Previous),
        received_at: at(-600),
        processed_at: None::<Timestamp>,
        failed_at: Some(at(-540)),
        runs: 2,
        last_error_code: Some("RuntimeException"),
        last_error_message: Some("boom"),
    })
    .await?;
    let outbound_delivery = create!(OutboundDelivery::factory() {
        endpoint: &outbound,
        public_id: "01JCDEF0000000000000000002",
        event_type: "invoice.paid",
        status: OutboundStatus::Retrying,
        attempts: 3,
        series: 2,
        max_attempts: 8,
        next_attempt_at: Some(at(240)),
        last_response_status: Some(503),
        last_error_code: Some(AttemptError::HttpStatus),
        succeeded_at: None::<Timestamp>,
    })
    .await?;
    let attempt = create!(OutboundAttempt::factory() {
        delivery: &outbound_delivery,
        series: 2,
        number: 3,
        manual: true,
        started_at: at(-60),
        duration_ms: Some(120),
        response_status: Some(503),
        response_truncated: true,
        retry_after_seconds: Some(240),
        error_code: Some(AttemptError::HttpStatus),
        error_message: Some("HTTP 503"),
    })
    .await?;
    let rendered = json!({
        "inbound_endpoint": InboundEndpointResource::new(&inbound).with_owner().render().await?,
        "inbound_endpoint_without_owner": InboundEndpointResource::new(&inbound).render().await?,
        "inbound_delivery": InboundDeliveryResource::new(&inbound_delivery).render(),
        "inbound_delivery_with_payload": InboundDeliveryResource::new(&inbound_delivery).with_payload().render(),
        "outbound_endpoint": OutboundEndpointResource::new(&outbound).with_owner().render().await?,
        "outbound_delivery": OutboundDeliveryResource::new(&outbound_delivery).render(),
        "outbound_attempt": OutboundAttemptResource::new(&attempt).render(),
        "redacted_urls": golden["redacted_urls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| json!({"url": row["url"], "redacted": OutboundEndpointResource::redact(row["url"].as_str().unwrap())}))
            .collect::<Vec<Value>>(),
    });
    for (key, expected) in golden.as_object().unwrap() {
        assert_eq!(&rendered[key], expected, "{key}");
    }
    testing_for_rust_laravel::json::assert_no_class_names(&rendered);
    Ok(())
}

struct Cards;

#[package_toolkit_for_rust_laravel::async_trait]
impl package_toolkit_for_rust_laravel::reference::RenderReference for Cards {
    async fn render(
        &self,
        role: &str,
        references: &[package_toolkit_for_rust_laravel::reference::ModelRef],
    ) -> laravel::Result<Vec<Value>> {
        Ok(references
            .iter()
            .map(|reference| json!({"id": reference.id, "role": role, "name": "Acme"}))
            .collect())
    }
}

#[laravel::test(app = common::create)]
async fn the_owner_renderer_can_be_swapped(app: Application) -> laravel::Result<()> {
    app.swap_as(std::sync::Arc::new(Cards)
        as std::sync::Arc<
            dyn package_toolkit_for_rust_laravel::reference::RenderReference,
        >);
    let team = common::team("Acme").await?;
    let endpoint = create!(OutboundEndpoint::factory() { owner_type: Some("Team"), owner_id: Some(team.id) }).await?;
    let rendered = OutboundEndpointResource::new(&endpoint).with_owner().render().await?;
    assert_eq!(
        rendered["owner"],
        json!({"id": team.id, "role": "webhooks.owner", "name": "Acme"})
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn no_resource_carries_a_type_path_or_a_secret(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let team = common::team("Acme").await?;
    let created = webhooks_for_rust_laravel::webhooks()
        .await?
        .outbound()
        .create(
            webhooks_for_rust_laravel::data::CreateOutboundEndpoint::new("https://hooks.example.com/in/token")
                .events(["*"])
                .owner(common::owner(&team))
                .header("x-tenant", "acme"),
        )
        .await;
    // The SSRF guard may refuse the unresolvable host; any endpoint row will do.
    let endpoint = match created {
        Ok(created) => created.endpoint,
        Err(_) => create!(OutboundEndpoint::factory() { owner_type: Some("Team"), owner_id: Some(team.id) }).await?,
    };
    let text = OutboundEndpointResource::new(&endpoint)
        .with_owner()
        .render()
        .await?
        .to_string();
    assert!(!text.contains("::"), "{text}");
    assert!(!text.contains(endpoint.secret.as_str()), "{text}");
    assert!(!text.contains("token"), "{text}");
    assert!(!text.contains("acme"), "{text}");
    Ok(())
}
