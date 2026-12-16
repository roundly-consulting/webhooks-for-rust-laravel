//! Q28: ULID keys bind lower case, as PHP's `HasUlids` stores them, so every keyset walk
//! (`where id > last`) pages through the rows PHP wrote: each walk reaches every lower-case row
//! (the `ulid-ids` build). The "did not move past" guard stays for a table that mixes cases.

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

/// Re-keys the row `id` of `table` in lower case, as PHP stores it (a no-op once this crate
/// writes lower case too).
async fn lower(table: &str, id: WebhookId) -> laravel::Result<()> {
    db::table(table)
        .filter(col("id").eq(id))
        .update(values! { id: id.to_string().to_ascii_lowercase() })
        .await?;
    Ok(())
}

/// Runs `walk`, which must finish (never repeat a page) and succeed.
async fn walks<T: std::fmt::Debug>(walk: impl std::future::Future<Output = Result<T, WebhooksError>>) -> T {
    let walked = tokio::time::timeout(Duration::from_secs(30), walk).await;
    let Ok(walked) = walked else {
        panic!("it repeated a page forever");
    };
    walked.unwrap_or_else(|error| panic!("the walk must reach every lower-case row: {error}"))
}

#[laravel::test(app = common::create)]
async fn the_sweep_over_due_deliveries_walks_every_row(app: Application) -> laravel::Result<()> {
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
    assert_eq!(
        walks(async { webhooks().await?.outbound().dispatch_due().await }).await,
        2
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn the_sweep_over_unqueued_inbound_deliveries_walks_every_row(app: Application) -> laravel::Result<()> {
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
    assert_eq!(
        walks(async { webhooks().await?.outbound().dispatch_due().await }).await,
        2
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn redelivering_failed_deliveries_walks_every_row(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let _queue = queue::fake();
    let target = common::outbound(EXAMPLE).await?;
    for _ in 0..2 {
        let delivery =
            create!(OutboundDelivery::factory() { endpoint: &target, status: OutboundStatus::Failed }).await?;
        lower("webhook_outbound_deliveries", delivery.id).await?;
    }
    let result = walks(async {
        webhooks()
            .await?
            .outbound()
            .redeliver_failed(&target, None, false)
            .await
    })
    .await;
    assert_eq!(result.queued, 2, "{result:?}");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn pruning_walks_every_row(app: Application) -> laravel::Result<()> {
    let _ = &app;
    for _ in 0..2 {
        let delivery = create!(InboundDelivery::factory() { status: InboundStatus::Processed }).await?;
        lower("webhook_inbound_deliveries", delivery.id).await?;
    }
    let options = PruneOptions {
        dry_run: true,
        now: Some(laravel::now().timestamp() + 96_000.hours()),
    };
    let result = walks(async { webhooks().await?.prune(options).await }).await;
    assert_eq!(result.inbound_deliveries, 2, "{result:?}");
    Ok(())
}
