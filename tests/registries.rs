//! The scheme and handler registries, and the scheme helpers custom schemes build on.

mod common;

use laravel::testing::prelude::*;
use webhooks_for_rust_laravel::WebhooksError;
use webhooks_for_rust_laravel::enums::{SecretEncoding, SecretSlot};
use webhooks_for_rust_laravel::handlers::handlers;
use webhooks_for_rust_laravel::schemes::{EndpointSecrets, VerifiedWebhook, hex, schemes};

#[laravel::test(app = common::create)]
#[allow(clippy::unused_async)] // The test harness wants an async fn.
async fn the_registries_name_validate_and_forget(app: Application) -> laravel::Result<()> {
    let _ = &app;
    assert!(schemes().has("default") && schemes().has("rfc9421"));
    assert!(schemes().names().contains(&"default".to_owned()));
    assert!(matches!(
        schemes().resolve("nope"),
        Err(WebhooksError::UnknownScheme { .. })
    ));
    assert!(matches!(
        schemes().extend("Bad Name", common::Unsigned(None)),
        Err(WebhooksError::UnknownScheme { .. })
    ));
    schemes().extend("registry-test", common::Unsigned(None))?;
    assert!(schemes().names().contains(&"registry-test".to_owned()));
    assert_eq!(schemes().secret_encoding("registry-test"), SecretEncoding::Raw);
    assert_eq!(schemes().secret_encoding("default"), SecretEncoding::StandardWebhooks);
    schemes().forget("registry-test");
    assert!(!schemes().has("registry-test"));

    assert!(matches!(
        handlers().register_fn("Bad Alias!", |_| async { Ok(()) }),
        Err(WebhooksError::UnknownHandler { .. })
    ));
    handlers().register_fn("registry-handler", |_| async { Ok(()) })?;
    assert!(handlers().has("registry-handler"));
    assert!(handlers().aliases().contains(&"registry-handler".to_owned()));
    assert!(handlers().resolve("registry-handler").is_ok());
    handlers().forget("registry-handler");
    assert!(matches!(
        handlers().resolve("registry-handler"),
        Err(WebhooksError::UnknownHandler { .. })
    ));
    Ok(())
}

#[laravel::test(app = common::create)]
async fn scheme_helpers_sign_match_and_commit(app: Application) -> laravel::Result<()> {
    let _ = &app;
    assert_eq!(hex::encode(&[0xde, 0xad]), "dead");
    assert_eq!(hex::decode("dead"), Some(vec![0xde, 0xad]));
    assert_eq!(hex::decode("zz"), None);
    let secrets = EndpointSecrets::new(vec!["current-secret".to_owned(), "previous-secret".to_owned()]);
    let macs = secrets.sign(b"body", SecretEncoding::Raw);
    assert_eq!(macs.len(), 2);
    assert_eq!(
        secrets.matches(b"body", &macs[1], SecretEncoding::Raw),
        Some(SecretSlot::Previous)
    );
    assert_eq!(
        secrets.matches(b"body", &macs[0], SecretEncoding::Raw),
        Some(SecretSlot::Current)
    );
    assert_eq!(secrets.matches(b"other", &macs[0], SecretEncoding::Raw), None);
    assert!(!format!("{secrets:?}").contains("current-secret"));
    let verified = VerifiedWebhook::new(Some("id".to_owned()), None, None, true, SecretSlot::Current);
    assert!(format!("{verified:?}").contains("commit: false"));
    let committed = verified.committed().await?;
    assert_eq!(committed.delivery_id.as_deref(), Some("id"));
    Ok(())
}
