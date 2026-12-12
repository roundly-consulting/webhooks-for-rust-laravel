//! Laravel Rust binds a ULID upper case and PHP's `HasUlids` stores it lower case, so a keyset walk
//! (`where id > last`) over lower-case delivery keys never moves its cursor. Each walk stops with an
//! error instead of repeating a page forever (the `ulid-ids` build).

#![cfg(feature = "ulid-ids")]

mod common;

use std::time::Duration;

use common::{EXAMPLE, example_dns};
use laravel::db::{self, col, values};
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use webhooks_for_rust_laravel::data::PruneOptions;
use webhooks_for_rust_laravel::enums::{InboundStatus, OutboundStatus};
use webhooks_for_rust_laravel::models::{InboundDelivery, OutboundDelivery};
use webhooks_for_rust_laravel::{WebhookId, WebhooksError, webhooks};

/// Re-keys the row `id` of `table` in lower case, as PHP stores it.
async fn lower(table: &str, id: WebhookId) -> laravel::Result<()> {
    db::table(table)
        .filter(col("id").eq(id))
        .update(values! { id: id.to_string().to_ascii_lowercase() })
        .await?;
    Ok(())
}

async fn stops<T: std::fmt::Debug>(walk: impl std::future::Future<Output = Result<T, WebhooksError>>) {
    let walked = tokio::time::timeout(Duration::from_secs(30), walk).await;
    let Ok(walked) = walked else {
        panic!("it repeated a page forever");
    };
    // SQLite compares bytes: every lower-case key sorts after the upper-case cursor, so the walk
    // must stop with an error. PostgreSQL's default collation orders letters case-insensitively,
    // so there it may finish.
    if std::env::var("DB_CONNECTION").map_or(true, |connection| connection == "sqlite") {
        let Err(error) = walked else {
            panic!("the walk must stop with an error, got {walked:?}");
        };
        assert!(error.to_string().contains("did not move past"), "{error}");
    }
}

#[laravel::test(app = common::create)]
async fn the_sweep_over_due_deliveries_stops(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let _queue = queue::fake();
    for _ in 0..2 {
        let delivery = create!(OutboundDelivery::factory() {
            status: OutboundStatus::Retrying,
            next_attempt_at: Some(laravel::now().timestamp() - 60.seconds()),
            dispatch_token: None::<String>,
        })
        .await?;
        lower("webhook_outbound_deliveries", delivery.id).await?;
    }
    stops(async { webhooks().await?.outbound().dispatch_due().await }).await;
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_sweep_over_unqueued_inbound_deliveries_stops(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let _queue = queue::fake();
    for _ in 0..2 {
        let delivery = create!(InboundDelivery::factory() {
            status: InboundStatus::Received,
            queued_at: None::<laravel::time::Timestamp>,
            received_at: laravel::now().timestamp() - 3600.seconds(),
        })
        .await?;
        lower("webhook_inbound_deliveries", delivery.id).await?;
    }
    stops(async { webhooks().await?.outbound().dispatch_due().await }).await;
    Ok(())
}

#[laravel::test(app = common::create)]
async fn redelivering_failed_deliveries_stops(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let _queue = queue::fake();
    let target = common::outbound(EXAMPLE).await?;
    for _ in 0..2 {
        let delivery =
            create!(OutboundDelivery::factory() { endpoint: &target, status: OutboundStatus::Failed }).await?;
        lower("webhook_outbound_deliveries", delivery.id).await?;
    }
    stops(async {
        webhooks()
            .await?
            .outbound()
            .redeliver_failed(&target, None, false)
            .await
    })
    .await;
    Ok(())
}

#[laravel::test(app = common::create)]
async fn pruning_stops(app: Application) -> laravel::Result<()> {
    let _ = &app;
    for _ in 0..2 {
        let delivery = create!(InboundDelivery::factory() { status: InboundStatus::Processed }).await?;
        lower("webhook_inbound_deliveries", delivery.id).await?;
    }
    let options = PruneOptions {
        dry_run: true,
        now: Some(laravel::now().timestamp() + 96_000.hours()),
    };
    stops(async { webhooks().await?.prune(options).await }).await;
    Ok(())
}
