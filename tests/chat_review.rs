//! Regression pins for the claude.ai chat review (2026-12-15).

mod common;

use common::{PARTNER_SECRET, example_dns, send};
use laravel::model::{create, update};
use laravel::queue;
use laravel::testing::prelude::*;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use sentinel_for_rust_laravel::data::keys::ImportKey;
use sentinel_for_rust_laravel::enums::Algorithm;
use sentinel_for_rust_laravel::sentinel;
use webhooks_for_rust_laravel::data::{CreateInboundEndpoint, CreateOutboundEndpoint, InboundEndpointOptions};
use webhooks_for_rust_laravel::enums::{InboundStatus, OutboundStatus, RejectionReason, SecretEncoding};
use webhooks_for_rust_laravel::models::{InboundDelivery, OutboundAttempt, OutboundDelivery, OutboundEndpoint};
use webhooks_for_rust_laravel::schemes::{EndpointSecrets, IncomingWebhook, SignatureScheme, VerifiedWebhook, schemes};
use webhooks_for_rust_laravel::testing::SignedWebhookRequest;
use webhooks_for_rust_laravel::{WebhookId, WebhooksError, webhooks};

async fn endpoint() -> laravel::Result<OutboundEndpoint> {
    Ok(webhooks()
        .await?
        .outbound()
        .create(CreateOutboundEndpoint::new(common::EXAMPLE).events(["*"]))
        .await?
        .endpoint)
}

async fn outbound(id: WebhookId) -> laravel::Result<OutboundDelivery> {
    Ok(OutboundDelivery::query()
        .filter(OutboundDelivery::id.eq(id))
        .first()
        .await?
        .unwrap())
}

async fn inbound(id: WebhookId) -> laravel::Result<InboundDelivery> {
    Ok(InboundDelivery::query()
        .filter(InboundDelivery::id.eq(id))
        .first()
        .await?
        .unwrap())
}

/// Every file `src/` embeds (`include_str!`/`include_bytes!`) ships in the published crate.
#[test]
fn f1_every_embedded_file_is_packaged() {
    let manifest = std::fs::read_to_string(format!("{}/Cargo.toml", common::DIR)).unwrap();
    let list = &manifest[manifest.find("include = [").unwrap()..];
    let list = &list[..list.find(']').unwrap()];
    let include: Vec<String> = list.split('"').skip(1).step_by(2).map(str::to_owned).collect();
    let covered = |path: &str| {
        include.iter().any(|pattern| match pattern.strip_suffix("/**") {
            Some(dir) => path.starts_with(&format!("{dir}/")),
            None => path == pattern,
        })
    };
    let mut embedded = Vec::new();
    let mut dirs = vec![std::path::PathBuf::from(format!("{}/src", common::DIR))];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            for macro_name in ["include_str!(\"", "include_bytes!(\""] {
                for (at, _) in source.match_indices(macro_name) {
                    let rest = &source[at + macro_name.len()..];
                    let relative = &rest[..rest.find('"').unwrap()];
                    let resolved = path.parent().unwrap().join(relative);
                    let resolved = resolved.canonicalize().unwrap();
                    let root = std::path::Path::new(common::DIR).canonicalize().unwrap();
                    embedded.push(resolved.strip_prefix(&root).unwrap().to_string_lossy().into_owned());
                }
            }
        }
    }
    assert!(embedded.iter().any(|path| path.starts_with("stubs/")), "{embedded:?}");
    for path in embedded {
        assert!(covered(&path), "{path} is embedded but not in Cargo.toml `include`");
    }
}

const TOKEN: &str = "01jfz3m5q8v2n4k6r9t0w1x2y3";

#[laravel::test(app = common::create)]
async fn f2_a_lost_attempt_whose_number_is_taken_does_not_stop_the_sweep(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let queue = queue::fake();
    let target = endpoint().await?;
    let past = laravel::now().timestamp() - 60.seconds();
    let stuck = create!(OutboundDelivery::factory() {
        endpoint: &target,
        status: OutboundStatus::Sending,
        attempts: 0_i64,
        series: 1_i64,
        claimed_until: Some(past),
        // A real token fills the `char(26)` column (PostgreSQL pads a shorter one).
        dispatch_token: Some(TOKEN.to_owned()),
    })
    .await?;
    // Attempt (1, 1) is already recorded: its worker raced the sweep.
    create!(OutboundAttempt::factory() { delivery: &stuck, series: 1_i64, number: 1_i64 }).await?;
    let due = create!(OutboundDelivery::factory() {
        endpoint: &target,
        status: OutboundStatus::Retrying,
        next_attempt_at: Some(past),
        dispatch_token: None::<String>,
    })
    .await?;
    let dispatched = webhooks().await?.outbound().dispatch_due().await?;
    assert_eq!(dispatched, 1);
    assert!(outbound(due.id).await?.dispatch_token.is_some());
    queue.assert_pushed_times::<webhooks_for_rust_laravel::DeliverWebhook>(1);
    // The conflicting row is left as it was: no half-written recovery.
    let left = outbound(stuck.id).await?;
    assert_eq!(left.status, OutboundStatus::Sending);
    assert_eq!(left.attempts, 0);
    assert_eq!(left.dispatch_token.as_deref(), Some(TOKEN));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn f3_a_stale_redelivery_is_refused(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let _queue = queue::fake();
    let target = endpoint().await?;
    let finished = create!(OutboundDelivery::factory() { endpoint: &target, status: OutboundStatus::Failed }).await?;
    let api = webhooks().await?;
    let again = api.outbound().redeliver(finished.clone()).await?;
    assert_eq!(again.series, finished.series + 1);
    // Its job recorded attempt 1 of the new series.
    let mut row = outbound(finished.id).await?;
    update!(row {
        attempts: 1_i64,
        status: OutboundStatus::Succeeded
    })
    .await?;
    assert!(matches!(
        api.outbound().redeliver(finished.clone()).await,
        Err(WebhooksError::DeliveryInProgress)
    ));
    let row = outbound(finished.id).await?;
    assert_eq!((row.series, row.attempts), (finished.series + 1, 1));
    assert_eq!(row.status, OutboundStatus::Succeeded);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn f4_a_stale_replay_is_refused(_app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    let (endpoint, _) = common::inbound(None).await?;
    let delivery = create!(InboundDelivery::factory() { endpoint: &endpoint }).await?;
    let api = webhooks().await?;
    api.inbound().replay(delivery.clone()).await?;
    let mut row = inbound(delivery.id).await?;
    update!(row {
        status: InboundStatus::Processed
    })
    .await?;
    let before = inbound(delivery.id).await?;
    assert!(matches!(
        api.inbound().replay(delivery).await,
        Err(WebhooksError::DeliveryInProgress)
    ));
    let after = inbound(before.id).await?;
    assert_eq!((after.runs, after.status), (before.runs, before.status));
    Ok(())
}

#[derive(Debug)]
struct LongType;

#[webhooks_for_rust_laravel::async_trait]
impl SignatureScheme for LongType {
    async fn verify(
        &self,
        request: &IncomingWebhook,
        secrets: &EndpointSecrets,
    ) -> Result<VerifiedWebhook, WebhooksError> {
        let mac = webhooks_for_rust_laravel::schemes::hex::decode(request.header("x-signature").unwrap_or_default())
            .unwrap_or_default();
        let slot = secrets
            .matches(&request.body, &mac, SecretEncoding::Raw)
            .ok_or(WebhooksError::rejected(RejectionReason::InvalidSignature))?;
        Ok(VerifiedWebhook::new(
            request.header("x-delivery-id").map(str::to_owned),
            None,
            Some("é".repeat(300)),
            false,
            slot,
        ))
    }
}

#[laravel::test(app = common::create)]
async fn f5_a_scheme_event_type_is_cut_to_the_column(app: Application) -> laravel::Result<()> {
    let _queue = queue::fake();
    schemes().extend("long-type", LongType)?;
    let created = webhooks()
        .await?
        .inbound()
        .create(
            CreateInboundEndpoint::new()
                .scheme("long-type")
                .options(InboundEndpointOptions::default()),
        )
        .await?;
    let sign = |message: &webhooks_for_rust_laravel::schemes::OutgoingWebhook, secrets: &EndpointSecrets| {
        let mac = secrets.sign(message.body.as_bytes(), SecretEncoding::Raw);
        webhooks_for_rust_laravel::schemes::SignatureHeaders {
            headers: vec![
                (
                    "X-Signature".to_owned(),
                    webhooks_for_rust_laravel::schemes::hex::encode(&mac[0]),
                ),
                ("X-Delivery-Id".to_owned(), message.id.clone()),
            ],
        }
    };
    send(&app, SignedWebhookRequest::new(&created.endpoint).sign_using(sign))
        .await?
        .assert_status(202);
    let stored = InboundDelivery::query().first().await?.unwrap();
    assert_eq!(stored.event_type.unwrap().chars().count(), 191);
    schemes().forget("long-type");
    Ok(())
}

fn create_signing_without_idempotency() -> Application {
    common::create_signing_with(&[("WEBHOOKS_INBOUND_ACCEPT_IDEMPOTENCY_HEADER", "false")])
}

/// An RFC 9421 endpoint whose id header the sender never sends: the nonce is the id.
async fn nonce_endpoint() -> laravel::Result<webhooks_for_rust_laravel::models::InboundEndpoint> {
    let created = webhooks()
        .await?
        .inbound()
        .create(
            CreateInboundEndpoint::new()
                .scheme("rfc9421")
                .options(InboundEndpointOptions {
                    scheme_options: Some(vec![("id_header".to_owned(), "x-delivery-id".to_owned())]),
                    ..InboundEndpointOptions::default()
                }),
        )
        .await?;
    sentinel()
        .await?
        .import_key(
            ImportKey::new("http", "partner", Algorithm::HmacSha256, PARTNER_SECRET)
                .owner(ModelRef::of(&created.endpoint)),
        )
        .await?;
    Ok(created.endpoint)
}

#[laravel::test(app = common::create_signing)]
async fn f6_a_blank_idempotency_key_falls_back_to_the_nonce(app: Application) -> laravel::Result<()> {
    if !common::sentinel_binds_endpoints() {
        return Ok(());
    }
    let _queue = queue::fake();
    let endpoint = nonce_endpoint().await?;
    send(
        &app,
        SignedWebhookRequest::new(&endpoint)
            .key_id("partner")
            .idempotency_key("  "),
    )
    .await?
    .assert_status(202);
    let stored = InboundDelivery::query().first().await?.unwrap();
    assert!(
        stored.idempotency_key.starts_with("nonce:"),
        "{}",
        stored.idempotency_key
    );
    Ok(())
}

#[laravel::test(app = create_signing_without_idempotency)]
async fn f6_an_ignored_idempotency_key_falls_back_to_the_nonce(app: Application) -> laravel::Result<()> {
    if !common::sentinel_binds_endpoints() {
        return Ok(());
    }
    let _queue = queue::fake();
    let endpoint = nonce_endpoint().await?;
    send(
        &app,
        SignedWebhookRequest::new(&endpoint)
            .key_id("partner")
            .idempotency_key("abc"),
    )
    .await?
    .assert_status(202);
    let stored = InboundDelivery::query().first().await?.unwrap();
    assert!(
        stored.idempotency_key.starts_with("nonce:"),
        "{}",
        stored.idempotency_key
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn f7_a_test_request_header_replaces_its_default_whatever_the_case(app: Application) -> laravel::Result<()> {
    let (endpoint, _) = common::inbound(None).await?;
    let data = SignedWebhookRequest::new(&endpoint)
        .with_header("content-type", "text/plain")
        .to_request()
        .await?;
    let types: Vec<&str> = data
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| value.as_str())
        .collect();
    assert_eq!(types, vec!["text/plain"]);
    send(
        &app,
        SignedWebhookRequest::new(&endpoint).with_header("content-type", "text/plain"),
    )
    .await?
    .assert_status(415);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn f8_a_header_value_the_http_layer_refuses_is_refused_on_save(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    for value in ["a\u{1}b", "a\u{7f}b", "a\u{1f}"] {
        let result = webhooks()
            .await?
            .outbound()
            .create(CreateOutboundEndpoint::new(common::EXAMPLE).header("X-A", value.to_owned()))
            .await;
        assert!(
            matches!(result, Err(WebhooksError::InvalidHeader { why: "value" })),
            "{value:?}: {result:?}"
        );
    }
    // A tab is a legal header byte.
    webhooks()
        .await?
        .outbound()
        .create(CreateOutboundEndpoint::new(common::EXAMPLE).header("X-A", "a\tb".to_owned()))
        .await?;
    Ok(())
}
