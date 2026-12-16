//! The fake records every side effect and asserts on it, as the PHP twin's `FakeTest`.

mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use common::{EXAMPLE, example_dns};
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use webhooks_for_rust_laravel::data::{CreateOutboundEndpoint, PruneOptions};
use webhooks_for_rust_laravel::enums::InboundStatus;
use webhooks_for_rust_laravel::models::{InboundDelivery, OutboundDelivery, OutboundEndpoint};
use webhooks_for_rust_laravel::{HasWebhooks, Sent, WebhooksApi, WebhooksError, WebhooksFake, webhooks};

fn fails(work: impl FnOnce(), message: &str) {
    let panic = catch_unwind(AssertUnwindSafe(work)).expect_err("the assertion passed");
    let text = panic
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| panic.downcast_ref::<&str>().map(|text| (*text).to_owned()))
        .unwrap_or_default();
    assert!(text.contains(message), "{text:?} lacks {message:?}");
}

fn install(app: &Application) -> Arc<WebhooksFake> {
    let fake = Arc::new(WebhooksFake::default());
    app.swap_as(fake.clone() as Arc<dyn WebhooksApi>);
    fake
}

async fn endpoint(events: &[&str], owner: Option<&common::Team>) -> laravel::Result<OutboundEndpoint> {
    let mut input = CreateOutboundEndpoint::new(EXAMPLE).events(events.iter().copied());
    if let Some(owner) = owner {
        input = input.owner(owner.webhook_owner());
    }
    Ok(webhooks().await?.outbound().create(input).await?.endpoint)
}

#[laravel::test(app = common::create)]
async fn send_assertions_pass_and_fail(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let queue = queue::fake();
    let invoices = endpoint(&["invoice.*"], None).await?;
    let other = endpoint(&["*"], None).await?;
    let fake = install(&app);
    fake.assert_nothing_sent();
    let delivery = webhooks()
        .await?
        .outbound()
        .send(&invoices, "invoice.paid", json!({"invoice": 42}), None)
        .await?;
    // An unsaved delivery: the zero id (0, the nil UUID or the all-zero ULID).
    assert!(
        delivery.id.to_string().chars().all(|c| matches!(c, '0' | '-')),
        "{}",
        delivery.id
    );
    assert!(delivery.webhook_id().starts_with("msg_"));
    assert_eq!(OutboundDelivery::query().count().await?, 0);
    queue.assert_nothing_pushed();

    fake.assert_sent(&invoices, None, None);
    fake.assert_sent(
        &invoices,
        Some("invoice.paid"),
        Some(&|payload: &Value| payload == &json!({"invoice": 42})),
    );
    fake.assert_sent(
        Sent::Matching(Box::new(|sent| !sent.body.is_empty() && !sent.broadcast)),
        None,
        None,
    );
    fake.assert_sent_times(1, &invoices, None, None);
    fake.assert_not_sent(&other, None, None);
    assert_eq!(fake.sent().len(), 1);
    fails(|| fake.assert_sent(&other, None, None), "Expected a webhook to be sent");
    fails(
        || fake.assert_sent(&invoices, Some("invoice.void"), None),
        "[invoice.void]",
    );
    fails(
        || fake.assert_sent_times(2, &invoices, None, None),
        "Expected 2 matching webhook(s)",
    );
    fails(
        || fake.assert_not_sent(&invoices, None, None),
        "Expected no matching webhook",
    );
    fails(
        || fake.assert_nothing_sent(),
        "Expected no webhook to be sent, but 1 were.",
    );

    // By event type.
    webhooks()
        .await?
        .outbound()
        .send(&invoices, "invoice.paid", json!({"invoice": 43}), None)
        .await?;
    fake.assert_sent("invoice.paid", None, Some(&|payload: &Value| payload["invoice"] == 42));
    fake.assert_sent_times(2, "invoice.paid", None, None);
    fake.assert_not_sent("invoice.void", None, None);
    fails(|| fake.assert_sent("invoice.void", None, None), "[invoice.void]");
    fails(|| fake.assert_not_sent("invoice.paid", None, None), "but 2 were");
    let unsubscribed = webhooks()
        .await?
        .outbound()
        .send(&invoices, "customer.created", json!({}), None)
        .await;
    assert!(matches!(unsubscribed, Err(WebhooksError::EndpointNotSubscribed { .. })));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn sent_webhooks_carry_owner_and_webhook_id(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let team = common::team("Acme").await?;
    let owned = endpoint(&["invoice.*"], Some(&team)).await?;
    let app_level = endpoint(&["*"], None).await?;
    let fake = install(&app);
    let delivery = webhooks()
        .await?
        .for_owner(team.webhook_owner())
        .outbound()
        .send(&owned, "invoice.paid", json!({"invoice": 42}), None)
        .await?;
    webhooks()
        .await?
        .outbound()
        .send(&app_level, "invoice.paid", json!({}), None)
        .await?;
    let sent = fake.sent();
    assert_eq!(sent[0].owner, Some(team.webhook_owner()));
    assert_eq!(sent[0].webhook_id, delivery.webhook_id());
    assert_eq!(sent[1].owner, None);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn broadcast_assertions_pass_and_fail(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let team = common::team("Acme").await?;
    let other = common::team("Other").await?;
    let owned = endpoint(&["invoice.*"], Some(&team)).await?;
    let fake = install(&app);
    fake.assert_nothing_broadcast();
    fake.assert_not_broadcast("invoice.paid", None);
    fails(|| fake.assert_broadcast("invoice.paid", None, None), "to be broadcast");

    let targets = webhooks()
        .await?
        .for_owner(team.webhook_owner())
        .broadcast("invoice.paid", json!({"invoice": 42}))
        .await?;
    assert_eq!(targets.len(), 1);
    fake.assert_broadcast("invoice.paid", None, None);
    fake.assert_broadcast("invoice.paid", Some(&team.webhook_owner()), None);
    fake.assert_not_broadcast("invoice.void", None);
    fake.assert_not_broadcast("invoice.paid", Some(&other.webhook_owner()));
    fake.assert_sent(&owned, Some("invoice.paid"), None);
    assert_eq!(fake.broadcasts().len(), 1);
    fails(
        || fake.assert_not_broadcast("invoice.paid", Some(&team.webhook_owner())),
        "not to be broadcast, but it was 1 time(s)",
    );
    fails(
        || fake.assert_nothing_broadcast(),
        "Expected nothing to be broadcast, but 1 broadcast(s) were.",
    );

    webhooks()
        .await?
        .broadcast("invoice.paid", json!({"invoice": 1}), None)
        .await?;
    fake.assert_broadcast_times(2, "invoice.paid", None, None);
    fake.assert_broadcast_times(1, "invoice.paid", Some(&team.webhook_owner()), None);
    fake.assert_broadcast_times(0, "invoice.void", None, None);
    fake.assert_broadcast(
        "invoice.paid",
        None,
        Some(&|payload: &Value| payload == &json!({"invoice": 1})),
    );
    fails(
        || fake.assert_broadcast_times(3, "invoice.paid", None, None),
        "to be broadcast 3 time(s), but it was 2",
    );

    // The model trait goes through the API, so the fake sees it.
    team.broadcast_webhook("invoice.void", json!({"invoice": 7})).await?;
    fake.assert_broadcast(
        "invoice.void",
        Some(&team.webhook_owner()),
        Some(&|payload: &Value| payload["invoice"] == 7),
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn redelivery_replay_rotation_and_disable_assertions(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let team = common::team("Acme").await?;
    let mut out = endpoint(&["*"], Some(&team)).await?;
    let finished = create!(OutboundDelivery::factory() { endpoint: &out }).await?;
    let (mut inbound, _) = common::inbound(None).await?;
    let received = create!(InboundDelivery::factory() { endpoint: &inbound }).await?;
    let lost = create!(InboundDelivery::factory() {
        endpoint: &inbound,
        status: InboundStatus::Processing,
        processing_started_at: Some(laravel::now().timestamp() - 48.hours()),
    })
    .await?;
    let live = create!(InboundDelivery::factory() {
        endpoint: &inbound,
        status: InboundStatus::Processing,
        processing_started_at: Some(laravel::now().timestamp()),
    })
    .await?;
    let fake = install(&app);
    let api = webhooks().await?;

    fake.assert_nothing_redelivered();
    fails(|| fake.assert_redelivered(&finished), "to be redelivered");
    api.for_owner(team.webhook_owner())
        .outbound()
        .redeliver(finished.clone())
        .await?;
    fake.assert_redelivered(&finished);
    assert_eq!(fake.redelivered()[0].id, finished.id);
    fails(
        || fake.assert_nothing_redelivered(),
        "Expected nothing to be redelivered, but 1",
    );
    api.outbound().redeliver_failed(&out, None, false).await?;
    fake.assert_failed_redelivered(&out);

    fake.assert_nothing_replayed();
    fails(|| fake.assert_replayed(&received), "to be replayed");
    api.inbound().replay(received.clone()).await?;
    fake.assert_replayed(&received);
    assert_eq!(fake.replayed()[0].id, received.id);
    let reloaded = InboundDelivery::query()
        .filter(InboundDelivery::id.eq(received.id))
        .first()
        .await?
        .unwrap();
    assert_eq!(reloaded.runs, received.runs);
    fails(
        || fake.assert_nothing_replayed(),
        "Expected nothing to be replayed, but 1",
    );
    api.inbound().replay(lost.clone()).await?;
    fake.assert_replayed(&lost);
    assert!(matches!(
        api.inbound().replay(live).await,
        Err(WebhooksError::DeliveryInProgress)
    ));

    fake.assert_no_secrets_rotated();
    fake.assert_secret_not_rotated(&out);
    fails(|| fake.assert_secret_rotated(&out), "to be rotated");
    api.outbound().rotate_secret(&mut out, None).await?;
    api.inbound().rotate_secret(&mut inbound, None, None).await?;
    fake.assert_secret_rotated(&out);
    fake.assert_secret_rotated(&inbound);
    fails(|| fake.assert_secret_not_rotated(&out), "not to be rotated");
    fails(
        || fake.assert_no_secrets_rotated(),
        "Expected no secret to be rotated, but 2 were.",
    );

    fake.assert_no_endpoints_disabled();
    fake.assert_endpoint_not_disabled(&out);
    fails(|| fake.assert_endpoint_disabled(&out), "to be disabled");
    let disabled = api.outbound().disable(out.clone()).await?;
    let off = api.inbound().disable(inbound.clone()).await?;
    let on = api.inbound().enable(off).await?;
    fake.assert_endpoint_disabled(&out);
    fake.assert_endpoint_disabled(&inbound);
    assert!(!disabled.enabled && on.enabled);
    fails(|| fake.assert_endpoint_not_disabled(&out), "not to be disabled");
    fails(
        || fake.assert_no_endpoints_disabled(),
        "Expected no endpoint to be disabled, but 2 were.",
    );
    assert_eq!(api.outbound().dispatch_due().await?, 0);

    // Pings and prunes go through it too; pruning runs for real.
    let ping = api.outbound().ping(&disabled).await;
    assert!(ping.is_err() || fake.sent().iter().any(|sent| sent.event_type == "webhook.ping"));
    api.prune(PruneOptions::default()).await?;
    Ok(())
}
