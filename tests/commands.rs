//! The `webhooks:*` commands, as the PHP twin's `CommandsTest`, `EndpointCommandsTest` and
//! `DoctorTest`.

mod common;

use common::{EXAMPLE, example_dns};
use laravel::model::create;
use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::Value;
use webhooks_for_rust_laravel::data::{CreateInboundEndpoint, CreateOutboundEndpoint};
use webhooks_for_rust_laravel::enums::{InboundStatus, OutboundStatus};
use webhooks_for_rust_laravel::models::{InboundDelivery, InboundEndpoint, OutboundDelivery, OutboundEndpoint};
use webhooks_for_rust_laravel::{DeliverWebhook, HasWebhooks, ProcessInboundDelivery, webhooks};

async fn outbound() -> laravel::Result<OutboundEndpoint> {
    Ok(webhooks()
        .await?
        .outbound()
        .create(CreateOutboundEndpoint::new(EXAMPLE).events(["*"]))
        .await?
        .endpoint)
}

#[laravel::test(app = common::create)]
async fn install_lists_the_next_steps(app: Application) -> laravel::Result<()> {
    app.command("webhooks:install")
        .await
        .assert_successful()
        .assert_error_output_contains("Webhooks installed.")
        .assert_output_contains("Run `laravel migrate`.")
        .assert_output_missing("php artisan");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn rotates_a_secret_and_prints_it_once(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let (inbound, _) = common::inbound(None).await?;
    let out = outbound().await?;
    let result = app
        .command(&format!("webhooks:rotate-secret inbound {} --grace=60", inbound.id))
        .await;
    result
        .assert_successful()
        .assert_error_output_contains("Secret rotated.");
    let reloaded = InboundEndpoint::query()
        .filter(InboundEndpoint::id.eq(inbound.id))
        .first()
        .await?
        .unwrap();
    assert!(result.output().contains(&reloaded.active_secrets()[0]));
    app.command(&format!("webhooks:rotate-secret outbound {}", out.id))
        .await
        .assert_successful();
    app.command("webhooks:rotate-secret sideways 1")
        .await
        .assert_exit_code(2);
    app.command("webhooks:rotate-secret inbound 1 --grace=soon")
        .await
        .assert_exit_code(2);
    app.command("webhooks:rotate-secret inbound 999")
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("The endpoint was not found.");
    app.command(&format!(
        "webhooks:rotate-secret inbound {} --grace=99999999",
        inbound.id
    ))
    .await
    .assert_exit_code(1);
    // Past i64: saturated and refused as too long (as PHP's `(int)` cast), never the default.
    let before = InboundEndpoint::query()
        .filter(InboundEndpoint::id.eq(inbound.id))
        .first()
        .await?
        .unwrap();
    app.command(&format!(
        "webhooks:rotate-secret inbound {} --grace=99999999999999999999",
        inbound.id
    ))
    .await
    .assert_exit_code(1);
    let after = InboundEndpoint::query()
        .filter(InboundEndpoint::id.eq(inbound.id))
        .first()
        .await?
        .unwrap();
    assert_eq!(after.active_secrets(), before.active_secrets());
    Ok(())
}

#[laravel::test(app = common::create)]
async fn redelivers_and_replays_by_public_id(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let queue = queue::fake();
    let out = outbound().await?;
    let delivery = create!(OutboundDelivery::factory() { endpoint: &out, status: OutboundStatus::Failed }).await?;
    app.command(&format!("webhooks:redeliver {}", delivery.webhook_id()))
        .await
        .assert_successful()
        .assert_error_output_contains("The delivery was queued again.");
    queue.assert_pushed::<DeliverWebhook>();
    app.command("webhooks:redeliver msg_nope").await.assert_exit_code(1);
    app.command("webhooks:redeliver").await.assert_exit_code(1);
    // A delivery under way can't be sent again.
    app.command(&format!("webhooks:redeliver {}", delivery.webhook_id()))
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("still in progress");

    let failed = create!(OutboundDelivery::factory() { endpoint: &out, status: OutboundStatus::Failed }).await?;
    let _ = failed;
    app.command(&format!("webhooks:redeliver --endpoint={} --since=2000-01-01", out.id))
        .await
        .assert_successful()
        .assert_error_output_contains("again; skipped 0");
    app.command(&format!(
        "webhooks:redeliver --endpoint={} --since=yesterday-ish",
        out.id
    ))
    .await
    .assert_exit_code(1);
    app.command("webhooks:redeliver --endpoint=999")
        .await
        .assert_exit_code(1);
    app.command(&format!(
        "webhooks:redeliver --endpoint={} --cancelled --since=2000-01-01T00:00:00",
        out.id
    ))
    .await
    .assert_successful();

    let (inbound, _) = common::inbound(None).await?;
    let received = create!(InboundDelivery::factory() { endpoint: &inbound, status: InboundStatus::Processed }).await?;
    app.command(&format!("webhooks:replay {}", received.public_id))
        .await
        .assert_successful()
        .assert_error_output_contains("queued for a replay");
    queue.assert_pushed::<ProcessInboundDelivery>();
    app.command("webhooks:replay nope").await.assert_exit_code(1);
    let live = create!(InboundDelivery::factory() {
        endpoint: &inbound,
        status: InboundStatus::Processing,
        processing_started_at: Some(laravel::now().timestamp()),
    })
    .await?;
    app.command(&format!("webhooks:replay {}", live.public_id))
        .await
        .assert_exit_code(1);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn runs_the_sweep_and_prunes_with_a_dry_run(app: Application) -> laravel::Result<()> {
    app.command("webhooks:retry")
        .await
        .assert_successful()
        .assert_error_output_contains("Dispatched 0 delivery job(s).");
    app.travel_to(common::now());
    create!(InboundDelivery::factory() {
        received_at: laravel::time::Timestamp::from_second(common::NOW - 100 * 86_400).unwrap()
    })
    .await?;
    app.command("webhooks:prune --dry-run")
        .await
        .assert_successful()
        .assert_error_output_contains("Would prune");
    assert_eq!(InboundDelivery::query().count().await?, 1);
    app.command("webhooks:prune")
        .await
        .assert_successful()
        .assert_error_output_contains("Pruned");
    assert_eq!(InboundDelivery::query().count().await?, 0);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn lists_enables_and_pings_endpoints(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let _queue = queue::fake();
    app.command("webhooks:endpoints")
        .await
        .assert_successful()
        .assert_error_output_contains("No endpoints.");
    let team = common::team("Acme").await?;
    let created = webhooks()
        .await?
        .for_owner(team.webhook_owner())
        .inbound()
        .create(CreateInboundEndpoint::new().name("Billing"))
        .await?;
    let out = webhooks()
        .await?
        .outbound()
        .create(
            CreateOutboundEndpoint::new("https://hooks.example.com/in/tok3n")
                .events(["*"])
                .name("Receiver"),
        )
        .await?;
    let listed = app.command("webhooks:endpoints").await;
    listed
        .assert_successful()
        .assert_output_contains("Billing")
        .assert_output_contains("hooks.example.com");
    for leak in [created.secret.as_str(), out.secret.as_str(), "tok3n"] {
        assert!(!listed.output().contains(leak));
    }
    app.command(&format!("webhooks:endpoints --owner=Team:{}", team.id))
        .await
        .assert_successful()
        .assert_output_contains("Billing")
        .assert_output_missing("Receiver");
    app.command("webhooks:endpoints --owner=nonsense")
        .await
        .assert_exit_code(2);
    // Canonical keys only: `05` never names team 5.
    for spelling in [format!("0{}", team.id), format!("+{}", team.id)] {
        app.command(&format!("webhooks:endpoints --owner=Team:{spelling}"))
            .await
            .assert_exit_code(2);
    }

    let disabled = webhooks().await?.outbound().disable(out.endpoint).await?;
    app.command(&format!("webhooks:ping {}", disabled.id))
        .await
        .assert_exit_code(1)
        .assert_error_output_contains("enable it first");
    app.command(&format!("webhooks:enable outbound {}", disabled.id))
        .await
        .assert_successful()
        .assert_error_output_contains("The endpoint is enabled.");
    let off = webhooks().await?.inbound().disable(created.endpoint).await?;
    app.command(&format!("webhooks:enable inbound {}", off.id))
        .await
        .assert_successful();
    app.command("webhooks:enable sideways 1").await.assert_exit_code(2);
    app.command("webhooks:enable inbound 999").await.assert_exit_code(1);
    app.command(&format!("webhooks:enable inbound 0{}", off.id))
        .await
        .assert_exit_code(1);
    app.command(&format!("webhooks:ping {}", disabled.id))
        .await
        .assert_successful()
        .assert_error_output_contains("webhook.ping");
    let ping = OutboundDelivery::query().first().await?.unwrap();
    assert_eq!(ping.event_type, "webhook.ping");
    app.command("webhooks:ping 999").await.assert_exit_code(1);
    Ok(())
}

fn scratch() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("webhooks-make-scheme-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn create_scratch() -> Application {
    let dir = scratch();
    common::configure_with(&[("APP_BASE_PATH", dir.to_str().unwrap())]).create()
}

#[laravel::test(app = create_scratch)]
async fn make_scheme_writes_a_recipe_once(app: Application) -> laravel::Result<()> {
    let dir = scratch();
    app.command("webhooks:make-scheme github")
        .await
        .assert_successful()
        .assert_error_output_contains("src/webhooks/schemes/git_hub_scheme.rs")
        .assert_error_output_contains("extend('name', GitHubScheme::class)");
    let written = std::fs::read_to_string(dir.join("src/webhooks/schemes/git_hub_scheme.rs")).unwrap();
    assert!(written.contains("pub struct GitHubScheme") && written.contains("x-hub-signature-256"));
    app.command("webhooks:make-scheme github").await.assert_exit_code(1);
    app.command("webhooks:make-scheme github --force")
        .await
        .assert_successful();
    app.command("webhooks:make-scheme stripe acme_billing")
        .await
        .assert_successful();
    assert!(dir.join("src/webhooks/schemes/acme_billing.rs").exists());
    app.command("webhooks:make-scheme").await.assert_successful();
    assert!(dir.join("src/webhooks/schemes/webhook_scheme.rs").exists());
    app.command("webhooks:make-scheme nope").await.assert_exit_code(2);
    app.command("webhooks:make-scheme blank 9lives")
        .await
        .assert_exit_code(2);
    std::fs::remove_dir_all(dir).unwrap();
    Ok(())
}

async fn doctor(app: &Application) -> Vec<String> {
    let result = app.command("webhooks:doctor --json").await;
    let rows: Value = serde_json::from_str(result.output().trim()).unwrap_or(Value::Null);
    rows.as_array().map_or_default(|rows| {
        rows.iter()
            .map(|row| row["check"].as_str().unwrap_or_default().to_owned())
            .collect()
    })
}

fn create_healthy() -> Application {
    common::configure_with(&[
        ("QUEUE_CONNECTION", "database"),
        ("WEBHOOKS_ALLOW_HTTP", "false"),
        ("HTTP_CLIENT_RATE_LIMITS_STORE", "cache"),
        ("CACHE_STORE", "database"),
        ("SENTINEL_IDEMPOTENCY_STORE", "database"),
    ])
    .create()
}

#[laravel::test(app = common::create)]
async fn doctor_reports_the_test_setup(app: Application) -> laravel::Result<()> {
    let checks = doctor(&app).await;
    assert!(checks.contains(&"sync_queue".to_owned()), "{checks:?}");
    let result = app.command("webhooks:doctor").await;
    assert!(!result.output().is_empty() || !result.error_output().is_empty());
    Ok(())
}

#[laravel::test(app = create_healthy)]
async fn doctor_checks_endpoints(app: Application) -> laravel::Result<()> {
    let baseline = doctor(&app).await;
    assert!(!baseline.contains(&"sync_queue".to_owned()), "{baseline:?}");
    let (mut inbound, _) = common::inbound(None).await?;
    laravel::model::update!(inbound {
        signature_scheme: "gone",
        handler: Some("gone")
    })
    .await?;
    let rfc = webhooks()
        .await?
        .inbound()
        .create(CreateInboundEndpoint::new().scheme("rfc9421"))
        .await?;
    let _ = rfc;
    create!(OutboundEndpoint::factory() { signature_scheme: "rfc9421" }).await?;
    create!(OutboundDelivery::factory() {
        status: OutboundStatus::Pending,
        next_attempt_at: Some(laravel::now().timestamp() - 1.hours()),
    })
    .await?;
    let checks = doctor(&app).await;
    for check in [
        "unknown_scheme",
        "unknown_handler",
        "rfc9421_no_key",
        "rfc9421_outbound_no_key",
        "sweep_stalled",
    ] {
        assert!(checks.contains(&check.to_owned()), "{check}: {checks:?}");
    }
    app.command("webhooks:doctor").await.assert_exit_code(1);
    Ok(())
}

fn create_unscheduled() -> Application {
    common::configure_with(&[("WEBHOOKS_SCHEDULE", "false"), ("WEBHOOKS_SSRF_GUARD", "false")]).create()
}

#[laravel::test(app = create_unscheduled)]
async fn doctor_flags_a_disabled_schedule_and_guard(app: Application) -> laravel::Result<()> {
    let checks = doctor(&app).await;
    for check in ["schedule_disabled", "ssrf_disabled"] {
        assert!(checks.contains(&check.to_owned()), "{check}: {checks:?}");
    }
    Ok(())
}
