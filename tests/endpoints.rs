//! Endpoints: secrets, rotation, headers, options, owners and deletion, as the PHP twin's
//! `EndpointsTest` and `DeletedEndpointsTest`.

mod common;

use common::{EXAMPLE, example_dns};
use laravel::model::create;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use webhooks_for_rust_laravel::data::{
    CreateInboundEndpoint, CreateOutboundEndpoint, InboundEndpointChanges, InboundEndpointOptions,
    OutboundEndpointChanges, OutboundEndpointOptions, PruneOptions,
};
use webhooks_for_rust_laravel::enums::{Direction, DisableReason};
use webhooks_for_rust_laravel::events::EndpointSecretRotated;
use webhooks_for_rust_laravel::models::{InboundDelivery, InboundEndpoint, OutboundDelivery, OutboundEndpoint};
use webhooks_for_rust_laravel::{HasWebhooks, WebhooksError, webhooks};

fn base64_len(secret: &str) -> usize {
    crypto_for_rust_laravel::codec::base64::decode(secret).map_or(0, |bytes| bytes.len())
}

#[laravel::test(app = common::create)]
async fn generated_secrets_are_32_random_bytes_in_whsec_form(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let api = webhooks().await?;
    let mut secrets = Vec::new();
    for _ in 0..5 {
        secrets.push(api.inbound().create(CreateInboundEndpoint::new()).await?.secret);
    }
    for secret in &secrets {
        assert!(secret.starts_with("whsec_") && secret.len() == 50, "{secret}");
        assert_eq!(base64_len(&secret[6..]), 32);
    }
    secrets.sort();
    secrets.dedup();
    assert_eq!(secrets.len(), 5);
    let outbound = api
        .outbound()
        .create(CreateOutboundEndpoint::new(EXAMPLE).events(["*"]))
        .await?;
    assert_eq!(outbound.secret.len(), 50);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn secrets_never_leave_the_created_values(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let api = webhooks().await?;
    let created = api.inbound().create(CreateInboundEndpoint::new()).await?;
    let mut outbound = api
        .outbound()
        .create(
            CreateOutboundEndpoint::new("https://hooks.example.com/in/tok3n")
                .events(["*"])
                .header("X-Key", "header-secret"),
        )
        .await?;
    let rotated = api.outbound().rotate_secret(&mut outbound.endpoint, None).await?;
    let rendered = format!(
        "{created:?}{outbound:?}{rotated:?}{:?}{:?}",
        created.endpoint, outbound.endpoint
    );
    for leak in [
        created.secret.as_str(),
        outbound.secret.as_str(),
        rotated.secret.as_str(),
        "header-secret",
        "tok3n",
    ] {
        assert!(!rendered.contains(leak), "{leak} in {rendered}");
    }
    Ok(())
}

#[laravel::test(app = common::create)]
async fn rotation_keeps_a_previous_secret_for_its_grace(app: Application) -> laravel::Result<()> {
    app.travel_to(common::now());
    let events = laravel::event::fake();
    let api = webhooks().await?;
    let (mut endpoint, _) = common::inbound(None).await?;
    let too_long = api
        .inbound()
        .rotate_secret(
            &mut endpoint,
            Some(Timestamp::from_second(common::NOW + 8 * 86_400).unwrap()),
            None,
        )
        .await;
    assert!(matches!(
        too_long,
        Err(WebhooksError::GraceTooLong { seconds: 604_800 })
    ));
    let past = api
        .inbound()
        .rotate_secret(
            &mut endpoint,
            Some(Timestamp::from_second(common::NOW - 60).unwrap()),
            None,
        )
        .await;
    assert!(matches!(past, Err(WebhooksError::GraceInThePast)));

    let first = api.inbound().rotate_secret(&mut endpoint, None, None).await?;
    let mut stale = InboundEndpoint::query()
        .filter(InboundEndpoint::id.eq(endpoint.id))
        .first()
        .await?
        .unwrap();
    let second = api.inbound().rotate_secret(&mut endpoint, None, None).await?;
    let reloaded = InboundEndpoint::query()
        .filter(InboundEndpoint::id.eq(endpoint.id))
        .first()
        .await?
        .unwrap();
    assert_eq!(
        reloaded.active_secrets(),
        vec![second.secret.clone(), first.secret.clone()]
    );
    assert_eq!(
        second.grace_ends_at,
        Timestamp::from_second(common::NOW + 86_400).unwrap()
    );
    events.assert_dispatched_where::<EndpointSecretRotated>(|event| event.direction == Direction::Inbound);

    // A rotation from a stale copy still keeps the latest secret as the previous one.
    let third = api.inbound().rotate_secret(&mut stale, None, None).await?;
    let reloaded = InboundEndpoint::query()
        .filter(InboundEndpoint::id.eq(endpoint.id))
        .first()
        .await?
        .unwrap();
    assert_eq!(reloaded.active_secrets(), vec![third.secret, second.secret]);

    // A grace of now: no overlap.
    api.inbound()
        .rotate_secret(&mut endpoint, Some(common::now()), None)
        .await?;
    let reloaded = InboundEndpoint::query()
        .filter(InboundEndpoint::id.eq(endpoint.id))
        .first()
        .await?
        .unwrap();
    assert!(reloaded.previous_secret.is_none());
    assert_eq!(reloaded.active_secrets().len(), 1);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn imports_the_senders_new_secret_on_rotation(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let api = webhooks().await?;
    let mut endpoint = api
        .inbound()
        .create(CreateInboundEndpoint::new().secret("old-github-secret"))
        .await?
        .endpoint;
    let rotated = api
        .inbound()
        .rotate_secret(&mut endpoint, None, Some("new-github-secret"))
        .await?;
    assert_eq!(rotated.secret, "new-github-secret");
    let reloaded = InboundEndpoint::query()
        .filter(InboundEndpoint::id.eq(endpoint.id))
        .first()
        .await?
        .unwrap();
    assert_eq!(
        reloaded.active_secrets(),
        vec!["new-github-secret".to_owned(), "old-github-secret".to_owned()]
    );
    Ok(())
}

#[laravel::test(app = common::create)]
async fn reserved_and_malformed_headers_are_refused(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let api = webhooks().await?;
    let refused = |headers: Vec<(String, String)>| {
        let mut input = CreateOutboundEndpoint::new(EXAMPLE).events(["*"]);
        input.headers = headers;
        input
    };
    for name in [
        "Host",
        "Authorization",
        "Content-Length",
        "Content-Type",
        "Transfer-Encoding",
        "Connection",
        "Cookie",
        "Webhook-Id",
        "Webhook-Signature",
        "Signature-Input",
        "Content-Digest",
        "Proxy-Authorization",
    ] {
        let result = api
            .outbound()
            .create(refused(vec![(name.to_owned(), "x".to_owned())]))
            .await;
        assert!(matches!(result, Err(WebhooksError::InvalidHeader { .. })), "{name}");
    }
    let many: Vec<(String, String)> = (1..=21).map(|index| (format!("x-h{index}"), "v".to_owned())).collect();
    for headers in [
        vec![("X-A".to_owned(), "a\r\nX-Injected: 1".to_owned())],
        vec![("X-A".to_owned(), "a\0b".to_owned())],
        vec![("X A".to_owned(), "b".to_owned())],
        vec![("0".to_owned(), "b".to_owned())],
        many,
        vec![("X-Big".to_owned(), "v".repeat(8200))],
    ] {
        let result = api.outbound().create(refused(headers.clone())).await;
        assert!(
            matches!(result, Err(WebhooksError::InvalidHeader { .. })),
            "{:?}",
            headers.first()
        );
    }
    Ok(())
}

fn create_overriding() -> Application {
    common::configure_with(&[("WEBHOOKS_OUTBOUND_ALLOWED_HEADER_OVERRIDES", "authorization")]).create()
}

#[laravel::test(app = create_overriding)]
async fn authorization_is_allowed_only_when_listed(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let api = webhooks().await?;
    let endpoint = api
        .outbound()
        .create(
            CreateOutboundEndpoint::new(EXAMPLE)
                .events(["*"])
                .header("Authorization", "Bearer t"),
        )
        .await?
        .endpoint;
    assert_eq!(
        endpoint.custom_headers(),
        vec![("authorization".to_owned(), "Bearer t".to_owned())]
    );
    let host = api
        .outbound()
        .create(
            CreateOutboundEndpoint::new(EXAMPLE)
                .events(["*"])
                .header("Host", "evil"),
        )
        .await;
    assert!(matches!(host, Err(WebhooksError::InvalidHeader { .. })));
    Ok(())
}

#[laravel::test(app = common::create)]
#[allow(clippy::too_many_lines)] // One refusal list, as the PHP twin's test.
async fn validates_endpoint_options_and_changes(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let api = webhooks().await?;
    let (inbound, _) = common::inbound(None).await?;
    let outbound = api
        .outbound()
        .create(CreateOutboundEndpoint::new(EXAMPLE).events(["*"]))
        .await?
        .endpoint;
    let long = "n".repeat(192);
    let options = |options: InboundEndpointOptions| CreateInboundEndpoint::new().options(options);
    let inbound_refusals = [
        CreateInboundEndpoint::new().name(long.clone()),
        options(InboundEndpointOptions {
            rate_limit_per_minute: Some(0),
            ..Default::default()
        }),
        options(InboundEndpointOptions {
            max_payload_bytes: Some(2_000_000),
            ..Default::default()
        }),
        options(InboundEndpointOptions {
            content_types: Some(vec!["not a type".to_owned()]),
            ..Default::default()
        }),
        options(InboundEndpointOptions {
            content_types: Some(vec![]),
            ..Default::default()
        }),
        options(InboundEndpointOptions {
            tolerance_seconds: Some(4000),
            ..Default::default()
        }),
        options(InboundEndpointOptions {
            scheme_options: Some(vec![("Bad Key".to_owned(), "x".to_owned())]),
            ..Default::default()
        }),
    ];
    for input in inbound_refusals {
        let result = api.inbound().create(input.clone()).await;
        assert!(
            matches!(result, Err(WebhooksError::InvalidOption { .. })),
            "{input:?}: {result:?}"
        );
    }
    let changes = [
        InboundEndpointChanges {
            clear: vec!["secret".to_owned()],
            ..Default::default()
        },
        InboundEndpointChanges {
            name: Some(long.clone()),
            ..Default::default()
        },
    ];
    for change in changes {
        let result = api.inbound().update(inbound.clone(), change.clone()).await;
        assert!(
            matches!(result, Err(WebhooksError::InvalidOption { .. })),
            "{change:?}: {result:?}"
        );
    }
    let outbound_refusals = [
        CreateOutboundEndpoint::new(EXAMPLE).events(["*"]).name(long.clone()),
        CreateOutboundEndpoint::new(EXAMPLE)
            .events(["*"])
            .options(OutboundEndpointOptions {
                rate_limit_per_minute: Some(0),
                ..Default::default()
            }),
        CreateOutboundEndpoint::new(EXAMPLE)
            .events(["*"])
            .options(OutboundEndpointOptions {
                description: Some("d".repeat(1001)),
                ..Default::default()
            }),
    ];
    for input in outbound_refusals {
        let result = api.outbound().create(input.clone()).await;
        assert!(
            matches!(result, Err(WebhooksError::InvalidOption { .. })),
            "{input:?}: {result:?}"
        );
    }
    for change in [
        OutboundEndpointChanges {
            clear: vec!["url".to_owned()],
            ..Default::default()
        },
        OutboundEndpointChanges {
            name: Some(long.clone()),
            ..Default::default()
        },
    ] {
        let result = api.outbound().update(outbound.clone(), change.clone()).await;
        assert!(
            matches!(result, Err(WebhooksError::InvalidOption { .. })),
            "{change:?}: {result:?}"
        );
    }
    let handler = api
        .inbound()
        .update(
            inbound.clone(),
            InboundEndpointChanges {
                handler: Some("nope".to_owned()),
                ..Default::default()
            },
        )
        .await;
    assert!(matches!(handler, Err(WebhooksError::UnknownHandler { .. })));
    let scheme = api
        .inbound()
        .update(
            inbound.clone(),
            InboundEndpointChanges {
                scheme: Some("nope".to_owned()),
                ..Default::default()
            },
        )
        .await;
    assert!(matches!(scheme, Err(WebhooksError::UnknownScheme { .. })));
    let scheme = api
        .outbound()
        .update(
            outbound.clone(),
            OutboundEndpointChanges {
                scheme: Some("nope".to_owned()),
                ..Default::default()
            },
        )
        .await;
    assert!(matches!(scheme, Err(WebhooksError::UnknownScheme { .. })));
    let scheme = api
        .outbound()
        .create(CreateOutboundEndpoint::new(EXAMPLE).events(["*"]).scheme("nope"))
        .await;
    assert!(matches!(scheme, Err(WebhooksError::UnknownScheme { .. })));
    let events = api
        .outbound()
        .create(CreateOutboundEndpoint::new(EXAMPLE).events(["Bad Type!"]))
        .await;
    assert!(events.is_err());

    webhooks_for_rust_laravel::handlers::handlers().register_fn("endpoints-billing", |_| async { Ok(()) })?;
    let updated = api
        .inbound()
        .update(
            inbound,
            InboundEndpointChanges {
                handler: Some("endpoints-billing".to_owned()),
                scheme: Some("rfc9421".to_owned()),
                options: Some(InboundEndpointOptions {
                    rate_limit_per_minute: Some(9),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await?;
    assert_eq!(updated.handler.as_deref(), Some("endpoints-billing"));
    assert_eq!(updated.signature_scheme, "rfc9421");
    assert_eq!(updated.rate_limit_per_minute, Some(9));
    let updated = api
        .outbound()
        .update(
            outbound,
            OutboundEndpointChanges {
                headers: Some(vec![]),
                scheme: Some("default".to_owned()),
                url: Some("https://hooks.example.com/other".to_owned()),
                events: Some(vec!["invoice.*".to_owned()]),
                options: Some(OutboundEndpointOptions {
                    rate_limit_per_minute: Some(7),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await?;
    assert!(updated.headers.is_none());
    assert_eq!(updated.rate_limit_per_minute, Some(7));
    assert!(updated.subscribes_to("invoice.paid") && !updated.subscribes_to("customer.created"));
    webhooks_for_rust_laravel::handlers::handlers().forget("endpoints-billing");
    Ok(())
}

#[laravel::test(app = common::create)]
async fn endpoints_are_enabled_disabled_and_scoped_to_their_owner(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let api = webhooks().await?;
    let acme = common::team("Acme").await?;
    let other = common::team("Other").await?;
    let scoped = api.for_owner(acme.webhook_owner());
    let inbound = scoped.inbound().create(CreateInboundEndpoint::new()).await?.endpoint;
    let outbound = scoped
        .outbound()
        .create(CreateOutboundEndpoint::new(EXAMPLE).events(["*"]))
        .await?
        .endpoint;
    assert_eq!(acme.inbound_webhook_endpoints()?.count().await?, 1);
    assert_eq!(acme.outbound_webhook_endpoints()?.count().await?, 1);
    assert_eq!(other.outbound_webhook_endpoints()?.count().await?, 0);
    assert_eq!(scoped.inbound().endpoints().await?.len(), 1);
    assert_eq!(scoped.outbound().find(outbound.id).await?.id, outbound.id);
    let foreign = api.for_owner(other.webhook_owner());
    assert!(matches!(
        foreign.outbound().find(outbound.id).await,
        Err(WebhooksError::EndpointNotFound)
    ));
    assert!(matches!(
        foreign.inbound().find(inbound.id).await,
        Err(WebhooksError::EndpointNotFound)
    ));

    let disabled = api.outbound().disable(outbound).await?;
    assert!(!disabled.enabled);
    assert_eq!(disabled.disabled_reason, Some(DisableReason::Manual));
    let enabled = api.outbound().enable(disabled).await?;
    assert!(enabled.enabled && enabled.consecutive_failures == 0);
    let disabled = api.inbound().disable(inbound).await?;
    assert!(!disabled.enabled);
    assert!(api.inbound().enable(disabled).await?.enabled);
    Ok(())
}

#[laravel::test(app = common::create)]
async fn deleting_an_endpoint_clears_its_secrets(app: Application) -> laravel::Result<()> {
    example_dns(&app);
    let api = webhooks().await?;
    let (mut inbound, _) = common::inbound(None).await?;
    api.inbound().rotate_secret(&mut inbound, None, None).await?;
    let mut outbound = api
        .outbound()
        .create(
            CreateOutboundEndpoint::new("https://hooks.example.com/in?token=abc")
                .events(["*"])
                .header("X-Tenant", "acme"),
        )
        .await?
        .endpoint;
    api.outbound().rotate_secret(&mut outbound, None).await?;
    api.inbound().delete(inbound.clone()).await?;
    api.outbound().delete(outbound.clone()).await?;
    let inbound = InboundEndpoint::query()
        .filter(InboundEndpoint::id.eq(inbound.id))
        .first()
        .await?
        .unwrap();
    let outbound = OutboundEndpoint::query()
        .filter(OutboundEndpoint::id.eq(outbound.id))
        .first()
        .await?
        .unwrap();
    assert!(inbound.deleted_at.is_some() && inbound.secret.is_none() && inbound.previous_secret.is_none());
    assert!(inbound.previous_secret_expires_at.is_none());
    assert!(outbound.deleted_at.is_some() && outbound.secret.as_str().is_empty() && outbound.previous_secret.is_none());
    assert!(outbound.url.as_str().is_empty() && outbound.headers.is_none());
    assert_eq!(outbound.url_host, "hooks.example.com");
    assert!(matches!(
        api.inbound().find(inbound.id).await,
        Err(WebhooksError::EndpointNotFound)
    ));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn prune_force_deletes_trashed_endpoints_nothing_references(app: Application) -> laravel::Result<()> {
    app.travel_to(common::now());
    example_dns(&app);
    let api = webhooks().await?;
    let (old, _) = common::inbound(None).await?;
    let (recent, _) = common::inbound(None).await?;
    let (kept, _) = common::inbound(None).await?;
    create!(InboundDelivery::factory() { endpoint: &kept }).await?;
    let outbound = api
        .outbound()
        .create(CreateOutboundEndpoint::new(EXAMPLE).events(["*"]))
        .await?
        .endpoint;
    let referenced = api
        .outbound()
        .create(CreateOutboundEndpoint::new(EXAMPLE).events(["*"]))
        .await?
        .endpoint;
    create!(OutboundDelivery::factory() { endpoint: &referenced }).await?;
    api.inbound().delete(old).await?;
    api.inbound().delete(kept).await?;
    api.outbound().delete(outbound).await?;
    api.outbound().delete(referenced).await?;
    app.travel(91.days());
    api.inbound().delete(recent.clone()).await?;
    let dry = api
        .prune(PruneOptions {
            dry_run: true,
            now: None,
        })
        .await?;
    assert_eq!(dry.endpoints, 2);
    assert_eq!(InboundEndpoint::query().count().await?, 3);
    let result = api.prune(PruneOptions::default()).await?;
    assert!(result.endpoints >= 2, "{result:?}");
    let left: Vec<i64> = InboundEndpoint::query()
        .get()
        .await?
        .into_iter()
        .map(|endpoint| endpoint.id)
        .collect();
    assert!(left.contains(&recent.id));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn a_delivery_of_a_deleted_endpoint_fails_instead_of_staying_queued(app: Application) -> laravel::Result<()> {
    use laravel::testing::RunsJobs;
    let _queue = laravel::queue::fake();
    let (endpoint, _) = common::inbound(None).await?;
    common::send(
        &app,
        webhooks_for_rust_laravel::testing::SignedWebhookRequest::new(&endpoint),
    )
    .await?
    .assert_status(202);
    let delivery = InboundDelivery::query().first().await?.unwrap();
    webhooks().await?.inbound().delete(endpoint).await?;
    app.job(webhooks_for_rust_laravel::ProcessInboundDelivery {
        delivery_id: delivery.id,
        run: 1,
        replay: false,
    })
    .await;
    let delivery = InboundDelivery::query().first().await?.unwrap();
    assert_eq!(delivery.status, webhooks_for_rust_laravel::enums::InboundStatus::Failed);
    assert_eq!(delivery.last_error_code.as_deref(), Some("endpoint_deleted"));
    assert!(delivery.failed_at.is_some());
    Ok(())
}
