//! Owners keyed by UUID or ULID (`WEBHOOKS_KEY_TYPE`, the `uuid-keys` / `ulid-keys` features) and
//! the package's own keys as UUIDs or ULIDs (`WEBHOOKS_PRIMARY_KEY_TYPE`, `uuid-ids` / `ulid-ids`):
//! `cargo test --features sqlite,uuid-keys,uuid-ids --test string_keys`. The rest of the suite runs
//! on these builds too (its `Team` is keyed by `OwnerKey`); these pin what only they can show.

#![cfg(any(
    feature = "uuid-keys",
    feature = "ulid-keys",
    feature = "uuid-ids",
    feature = "ulid-ids"
))]

mod common;

use laravel::queue;
use laravel::testing::prelude::*;
use package_toolkit_for_rust_laravel::reference::{ModelRef, RefKey};
use sentinel_for_rust_laravel::data::keys::ImportKey;
use sentinel_for_rust_laravel::enums::Algorithm;
use sentinel_for_rust_laravel::sentinel;
use webhooks_for_rust_laravel::data::{CreateInboundEndpoint, CreateOutboundEndpoint};
use webhooks_for_rust_laravel::models::{OutboundDelivery, OutboundEndpoint};
use webhooks_for_rust_laravel::{
    HasWebhooks, WebhookId, WebhooksError, owner_key_type, parse_webhook_id, primary_key_type, webhooks,
};

/// `id` in the other case: a lower-case ULID (what PHP's `HasUlids` stores) or an upper-case UUID.
fn other_case(id: &str) -> String {
    if id.len() == 26 {
        id.to_lowercase()
    } else {
        id.to_uppercase()
    }
}

/// A key of a type this build doesn't store for owners.
fn foreign_owner_key() -> RefKey {
    if owner_key_type() == "bigint" {
        RefKey::String("0193b6a2-6f1e-7c3a-9d2b-4c5e6f708192".into())
    } else {
        RefKey::Int(5)
    }
}

#[laravel::test(app = common::create)]
async fn endpoints_and_deliveries_carry_the_builds_key_types(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let _queue = queue::fake();
    let team = common::team("Acme").await?;
    let api = webhooks().await?;
    let scoped = api.for_owner(team.webhook_owner());
    let inbound = scoped
        .inbound()
        .create(CreateInboundEndpoint::new().name("Billing"))
        .await?;
    let outbound = scoped
        .outbound()
        .create(CreateOutboundEndpoint::new("http://local.test/hook").events(["*"]))
        .await?;
    assert_eq!(inbound.endpoint.owner(), Some(team.webhook_owner()));
    assert_eq!(outbound.endpoint.owner_id, Some(team.id));

    // Ids round-trip through their text, the way a route or a command names them.
    let text = outbound.endpoint.id.to_string();
    assert_eq!(parse_webhook_id(&text), Some(outbound.endpoint.id));
    assert_eq!(text.len() == 26, primary_key_type() == "ulid");
    assert_eq!(text.len() == 36, primary_key_type() == "uuid");
    assert_eq!(
        scoped.outbound().find(outbound.endpoint.id).await?.id,
        outbound.endpoint.id
    );

    let first = scoped
        .outbound()
        .send(&outbound.endpoint, "invoice.paid", serde_json::json!({}), None)
        .await?;
    let second = scoped
        .outbound()
        .send(&outbound.endpoint, "invoice.paid", serde_json::json!({}), None)
        .await?;
    assert_ne!(first.id, second.id);
    assert_eq!(first.endpoint_id, outbound.endpoint.id);
    let attempted = common::attempt(&app, first.id).await?;
    assert_eq!(scoped.outbound().attempts(&attempted).await?.len(), 1);
    let listed: Vec<WebhookId> = OutboundDelivery::query()
        .order_by(OutboundDelivery::id)
        .pluck(OutboundDelivery::id)
        .await?;
    assert_eq!(listed.len(), 2);

    // A ULID owner reads in lower case too (PHP's spelling) and names the same owner; another
    // spelling of a UUID names none.
    let respelled = ModelRef::new("Team", other_case(&team.webhook_owner().id.to_string()));
    let found = api.for_owner(respelled).outbound().endpoints().await;
    if owner_key_type() == "ulid" {
        assert_eq!(found?.len(), 1);
    } else if owner_key_type() == "uuid" {
        assert!(matches!(found, Err(WebhooksError::KeyTypeMismatch { .. })), "{found:?}");
    }
    Ok(())
}

#[laravel::test(app = common::create)]
async fn an_owner_key_the_build_does_not_store_is_refused(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let api = webhooks().await?;
    let stranger = ModelRef::new("Team", foreign_owner_key());
    let refused = api
        .for_owner(stranger.clone())
        .inbound()
        .create(CreateInboundEndpoint::new())
        .await;
    match refused {
        Err(WebhooksError::KeyTypeMismatch { owner, key_type }) => {
            assert_eq!(owner, "Team");
            assert_eq!(key_type, owner_key_type());
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(
        api.for_owner(stranger).outbound().endpoints().await,
        Err(WebhooksError::KeyTypeMismatch { .. })
    ));
    assert_eq!(OutboundEndpoint::query().count().await?, 0);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn commands_name_endpoints_and_owners_by_their_text(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let team = common::team("Acme").await?;
    let created = webhooks()
        .await?
        .for_owner(team.webhook_owner())
        .inbound()
        .create(CreateInboundEndpoint::new().name("Billing"))
        .await?;
    app.command(&format!("webhooks:endpoints --owner=Team:{}", team.id))
        .await
        .assert_successful()
        .assert_output_contains("Billing")
        .assert_output_contains(&created.endpoint.id.to_string());
    app.command(&format!("webhooks:rotate-secret inbound {}", created.endpoint.id))
        .await
        .assert_successful();
    // An id of another type names no endpoint, and never panics.
    app.command("webhooks:rotate-secret inbound 05").await.assert_failed();
    app.command(&format!("webhooks:endpoints --owner=Team:{}", foreign_owner_key()))
        .await
        .assert_exit_code(2);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn an_rfc9421_key_binds_an_endpoint_only_when_sentinel_keys_its_owners_alike(
    app: Application,
) -> laravel::Result<()> {
    let _ = &app;
    let created = webhooks()
        .await?
        .inbound()
        .create(CreateInboundEndpoint::new().scheme("rfc9421"))
        .await?;
    let imported = sentinel()
        .await?
        .import_key(
            ImportKey::new("http", "partner", Algorithm::HmacSha256, common::PARTNER_SECRET)
                .owner(ModelRef::of(&created.endpoint)),
        )
        .await;
    // Sentinel's `*-actor-keys` feature types the key owners; a mismatch is sentinel's error.
    assert_eq!(imported.is_ok(), common::sentinel_binds_endpoints(), "{imported:?}");
    Ok(())
}

#[test]
fn a_key_type_other_than_the_build_stores_stops_the_boot() {
    let other = |stored: &str| if stored == "bigint" { "uuid" } else { "bigint" };
    for (key, value) in [
        ("WEBHOOKS_KEY_TYPE", other(owner_key_type()).to_owned()),
        ("WEBHOOKS_PRIMARY_KEY_TYPE", other(primary_key_type()).to_owned()),
        // PHP's spellings of the build's own types boot.
        ("WEBHOOKS_KEY_TYPE", format!(" {} ", owner_key_type().to_uppercase())),
        ("WEBHOOKS_PRIMARY_KEY_TYPE", primary_key_type().to_uppercase()),
    ] {
        let should_boot = value.trim().eq_ignore_ascii_case(if key == "WEBHOOKS_KEY_TYPE" {
            owner_key_type()
        } else {
            primary_key_type()
        });
        let booted = std::panic::catch_unwind(|| {
            let app = common::configure_with(&[(key, &value)]).create();
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
            runtime.map(|runtime| runtime.block_on(app.boot()))
        });
        let error = match booted {
            Ok(Ok(Ok(()))) => None,
            Ok(Ok(Err(error))) => Some(error.to_string()),
            _ => Some("panicked".to_owned()),
        };
        if should_boot {
            assert_eq!(error, None, "{key}={value}");
        } else {
            let error = error.unwrap_or_default();
            assert!(
                error.contains(key) && error.contains("feature"),
                "{key}={value}: {error}"
            );
        }
    }
}

/// Q28: ULID owner keys and the package's own ULID keys are bound and stored lower case, as PHP's
/// `HasUlids` writes them, so rows the PHP twin wrote match on PostgreSQL and SQLite.
#[cfg(all(feature = "ulid-keys", feature = "ulid-ids"))]
#[laravel::test(app = common::create)]
async fn ulid_keys_are_stored_lower_case(app: Application) -> laravel::Result<()> {
    common::local_fake(&app);
    let _queue = queue::fake();
    let team = common::team("Acme").await?;
    let upper = ModelRef::new("Team", team.id.to_string().to_uppercase());
    let outbound = webhooks()
        .await?
        .for_owner(upper)
        .outbound()
        .create(CreateOutboundEndpoint::new("http://local.test/hook").events(["*"]))
        .await?;
    let delivery = webhooks()
        .await?
        .outbound()
        .send(&outbound.endpoint, "invoice.paid", serde_json::json!({}), None)
        .await?;

    let column = |table: &'static str, column: &'static str| async move {
        laravel::db::table(table).select([column]).pluck::<String>(column).await
    };
    let lower = |id: String| vec![id.to_lowercase()];
    assert_eq!(column("teams", "id").await?, lower(team.id.to_string()));
    assert_eq!(
        column("webhook_outbound_endpoints", "owner_id").await?,
        lower(team.id.to_string())
    );
    assert_eq!(
        column("webhook_outbound_endpoints", "id").await?,
        lower(outbound.endpoint.id.to_string())
    );
    assert_eq!(
        column("webhook_outbound_deliveries", "endpoint_id").await?,
        lower(outbound.endpoint.id.to_string())
    );
    assert_eq!(
        column("webhook_outbound_deliveries", "id").await?,
        lower(delivery.id.to_string())
    );
    assert_eq!(delivery.id.to_string(), delivery.id.to_string().to_lowercase());
    Ok(())
}
