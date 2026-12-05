//! The data structs never show a secret, and inbound updates set and clear every option.

mod common;

use laravel::testing::prelude::*;
use webhooks_for_rust_laravel::data::{
    CreateInboundEndpoint, CreateOutboundEndpoint, InboundEndpointChanges, InboundEndpointOptions,
    OutboundEndpointChanges,
};
use webhooks_for_rust_laravel::handlers::handlers;
use webhooks_for_rust_laravel::{WebhooksError, webhooks};

#[laravel::test(app = common::create)]
async fn no_secret_reaches_debug_or_json(app: Application) -> laravel::Result<()> {
    common::example_dns(&app);
    let input = CreateInboundEndpoint::new().secret("whsec_c2VjcmV0LXNob3duLW5vd2hlcmUtYXQtYWxsLTEyMw==");
    assert!(!format!("{input:?}").contains("whsec_"));
    let outbound =
        CreateOutboundEndpoint::new("https://user:pass@hooks.example.com/in").header("X-Token", "tok-secret");
    let shown = format!("{outbound:?}");
    assert!(!shown.contains("pass") && !shown.contains("tok-secret"), "{shown}");
    let changes = OutboundEndpointChanges {
        url: Some("https://user:pass@hooks.example.com/in".to_owned()),
        headers: Some(vec![("X-Token".to_owned(), "tok-secret".to_owned())]),
        ..Default::default()
    };
    let shown = format!("{changes:?}");
    assert!(!shown.contains("pass") && !shown.contains("tok-secret"), "{shown}");

    let api = webhooks().await?;
    let mut created = api.inbound().create(CreateInboundEndpoint::new()).await?;
    for shown in [format!("{created:?}"), serde_json::to_string(&created).unwrap()] {
        assert!(!shown.contains(&created.secret), "{shown}");
    }
    let rotated = api.inbound().rotate_secret(&mut created.endpoint, None, None).await?;
    for shown in [format!("{rotated:?}"), serde_json::to_string(&rotated).unwrap()] {
        assert!(!shown.contains(&rotated.secret), "{shown}");
    }
    let created = api
        .outbound()
        .create(CreateOutboundEndpoint::new(common::EXAMPLE).events(["*"]))
        .await?;
    for shown in [format!("{created:?}"), serde_json::to_string(&created).unwrap()] {
        assert!(!shown.contains(&created.secret), "{shown}");
    }
    Ok(())
}

#[laravel::test(app = common::create)]
async fn inbound_updates_set_and_clear_every_option(app: Application) -> laravel::Result<()> {
    let _ = &app;
    handlers().register_fn("billing", |_| async { Ok(()) })?;
    let api = webhooks().await?;
    let created = api
        .inbound()
        .create(CreateInboundEndpoint::new().name("Billing").handler("billing"))
        .await?;
    let set = api
        .inbound()
        .update(
            created.endpoint,
            InboundEndpointChanges {
                name: Some("Payments".to_owned()),
                scheme: Some("default".to_owned()),
                options: Some(InboundEndpointOptions {
                    rate_limit_per_minute: Some(30),
                    max_payload_bytes: Some(1024),
                    content_types: Some(vec!["application/json".to_owned()]),
                    tolerance_seconds: Some(60),
                    scheme_options: Some(vec![("header".to_owned(), "x-sig".to_owned())]),
                }),
                ..Default::default()
            },
        )
        .await?;
    assert_eq!(set.name.as_deref(), Some("Payments"));
    assert_eq!(set.rate_limit_per_minute, Some(30));
    assert_eq!(set.max_payload_bytes, Some(1024));
    assert_eq!(set.tolerance_seconds, Some(60));
    assert!(set.allowed_content_types.is_some() && set.scheme_options.is_some());
    let clear = [
        "name",
        "handler",
        "rate_limit_per_minute",
        "max_payload_bytes",
        "allowed_content_types",
        "tolerance_seconds",
        "scheme_options",
    ];
    let cleared = api
        .inbound()
        .update(
            set.clone(),
            InboundEndpointChanges {
                clear: clear.iter().map(|field| (*field).to_owned()).collect(),
                ..Default::default()
            },
        )
        .await?;
    assert_eq!((cleared.name, cleared.handler), (None, None));
    assert_eq!(
        (
            cleared.rate_limit_per_minute,
            cleared.max_payload_bytes,
            cleared.tolerance_seconds
        ),
        (None, None, None)
    );
    assert!(cleared.allowed_content_types.is_none() && cleared.scheme_options.is_none());
    for (changes, expected) in [
        (
            InboundEndpointChanges {
                clear: vec!["url_key".to_owned()],
                ..Default::default()
            },
            "option",
        ),
        (
            InboundEndpointChanges {
                handler: Some("nobody".to_owned()),
                ..Default::default()
            },
            "handler",
        ),
        (
            InboundEndpointChanges {
                scheme: Some("nope".to_owned()),
                ..Default::default()
            },
            "scheme",
        ),
    ] {
        let result = api.inbound().update(set.clone(), changes).await;
        let matched = match expected {
            "option" => matches!(result, Err(WebhooksError::InvalidOption { .. })),
            "handler" => matches!(result, Err(WebhooksError::UnknownHandler { .. })),
            _ => matches!(result, Err(WebhooksError::UnknownScheme { .. })),
        };
        assert!(matched, "{expected}");
    }
    Ok(())
}

fn create_lenient() -> Application {
    common::configure_with(&[
        ("WEBHOOKS_OUTBOUND_VERIFY_ON_SAVE", "false"),
        ("WEBHOOKS_ALLOW_HTTP", "true"),
        ("WEBHOOKS_SSRF_ALLOWED_HOSTS", "hooks.example.com"),
    ])
    .create()
}

#[laravel::test(app = create_lenient)]
async fn saving_without_a_lookup_still_applies_every_rule(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let api = webhooks().await?;
    // No DNS on save: an unresolvable allowed host is stored.
    let created = api
        .outbound()
        .create(CreateOutboundEndpoint::new("http://hooks.example.com/in").events(["*"]))
        .await?;
    assert_eq!(created.endpoint.url_host, "hooks.example.com");
    for url in ["https://other.example.com/in", "https://127.0.0.1/in"] {
        let result = api
            .outbound()
            .create(CreateOutboundEndpoint::new(url).events(["*"]))
            .await;
        assert!(
            matches!(result, Err(WebhooksError::DestinationBlocked { .. })),
            "{url}: {result:?}"
        );
    }
    let long = format!("https://hooks.example.com/{}", "a".repeat(2050));
    let result = api
        .outbound()
        .create(CreateOutboundEndpoint::new(long).events(["*"]))
        .await;
    assert!(matches!(result, Err(WebhooksError::InvalidUrl)));
    Ok(())
}

fn create_unguarded() -> Application {
    common::configure_with(&[("WEBHOOKS_SSRF_GUARD", "false"), ("WEBHOOKS_ALLOW_HTTP", "false")]).create()
}

#[laravel::test(app = create_unguarded)]
async fn without_the_guard_only_the_scheme_is_checked(app: Application) -> laravel::Result<()> {
    let _ = &app;
    let api = webhooks().await?;
    let created = api
        .outbound()
        .create(CreateOutboundEndpoint::new("https://127.0.0.1/in").events(["*"]))
        .await?;
    assert_eq!(created.endpoint.url_host, "127.0.0.1");
    for url in ["http://hooks.example.com/in", "not a url"] {
        let result = api
            .outbound()
            .create(CreateOutboundEndpoint::new(url).events(["*"]))
            .await;
        assert!(matches!(result, Err(WebhooksError::InvalidUrl)), "{url}: {result:?}");
    }
    Ok(())
}
