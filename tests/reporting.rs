//! A server-side failure is reported, as the PHP twin's `report()` calls are: the provider never
//! silences the package's 500-class errors.

mod common;

use std::sync::Arc;

use laravel::testing::prelude::*;
use serde_json::Value;
use webhooks_for_rust_laravel::models::InboundDelivery;
use webhooks_for_rust_laravel::sanitizer::{PayloadSanitizer, SanitizeContext};
use webhooks_for_rust_laravel::testing::SignedWebhookRequest;
use webhooks_for_rust_laravel::{WebhooksError, async_trait};

async fn unavailable() -> laravel::Result<&'static str> {
    Err(WebhooksError::SigningUnavailable.into())
}

fn create_routed() -> Application {
    common::configure()
        .with_routing(|routing, _| {
            routing.web(|route| {
                route.post("/fails", unavailable);
            });
        })
        .create()
}

#[laravel::test(app = create_routed)]
async fn a_500_class_package_error_is_reported(app: Application) -> laravel::Result<()> {
    app.post("/fails")
        .await
        .assert_status(500)
        .assert_reported::<WebhooksError>();
    Ok(())
}

struct Broken;

#[async_trait]
impl PayloadSanitizer for Broken {
    async fn sanitize(&self, _payload: Value, _context: &SanitizeContext) -> laravel::Result<Value> {
        Err(std::io::Error::other("broken").into())
    }
}

#[laravel::test(app = common::create)]
async fn a_failing_sanitizer_stores_nothing_and_is_reported(app: Application) -> laravel::Result<()> {
    app.swap_as(Arc::new(Broken) as Arc<dyn PayloadSanitizer>);
    let (endpoint, _) = common::inbound(None).await?;
    let data = SignedWebhookRequest::new(&endpoint).to_request().await?;
    let mut call = app.post(data.path());
    for (name, value) in &data.headers {
        call = call.header(name.as_str(), value.as_str());
    }
    let response = call.body(data.body).await;
    response.assert_status(500).assert_json_path("code", "sanitizer_failed");
    response.assert_reported::<std::io::Error>();
    assert_eq!(InboundDelivery::query().count().await?, 0);
    Ok(())
}
