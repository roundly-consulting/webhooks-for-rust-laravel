//! Wave 5a bug-hunt fixes: each test failed on the code before its fix.

mod common;

use common::{Server, ok, status};
use laravel::event::Event;
use laravel::model::{Created, update};
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::json;
use webhooks_for_rust_laravel::enums::{AttemptError, OutboundStatus};
use webhooks_for_rust_laravel::models::{OutboundAttempt, OutboundDelivery, OutboundEndpoint};
use webhooks_for_rust_laravel::webhooks;

async fn reload(id: i64) -> laravel::Result<OutboundDelivery> {
    Ok(OutboundDelivery::query()
        .filter(OutboundDelivery::id.eq(id))
        .first()
        .await?
        .unwrap())
}

async fn queued(server: &Server) -> laravel::Result<(OutboundEndpoint, OutboundDelivery)> {
    let endpoint = common::outbound(&server.url("/hook")).await?;
    let delivery = webhooks()
        .await?
        .outbound()
        .send(&endpoint, "invoice.paid", json!({"invoice": 42}), None)
        .await?;
    Ok((endpoint, delivery))
}

async fn attempts_of(delivery: i64) -> laravel::Result<Vec<OutboundAttempt>> {
    OutboundAttempt::query()
        .filter(OutboundAttempt::delivery_id.eq(delivery))
        .order_by(OutboundAttempt::id)
        .get()
        .await
}

#[laravel::test(app = common::create)]
async fn a_body_that_no_longer_decrypts_is_never_sent_as_empty(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let _queue = queue::fake();
    let server = Server::start(vec![("/hook", ok("thanks"))]).await;
    let (_, mut delivery) = queued(&server).await?;
    update!(delivery {
        body: Some("enc:garbage".to_owned())
    })
    .await?;
    let delivery = common::attempt(&app, delivery.id).await?;
    assert!(server.seen().is_empty(), "nothing may leave");
    assert_eq!(delivery.status, OutboundStatus::Retrying);
    let recorded = attempts_of(delivery.id).await?;
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].error_code, Some(AttemptError::Unexpected));
    assert_eq!(recorded[0].error_message.as_deref(), Some("DecryptException"));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_body_pruned_after_the_claim_is_never_sent_as_empty(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let _queue = queue::fake();
    let server = Server::start(vec![("/hook", ok("thanks"))]).await;
    let (_, mut delivery) = queued(&server).await?;
    update!(delivery { body: None::<String> }).await?;
    let delivery = common::attempt(&app, delivery.id).await?;
    assert!(server.seen().is_empty());
    let recorded = attempts_of(delivery.id).await?;
    assert_eq!(recorded[0].error_message.as_deref(), Some("PayloadPrunedException"));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn an_endpoint_that_no_longer_decrypts_records_an_unexpected_attempt(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let _queue = queue::fake();
    let server = Server::start(vec![("/hook", ok("thanks"))]).await;
    let (endpoint, delivery) = queued(&server).await?;
    let id = endpoint.id;
    laravel::db::query!("UPDATE webhook_outbound_endpoints SET secret = 'garbage' WHERE id = {id}")
        .statement()
        .await?;
    let delivery = common::attempt(&app, delivery.id).await?;
    assert!(server.seen().is_empty());
    assert_eq!(delivery.status, OutboundStatus::Retrying);
    assert_eq!(delivery.attempts, 1);
    let recorded = attempts_of(delivery.id).await?;
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].error_code, Some(AttemptError::Unexpected));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_failed_status_write_leaves_the_row_for_the_sweep(app: Application) -> laravel::Result<()> {
    if common::on_postgres() {
        return Ok(()); // a SQLite trigger fails the write
    }
    common::local_fake(&app);
    let _queue = queue::fake();
    let server = Server::start(vec![("/hook", status(500))]).await;
    let (_, delivery) = queued(&server).await?;
    laravel::db::query!(
        "CREATE TRIGGER webhooks_fail_retrying BEFORE UPDATE OF status ON webhook_outbound_deliveries \
         WHEN NEW.status = 'retrying' BEGIN SELECT RAISE(ABORT, 'refused'); END"
    )
    .statement()
    .await?;
    let stuck = common::attempt(&app, delivery.id).await?;
    // Nothing half-written: the attempt and the bookkeeping rolled back together, the claim stays.
    assert_eq!(stuck.status, OutboundStatus::Sending);
    assert_eq!(stuck.attempts, 0);
    assert!(stuck.claimed_until.is_some());
    assert!(attempts_of(delivery.id).await?.is_empty());

    laravel::db::query!("DROP TRIGGER webhooks_fail_retrying")
        .statement()
        .await?;
    app.travel(10.minutes());
    webhooks().await?.outbound().dispatch_due().await?;
    let recovered = reload(delivery.id).await?;
    assert_eq!(recovered.status, OutboundStatus::Retrying);
    assert_eq!(recovered.attempts, 1);
    let recorded = attempts_of(delivery.id).await?;
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].error_code, Some(AttemptError::WorkerLost));
    Ok(())
}

async fn host_listener_fails(_event: Event<Created<OutboundDelivery>>) -> laravel::Result<()> {
    Err(laravel::Error::msg("host listener failed"))
}

fn failing_host_listener() -> Application {
    common::configure()
        .with_events(|events, _| {
            events.listen(host_listener_fails);
        })
        .create()
}

#[laravel::test(app = failing_host_listener)]
async fn a_host_listener_failing_after_the_commit_returns_the_stored_delivery(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let _queue = queue::fake();
    let server = Server::start(vec![("/hook", ok("thanks"))]).await;
    let (_, delivery) = queued(&server).await?;
    assert_eq!(reload(delivery.id).await?.public_id, delivery.public_id);
    assert_eq!(OutboundDelivery::query().count().await?, 1);
    Ok(())
}
