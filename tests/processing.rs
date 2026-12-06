//! Running handlers: once per run, replays, failures and retention, as the PHP twin's
//! `ProcessingTest`.

mod common;

use std::sync::{Arc, Mutex};

use common::send;
use laravel::model::create;
use laravel::queue;
use laravel::testing::RunsJobs;
use laravel::testing::prelude::*;
use serde_json::json;
use webhooks_for_rust_laravel::data::{CreateInboundEndpoint, PruneOptions};
use webhooks_for_rust_laravel::enums::InboundStatus;
use webhooks_for_rust_laravel::events::{WebhookProcessingFailed, WebhookReceived};
use webhooks_for_rust_laravel::handlers::{InboundWebhook, handlers};
use webhooks_for_rust_laravel::models::{InboundDelivery, InboundEndpoint};
use webhooks_for_rust_laravel::testing::SignedWebhookRequest;
use webhooks_for_rust_laravel::{ProcessInboundDelivery, WebhooksError, webhooks};

async fn only() -> laravel::Result<InboundDelivery> {
    Ok(InboundDelivery::query().first().await?.unwrap())
}

type Seen = Arc<Mutex<Vec<InboundWebhook>>>;

fn recording(alias: &str) -> laravel::Result<Seen> {
    let seen: Seen = Arc::default();
    let recorded = seen.clone();
    handlers().register_fn(alias, move |webhook| {
        let recorded = recorded.clone();
        async move {
            recorded.lock().unwrap().push(webhook);
            Ok(())
        }
    })?;
    Ok(seen)
}

#[laravel::test(app = common::create)]
async fn an_endpoint_without_a_handler_fires_the_event_only(app: Application) -> laravel::Result<()> {
    let events = laravel::event::fake();
    let (endpoint, _) = common::inbound(None).await?;
    send(
        &app,
        SignedWebhookRequest::new(&endpoint).payload(json!({"type": "invoice.paid", "data": {"id": 1}})),
    )
    .await?
    .assert_status(202);
    events.assert_dispatched_where::<WebhookReceived>(|event| {
        event.webhook.event_type.as_deref() == Some("invoice.paid")
            && event.webhook.get("data") == Some(&json!({"id": 1}))
            && !event.webhook.is_replay
            && event.webhook.run == 1
    });
    let delivery = only().await?;
    assert_eq!(delivery.status, InboundStatus::Processed);
    assert_eq!(delivery.attempts, 1);
    assert!(delivery.duration_ms.is_some());
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_duplicated_job_runs_the_handler_once_and_a_replay_runs_it_again(app: Application) -> laravel::Result<()> {
    let seen = recording("processing-once")?;
    let (endpoint, _) = common::inbound(Some("processing-once")).await?;
    send(&app, SignedWebhookRequest::new(&endpoint))
        .await?
        .assert_status(202);
    let delivery = only().await?;
    app.job(ProcessInboundDelivery {
        delivery_id: delivery.id,
        run: 1,
        replay: false,
    })
    .await
    .assert_succeeded();
    app.job(ProcessInboundDelivery {
        delivery_id: delivery.id,
        run: 1,
        replay: false,
    })
    .await
    .assert_succeeded();
    assert_eq!(seen.lock().unwrap().len(), 1);
    let replayed = webhooks().await?.inbound().replay(delivery).await?;
    assert_eq!(replayed.runs, 2);
    let runs: Vec<(bool, i64)> = seen
        .lock()
        .unwrap()
        .iter()
        .map(|webhook| (webhook.is_replay, webhook.run))
        .collect();
    assert_eq!(runs, vec![(false, 1), (true, 2)]);
    handlers().forget("processing-once");
    Ok(())
}

fn create_queued() -> Application {
    common::configure_with(&[
        ("QUEUE_CONNECTION", "database"),
        ("WEBHOOKS_INBOUND_HANDLER_TRIES", "2"),
    ])
    .create()
}

#[laravel::test(app = create_queued)]
async fn a_failing_handler_is_retried_then_marked_failed(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let events = laravel::event::fake();
    handlers().register_fn("processing-failing", |webhook: InboundWebhook| async move {
        Err(std::io::Error::other(format!("ledger down for {}", webhook.get("card").unwrap())).into())
    })?;
    let (endpoint, _) = common::inbound(Some("processing-failing")).await?;
    send(
        &app,
        SignedWebhookRequest::new(&endpoint).payload(json!({"type": "card.added", "card": "4111111111111111"})),
    )
    .await?
    .assert_status(202);
    let delivery = only().await?;
    let job = || ProcessInboundDelivery {
        delivery_id: delivery.id,
        run: 1,
        replay: false,
    };
    app.job(job()).await.assert_released_after(10.seconds());
    app.job(job()).attempt(2).await.assert_failed_with::<std::io::Error>();
    let delivery = only().await?;
    assert_eq!(delivery.status, InboundStatus::Failed);
    assert_eq!(delivery.last_error_code.as_deref(), Some("handler_failed"));
    // The type only: the message may carry payload data.
    assert_eq!(delivery.last_error_message.as_deref(), Some("Error"));
    events.assert_dispatched_where::<WebhookProcessingFailed>(|event| event.error_code == "handler_failed");
    handlers().forget("processing-failing");
    Ok(())
}

#[laravel::test(app = create_queued)]
async fn fails_a_run_whose_handler_alias_is_gone(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (endpoint, _) = common::inbound(None).await?;
    send(&app, SignedWebhookRequest::new(&endpoint))
        .await?
        .assert_status(202);
    let mut delivery = only().await?;
    let mut endpoint = endpoint;
    laravel::model::update!(endpoint {
        handler: Some("processing-vanished")
    })
    .await?;
    laravel::model::update!(delivery {
        status: InboundStatus::Queued
    })
    .await?;
    app.job(ProcessInboundDelivery {
        delivery_id: delivery.id,
        run: 1,
        replay: false,
    })
    .attempt(2)
    .await
    .assert_failed_with::<WebhooksError>();
    assert_eq!(only().await?.status, InboundStatus::Failed);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn ignores_a_job_whose_delivery_is_gone(app: Application) -> laravel::Result<()> {
    app.job(ProcessInboundDelivery {
        delivery_id: webhooks_for_rust_laravel::parse_webhook_id(common::MISSING_ID).unwrap(),
        run: 1,
        replay: false,
    })
    .await
    .assert_succeeded();
    assert_eq!(InboundDelivery::query().count().await?, 0);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn replaying_a_pruned_delivery_fails_and_prune_clears_expired_secrets(app: Application) -> laravel::Result<()> {
    app.travel_to(common::now());
    let old = create!(InboundDelivery::factory() { received_at: laravel::time::Timestamp::from_second(common::NOW - 40 * 86_400).unwrap() }).await?;
    let (mut endpoint, _) = common::inbound(None).await?;
    let grace = laravel::time::Timestamp::from_second(common::NOW + 3_600).unwrap();
    webhooks()
        .await?
        .inbound()
        .rotate_secret(&mut endpoint, Some(grace), None)
        .await?;
    let dry = webhooks()
        .await?
        .prune(PruneOptions {
            dry_run: true,
            now: None,
        })
        .await?;
    assert!(dry.dry_run && dry.inbound_payloads == 1);
    app.travel(2.hours());
    let result = webhooks().await?.prune(PruneOptions::default()).await?;
    assert_eq!(result.inbound_payloads, 1);
    assert_eq!(result.expired_secrets, 1);
    let endpoint = InboundEndpoint::query()
        .filter(InboundEndpoint::id.eq(endpoint.id))
        .first()
        .await?
        .unwrap();
    assert!(endpoint.previous_secret.is_none());
    let old = InboundDelivery::query()
        .filter(InboundDelivery::id.eq(old.id))
        .first()
        .await?
        .unwrap();
    assert!(old.payload_pruned_at.is_some());
    let replayed = webhooks().await?.inbound().replay(old).await;
    assert!(matches!(replayed, Err(WebhooksError::PayloadPruned)));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn inbound_webhook_helpers_read_payload_headers_and_owner(app: Application) -> laravel::Result<()> {
    let seen = recording("processing-helpers")?;
    let team = common::team("Acme").await?;
    let endpoint = webhooks()
        .await?
        .inbound()
        .create(
            CreateInboundEndpoint::new()
                .handler("processing-helpers")
                .owner(common::owner(&team)),
        )
        .await?
        .endpoint;
    send(
        &app,
        SignedWebhookRequest::new(&endpoint)
            .payload(json!({"type": "invoice.paid", "data": {"invoice": {"id": 42}}}))
            .with_header("User-Agent", "Sender/1.0"),
    )
    .await?
    .assert_status(202);
    let webhook = seen.lock().unwrap()[0].clone();
    assert_eq!(webhook.get("data.invoice.id"), Some(&json!(42)));
    assert_eq!(webhook.get("data.missing"), None);
    assert_eq!(webhook.header("User-Agent"), Some("Sender/1.0"));
    assert_eq!(webhook.header("x-not-stored"), None);
    assert_eq!(webhook.owner(), Some(common::owner(&team)));
    handlers().forget("processing-helpers");
    Ok(())
}

#[laravel::test(app = create_queued)]
async fn a_run_past_the_handler_tries_is_failed(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let events = laravel::event::fake();
    let (endpoint, _) = common::inbound(None).await?;
    send(&app, SignedWebhookRequest::new(&endpoint))
        .await?
        .assert_status(202);
    let delivery = only().await?;
    // Releases (another worker in progress) used the two tries up: the third never runs.
    app.job(ProcessInboundDelivery {
        delivery_id: delivery.id,
        run: 1,
        replay: false,
    })
    .attempt(3)
    .await
    .assert_failed();
    let delivery = only().await?;
    assert_eq!(delivery.status, InboundStatus::Failed);
    assert_eq!(delivery.last_error_code.as_deref(), Some("handler_failed"));
    events.assert_dispatched_where::<WebhookProcessingFailed>(|event| event.error_code == "handler_failed");
    Ok(())
}
