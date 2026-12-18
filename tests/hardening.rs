//! Wave 5a bug-hunt fixes: each test failed on the code before its fix.

mod common;

use common::{Server, ok, status};
use laravel::event::Event;
use laravel::model::{Created, update};
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::json;
#[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
use webhooks_for_rust_laravel::data::PruneOptions;
use webhooks_for_rust_laravel::enums::{AttemptError, OutboundStatus};
use webhooks_for_rust_laravel::models::{OutboundAttempt, OutboundDelivery, OutboundEndpoint};
use webhooks_for_rust_laravel::webhooks;

async fn reload(id: webhooks_for_rust_laravel::WebhookId) -> laravel::Result<OutboundDelivery> {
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

async fn attempts_of(delivery: webhooks_for_rust_laravel::WebhookId) -> laravel::Result<Vec<OutboundAttempt>> {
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

fn status_write_refused() -> Application {
    common::create_for_ddl("status_write_refused")
}

/// A trigger that refuses every write moving a delivery to `retrying`, in the driver's dialect.
async fn refuse_retrying(installed: bool) -> laravel::Result<()> {
    let sql = match (installed, common::on_mysql(), common::on_postgres()) {
        (true, true, _) => {
            "CREATE TRIGGER webhooks_fail_retrying BEFORE UPDATE ON webhook_outbound_deliveries FOR EACH ROW \
             BEGIN IF NEW.status = 'retrying' AND NOT (OLD.status <=> NEW.status) THEN \
             SIGNAL SQLSTATE '45000' SET MESSAGE_TEXT = 'refused'; END IF; END"
        }
        (true, _, true) => {
            "CREATE FUNCTION webhooks_fail_retrying() RETURNS trigger LANGUAGE plpgsql AS \
             'BEGIN RAISE EXCEPTION ''refused''; END'; \
             CREATE TRIGGER webhooks_fail_retrying BEFORE UPDATE OF status ON webhook_outbound_deliveries \
             FOR EACH ROW WHEN (NEW.status = 'retrying') EXECUTE FUNCTION webhooks_fail_retrying()"
        }
        (true, _, _) => {
            "CREATE TRIGGER webhooks_fail_retrying BEFORE UPDATE OF status ON webhook_outbound_deliveries \
             WHEN NEW.status = 'retrying' BEGIN SELECT RAISE(ABORT, 'refused'); END"
        }
        (false, _, true) => {
            "DROP TRIGGER webhooks_fail_retrying ON webhook_outbound_deliveries; \
             DROP FUNCTION webhooks_fail_retrying()"
        }
        (false, _, _) => "DROP TRIGGER webhooks_fail_retrying",
    };
    // Fixed SQL, no input; unprepared because MySQL can't prepare a trigger body.
    laravel::db::connection(&laravel::db::manager().default_connection_name())?
        .query(laravel::db::AssertSqlSafe(sql))
        .unprepared()
        .await?;
    Ok(())
}

#[laravel::test(app = status_write_refused)]
async fn a_failed_status_write_leaves_the_row_for_the_sweep(app: Application) -> laravel::Result<()> {
    if common::on_mysql() {
        app.command("migrate:fresh --force").await.assert_successful();
    }
    common::local_fake(&app);
    let _queue = queue::fake();
    let server = Server::start(vec![("/hook", status(500))]).await;
    let (_, delivery) = queued(&server).await?;
    refuse_retrying(true).await?;
    let stuck = common::attempt(&app, delivery.id).await?;
    // Nothing half-written: the attempt and the bookkeeping rolled back together, the claim stays.
    assert_eq!(stuck.status, OutboundStatus::Sending);
    assert_eq!(stuck.attempts, 0);
    assert!(stuck.claimed_until.is_some());
    assert!(attempts_of(delivery.id).await?.is_empty());

    refuse_retrying(false).await?;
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

/// Deliveries kept forever, so a prune clears bodies and deletes no row.
#[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
fn keep_deliveries() -> Application {
    common::configure_with(&[("WEBHOOKS_DELIVERY_RETENTION_DAYS", "forever")]).create()
}

// Bulk-inserts integer-keyed rows in SQL: the integer-keyed build only.
#[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
#[laravel::test(app = keep_deliveries)]
async fn prune_never_clears_a_body_that_was_redelivered_meanwhile(app: Application) -> laravel::Result<()> {
    // A SQLite trigger redelivers mid-prune: MySQL refuses a trigger that writes its own table
    // (error 1442), so no other driver runs it.
    if common::on_postgres() || common::on_mysql() {
        return Ok(());
    }
    common::local_fake(&app);
    let endpoint = common::outbound("http://local.test/hook").await?;
    let endpoint_id = endpoint.id;
    // 501 finished deliveries a year old: two pages of the prune's id-by-id update.
    laravel::db::query!(
        "INSERT INTO webhook_outbound_deliveries (public_id, endpoint_id, event_type, body, body_bytes, \
         body_digest, status, attempts, series, max_attempts, created_at, updated_at) \
         WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 501) \
         SELECT printf('%026d', i), {endpoint_id}, 'invoice.paid', 'raw:{{}}', 2, \
         printf('%064d', 0), 'succeeded', 1, 1, 8, '2020-01-01 00:00:00', '2020-01-01 00:00:00' FROM n"
    )
    .insert()
    .await?;
    let ids: Vec<i64> = OutboundDelivery::query()
        .order_by(OutboundDelivery::id)
        .pluck(OutboundDelivery::id)
        .await?;
    let (first, last) = (ids[0], ids[500]);
    // Clearing the first page redelivers the last row (a redelivery that started in between).
    // Trigger bodies take no bound values: the ids are written in (integers, never input).
    let trigger = format!(
        "CREATE TRIGGER webhooks_redeliver AFTER UPDATE OF body ON webhook_outbound_deliveries \
         WHEN OLD.id = {first} BEGIN UPDATE webhook_outbound_deliveries SET status = 'pending' \
         WHERE id = {last}; END"
    );
    laravel::db::connection(&laravel::db::manager().default_connection_name())?
        .query(laravel::db::AssertSqlSafe(trigger))
        .statement()
        .await?;
    webhooks().await?.prune(PruneOptions::default()).await?;
    // Counted in the table, not from the result: Laravel Rust 0.3 counts a SQLite update's
    // changes as a `total_changes()` delta, so the trigger's own update adds one.
    let cleared = OutboundDelivery::query()
        .filter(OutboundDelivery::body.is_null())
        .count()
        .await?;
    assert_eq!(cleared, 500);
    assert_eq!(reload(last).await?.body.as_deref(), Some("raw:{}"));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn one_undecryptable_endpoint_does_not_fail_a_broadcast(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let _queue = queue::fake();
    let broken = common::outbound("http://local.test/broken").await?;
    let healthy = common::outbound("http://local.test/healthy").await?;
    let id = broken.id;
    laravel::db::query!("UPDATE webhook_outbound_endpoints SET secret = 'garbage' WHERE id = {id}")
        .statement()
        .await?;
    let deliveries = webhooks()
        .await?
        .broadcast("invoice.paid", json!({"invoice": 42}), None)
        .await?;
    assert_eq!(deliveries.len(), 1);
    assert_eq!(deliveries[0].endpoint_id, healthy.id);
    Ok(())
}
