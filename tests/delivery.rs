//! Outbound deliveries: the sweep, redelivery, idempotent sends, broadcasts and events, as the
//! PHP twin's `DeliveryTest`, `BulkRedeliveryTest` and `EventBroadcastTest`.

mod common;

use common::{EXAMPLE, Server, example_dns, ok};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::{Value, json};
use webhooks_for_rust_laravel::data::{CreateOutboundEndpoint, OutboundEndpointChanges};
use webhooks_for_rust_laravel::enums::{AttemptError, OutboundStatus};
use webhooks_for_rust_laravel::events::{DeliveryFailed, DeliverySucceeded, EndpointDisabled};
use webhooks_for_rust_laravel::models::{OutboundAttempt, OutboundDelivery, OutboundEndpoint};
use webhooks_for_rust_laravel::{
    BroadcastsAsWebhook, DeliverWebhook, HasWebhooks, WebhooksError, broadcast_as_webhook, webhooks,
};

async fn endpoint(events: &[&str]) -> laravel::Result<OutboundEndpoint> {
    Ok(webhooks()
        .await?
        .outbound()
        .create(CreateOutboundEndpoint::new(EXAMPLE).events(events.iter().copied()))
        .await?
        .endpoint)
}

async fn reload(id: webhooks_for_rust_laravel::WebhookId) -> laravel::Result<OutboundDelivery> {
    Ok(OutboundDelivery::query()
        .filter(OutboundDelivery::id.eq(id))
        .first()
        .await?
        .unwrap())
}

#[laravel::test(app = common::create)]
async fn sends_are_validated(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let _queue = queue::fake();
    let api = webhooks().await?;
    let invoices = endpoint(&["invoice.*"]).await?;
    for bad in ["", "Invoice.Paid", "invoice..paid", "a b"] {
        let result = api.outbound().send(&invoices, bad, json!({}), None).await;
        assert!(matches!(result, Err(WebhooksError::MalformedEventType { .. })), "{bad}");
    }
    assert!(matches!(
        api.outbound()
            .send(&invoices, "customer.created", json!({}), None)
            .await,
        Err(WebhooksError::EndpointNotSubscribed { .. })
    ));
    let disabled = api.outbound().disable(invoices.clone()).await?;
    assert!(matches!(
        api.outbound().send(&disabled, "invoice.paid", json!({}), None).await,
        Err(WebhooksError::EndpointDisabled)
    ));
    let everything = endpoint(&["*"]).await?;
    let huge = json!({"pad": "x".repeat(300_000)});
    assert!(matches!(
        api.outbound().send(&everything, "invoice.paid", huge, None).await,
        Err(WebhooksError::PayloadTooLarge { .. })
    ));
    Ok(())
}

fn create_listed() -> Application {
    common::configure_with(&[("WEBHOOKS_OUTBOUND_EVENT_TYPES", "invoice.paid,webhook.ping")]).create()
}

#[laravel::test(app = create_listed)]
async fn an_unknown_event_type_is_refused_when_types_are_listed(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let _queue = queue::fake();
    let everything = endpoint(&["*"]).await?;
    let api = webhooks().await?;
    api.outbound()
        .send(&everything, "invoice.paid", json!({}), None)
        .await?;
    assert!(matches!(
        api.outbound().send(&everything, "invoice.void", json!({}), None).await,
        Err(WebhooksError::UnknownEventType { .. })
    ));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_same_id_queues_one_delivery(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let queue = queue::fake();
    let api = webhooks().await?;
    let first_endpoint = endpoint(&["invoice.*"]).await?;
    let other = endpoint(&["*"]).await?;
    let first = api
        .outbound()
        .send(
            &first_endpoint,
            "invoice.paid",
            json!({"invoice": 42}),
            Some("invoice-42-paid"),
        )
        .await?;
    let repeat = api
        .outbound()
        .send(
            &first_endpoint,
            "invoice.paid",
            json!({"invoice": 42, "changed": true}),
            Some("invoice-42-paid"),
        )
        .await?;
    let elsewhere = api
        .outbound()
        .send(&other, "invoice.paid", json!({"invoice": 42}), Some("invoice-42-paid"))
        .await?;
    let plain = api
        .outbound()
        .send(&first_endpoint, "invoice.paid", json!({"invoice": 42}), None)
        .await?;
    assert_eq!(repeat.id, first.id);
    assert_eq!(repeat.webhook_id(), first.webhook_id());
    assert_ne!(elsewhere.webhook_id(), first.webhook_id());
    assert_ne!(plain.webhook_id(), first.webhook_id());
    assert!(!reload(first.id).await?.sent_body().unwrap().contains("changed"));
    assert_eq!(OutboundDelivery::query().count().await?, 3);
    queue.assert_pushed_times::<DeliverWebhook>(3);

    // A repeat after the endpoint stopped accepting the type returns the first delivery.
    let narrowed = api
        .outbound()
        .update(
            first_endpoint,
            OutboundEndpointChanges {
                events: Some(vec!["order.*".to_owned()]),
                ..Default::default()
            },
        )
        .await?;
    let again = api
        .outbound()
        .send(
            &narrowed,
            "invoice.paid",
            json!({"invoice": 42}),
            Some("invoice-42-paid"),
        )
        .await?;
    assert_eq!(again.id, first.id);
    let disabled = api.outbound().disable(narrowed).await?;
    let again = api
        .outbound()
        .send(
            &disabled,
            "invoice.paid",
            json!({"invoice": 42}),
            Some("invoice-42-paid"),
        )
        .await?;
    assert_eq!(again.id, first.id);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_sweep_requeues_due_lost_and_expired_rows(app: Application) -> laravel::Result<()> {
    app.travel_to(common::now());
    example_dns(&app);
    let queue = queue::fake();
    let events = laravel::event::fake();
    let api = webhooks().await?;
    let target = endpoint(&["*"]).await?;
    let mut delivery = api
        .outbound()
        .send(&target, "invoice.paid", json!({"n": 1}), None)
        .await?;
    // A worker claimed it and died.
    update!(delivery {
        status: OutboundStatus::Sending,
        claimed_until: Some(laravel::time::Timestamp::from_second(common::NOW + 45).unwrap()),
    })
    .await?;
    assert_eq!(api.outbound().dispatch_due().await?, 0);
    app.travel(60.seconds());
    assert_eq!(api.outbound().dispatch_due().await?, 1);
    let lost = OutboundAttempt::query().first().await?.unwrap();
    assert_eq!(lost.error_code, Some(AttemptError::WorkerLost));
    let reloaded = reload(delivery.id).await?;
    assert_eq!(reloaded.status, OutboundStatus::Retrying);
    assert_eq!(reloaded.attempts, 1);

    // A lost last attempt fails the delivery.
    let mut final_one = api
        .outbound()
        .send(&target, "invoice.paid", json!({"n": 2}), None)
        .await?;
    update!(final_one {
        status: OutboundStatus::Sending,
        attempts: 7,
        claimed_until: Some(laravel::now().timestamp() - 1.seconds()),
    })
    .await?;
    api.outbound().dispatch_due().await?;
    assert_eq!(reload(final_one.id).await?.status, OutboundStatus::Failed);
    let endpoint_now = OutboundEndpoint::query()
        .filter(OutboundEndpoint::id.eq(target.id))
        .first()
        .await?
        .unwrap();
    assert_eq!(endpoint_now.consecutive_failures, 1);
    events.assert_dispatched_where::<DeliveryFailed>(|event| {
        event.r#final && event.attempt.error_code == Some(AttemptError::WorkerLost)
    });
    let pushed = queue.pushed::<DeliverWebhook>().len();
    assert!(pushed >= 3, "{pushed}");
    Ok(())
}

fn create_batched() -> Application {
    common::configure_with(&[("WEBHOOKS_OUTBOUND_SWEEP_BATCH", "3")]).create()
}

#[laravel::test(app = create_batched)]
async fn the_sweep_dispatches_at_most_the_batch(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let queue = queue::fake();
    let target = endpoint(&["*"]).await?;
    for _ in 0..5 {
        create!(OutboundDelivery::factory() {
            endpoint: &target,
            status: OutboundStatus::Retrying,
            next_attempt_at: Some(laravel::now().timestamp() - 60.seconds()),
            dispatch_token: None::<String>,
        })
        .await?;
    }
    let api = webhooks().await?;
    assert_eq!(api.outbound().dispatch_due().await?, 3);
    assert_eq!(api.outbound().dispatch_due().await?, 2);
    assert_eq!(api.outbound().dispatch_due().await?, 0);
    queue.assert_pushed_times::<DeliverWebhook>(5);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_redelivery_opens_a_new_series_with_the_same_id(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let events = laravel::event::fake();
    let server = Server::start(vec![("/hook", ok("ok"))]).await;
    let target = common::outbound(&server.url("/hook")).await?;
    let api = webhooks().await?;
    let sent = api
        .outbound()
        .send(&target, "invoice.paid", json!({"n": 1}), None)
        .await?;
    let delivered = common::attempt(&app, sent.id).await?;
    assert_eq!(delivered.status, OutboundStatus::Succeeded);
    let again = api.outbound().redeliver(delivered).await?;
    let again = common::attempt(&app, again.id).await?;
    assert_eq!(again.series, 2);
    assert_eq!(again.attempts, 1);
    let ids: Vec<String> = server
        .seen()
        .iter()
        .map(|seen| seen.headers["webhook-id"].clone())
        .collect();
    assert_eq!(ids.len(), 2);
    assert_eq!(ids[0], ids[1]);
    let manual: Vec<bool> = OutboundAttempt::query()
        .order_by(OutboundAttempt::id)
        .get()
        .await?
        .iter()
        .map(|attempt| attempt.manual)
        .collect();
    assert_eq!(manual, vec![false, true]);
    assert_eq!(events.dispatched::<DeliverySucceeded>().len(), 2);
    assert_eq!(api.outbound().attempts(&again).await?.len(), 2);
    assert_eq!(api.outbound().deliveries(None).await?.count().await?, 1);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn redelivering_an_in_flight_or_pruned_delivery_is_refused(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let _queue = queue::fake();
    let api = webhooks().await?;
    let target = endpoint(&["*"]).await?;
    let mut delivery = api
        .outbound()
        .send(&target, "invoice.paid", json!({"n": 1}), None)
        .await?;
    assert!(matches!(
        api.outbound().redeliver(delivery.clone()).await,
        Err(WebhooksError::DeliveryInProgress)
    ));
    update!(delivery {
        status: OutboundStatus::Failed,
        body: None::<String>,
        payload_pruned_at: Some(laravel::now().timestamp()),
    })
    .await?;
    assert!(matches!(
        api.outbound().redeliver(delivery).await,
        Err(WebhooksError::PayloadPruned)
    ));
    let off = api.outbound().disable(endpoint(&["*"]).await?).await?;
    let stuck = create!(OutboundDelivery::factory() { endpoint: &off, status: OutboundStatus::Failed }).await?;
    assert!(matches!(
        api.outbound().redeliver(stuck).await,
        Err(WebhooksError::EndpointDisabled)
    ));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn redeliver_failed_queues_every_failed_delivery_of_the_endpoint(app: Application) -> laravel::Result<()> {
    app.travel_to(common::now());
    example_dns(&app);
    let queue = queue::fake();
    let api = webhooks().await?;
    let team = common::team("Acme").await?;
    let target = api
        .for_owner(team.webhook_owner())
        .outbound()
        .create(CreateOutboundEndpoint::new(EXAMPLE).events(["*"]))
        .await?
        .endpoint;
    let old = laravel::time::Timestamp::from_second(common::NOW - 3 * 86_400).unwrap();
    create!(OutboundDelivery::factory() { endpoint: &target, status: OutboundStatus::Failed, created_at: Some(old) })
        .await?;
    create!(OutboundDelivery::factory() { endpoint: &target, status: OutboundStatus::Failed }).await?;
    create!(OutboundDelivery::factory() { endpoint: &target, status: OutboundStatus::Cancelled }).await?;
    create!(OutboundDelivery::factory() {
        endpoint: &target,
        status: OutboundStatus::Failed,
        body: None::<String>,
        payload_pruned_at: Some(laravel::now().timestamp()),
    })
    .await?;
    let since = laravel::time::Timestamp::from_second(common::NOW - 86_400).unwrap();
    let recent = api.outbound().redeliver_failed(&target, Some(since), false).await?;
    assert_eq!((recent.queued, recent.skipped_pruned), (1, 1));
    let all = api.outbound().redeliver_failed(&target, None, true).await?;
    assert_eq!(all.queued, 2, "{all:?}");
    queue.assert_pushed_times::<DeliverWebhook>(3);
    let other = common::team("Other").await?;
    let foreign = api
        .for_owner(other.webhook_owner())
        .outbound()
        .redeliver_failed(&target, None, false)
        .await;
    assert!(matches!(foreign, Err(WebhooksError::EndpointNotFound)));
    Ok(())
}

struct InvoicePaid {
    invoice: i64,
    owner: Option<package_toolkit_for_rust_laravel::reference::ModelRef>,
}

impl BroadcastsAsWebhook for InvoicePaid {
    fn webhook_type(&self) -> String {
        "invoice.paid".to_owned()
    }

    fn webhook_payload(&self) -> Value {
        json!({"invoice": self.invoice})
    }

    fn webhook_owner(&self) -> Option<package_toolkit_for_rust_laravel::reference::ModelRef> {
        self.owner.clone()
    }
}

#[laravel::test(app = common::create)]
async fn an_event_implementing_the_contract_is_broadcast(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let queue = queue::fake();
    let team = common::team("Acme").await?;
    let owned = webhooks()
        .await?
        .for_owner(team.webhook_owner())
        .outbound()
        .create(CreateOutboundEndpoint::new(EXAMPLE).events(["invoice.*"]))
        .await?
        .endpoint;
    endpoint(&["invoice.*"]).await?;
    broadcast_as_webhook(&InvoicePaid {
        invoice: 42,
        owner: Some(team.webhook_owner()),
    })
    .await?;
    let delivery = OutboundDelivery::query().first().await?.unwrap();
    assert_eq!(OutboundDelivery::query().count().await?, 1);
    assert_eq!(delivery.endpoint_id, owned.id);
    let body: Value = serde_json::from_str(&delivery.sent_body().unwrap()).unwrap();
    assert_eq!(body["data"], json!({"invoice": 42}));
    testing_for_rust_laravel::json::assert_no_class_names(&body);
    queue.assert_pushed_times::<DeliverWebhook>(1);
    // App-level: the ownerless endpoints only.
    let sent = team.broadcast_webhook("invoice.void", json!({})).await?;
    assert_eq!(sent.len(), 1);
    broadcast_as_webhook(&InvoicePaid {
        invoice: 7,
        owner: None,
    })
    .await?;
    assert_eq!(OutboundDelivery::query().count().await?, 3);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn racing_failures_disable_the_endpoint_once(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let events = laravel::event::fake();
    let server = Server::start(vec![("/gone", common::status(410))]).await;
    let target = common::outbound(&server.url("/gone")).await?;
    let api = webhooks().await?;
    let first = api.outbound().send(&target, "invoice.paid", json!({}), None).await?;
    let second = api.outbound().send(&target, "invoice.paid", json!({}), None).await?;
    common::attempt(&app, first.id).await?;
    common::attempt(&app, second.id).await?;
    assert_eq!(events.dispatched::<EndpointDisabled>().len(), 1);
    assert_eq!(reload(second.id).await?.status, OutboundStatus::Cancelled);
    Ok(())
}
