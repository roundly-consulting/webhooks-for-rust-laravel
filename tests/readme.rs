//! The README's usage example, run as written.

mod common;

use laravel::queue;
use laravel::testing::prelude::*;
use serde_json::json;
use webhooks_for_rust_laravel::data::{CreateInboundEndpoint, CreateOutboundEndpoint};
use webhooks_for_rust_laravel::handlers::handlers;
use webhooks_for_rust_laravel::models::OutboundDelivery;
use webhooks_for_rust_laravel::{DeliverWebhook, HasWebhooks, webhooks};

#[laravel::test(app = common::create)]
async fn the_readme_example_works(app: Application) -> laravel::Result<()> {
    common::example_dns(&app);
    let queue = queue::fake();
    let team = common::team("Acme").await?;

    handlers().register_fn("billing", |webhook| async move {
        if webhook.event_type.as_deref() == Some("invoice.paid") {
            // …
        }
        Ok(())
    })?;

    let inbound = webhooks()
        .await?
        .for_owner(team.webhook_owner())
        .inbound()
        .create(CreateInboundEndpoint::new().handler("billing"))
        .await?;
    assert!(inbound.url.starts_with("http://localhost/webhooks/"));
    assert_eq!(inbound.url.len(), "http://localhost/webhooks/".len() + 32);
    assert!(inbound.secret.starts_with("whsec_"));

    let outbound = webhooks()
        .await?
        .for_owner(team.webhook_owner())
        .outbound()
        .create(CreateOutboundEndpoint::new("https://hooks.example.com/in").events(["invoice.*"]))
        .await?;
    assert!(outbound.secret.starts_with("whsec_"));

    webhooks()
        .await?
        .outbound()
        .send(&outbound.endpoint, "invoice.paid", json!({"invoice": 42}), None)
        .await?;
    assert_eq!(OutboundDelivery::query().count().await?, 1);
    queue.assert_pushed::<DeliverWebhook>();
    Ok(())
}

/// The README's imports are the ones the example needs: each `use` of this crate (and `json!`,
/// `Application`) is one this test makes too, and the host trait is implemented in the text.
#[test]
fn the_readme_names_what_its_example_uses() {
    let readme = std::fs::read_to_string(format!("{}/README.md", common::DIR)).unwrap();
    for needed in [
        "use laravel::Application;",
        "use serde_json::json;",
        "use webhooks_for_rust_laravel::{HasWebhooks, WebhooksServiceProvider, webhooks};",
        "impl HasWebhooks for Team {}",
    ] {
        assert!(readme.contains(needed), "README is missing `{needed}`");
    }
    let test = std::fs::read_to_string(format!("{}/tests/readme.rs", common::DIR)).unwrap();
    for line in readme
        .lines()
        .filter(|line| line.starts_with("use webhooks_for_rust_laravel::"))
    {
        let path = line.trim_start_matches("use ").trim_end_matches(';');
        for name in path
            .rsplit("::")
            .next()
            .unwrap()
            .trim_matches(['{', '}'])
            .split(", ")
            .filter(|name| *name != "WebhooksServiceProvider")
        {
            assert!(
                test.contains(name),
                "tests/readme.rs doesn't use `{name}` from the README"
            );
        }
    }
}
