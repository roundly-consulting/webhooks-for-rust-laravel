//! Boot checks: the providers the crate needs, and invalid settings, stop the application.

mod common;

use http_client_rate_limits_for_rust_laravel::HttpClientRateLimitsServiceProvider;
use safe_fetch_for_rust_laravel::SafeFetchServiceProvider;
use sentinel_for_rust_laravel::SentinelServiceProvider;
use webhooks_for_rust_laravel::WebhooksServiceProvider;

fn boots(sentinel: bool, rate_limits: bool, safe_fetch: bool, envs: &[(&str, &str)]) -> bool {
    let mut all = common::database();
    all.push(("APP_KEY".to_owned(), common::APP_KEY.to_owned()));
    all.push((
        "WEBHOOKS_KEY_TYPE".to_owned(),
        webhooks_for_rust_laravel::owner_key_type().to_owned(),
    ));
    all.push((
        "WEBHOOKS_PRIMARY_KEY_TYPE".to_owned(),
        webhooks_for_rust_laravel::primary_key_type().to_owned(),
    ));
    all.push((
        "SENTINEL_ACTOR_KEY_TYPE".to_owned(),
        sentinel_for_rust_laravel::actor_key_type().to_owned(),
    ));
    all.extend(envs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())));
    let booted = std::panic::catch_unwind(|| {
        let app = testing_for_rust_laravel::app::configure(env!("CARGO_MANIFEST_DIR"), WebhooksServiceProvider)
            .with_providers(|providers| {
                if sentinel {
                    providers.add(SentinelServiceProvider);
                }
                if rate_limits {
                    providers.add(HttpClientRateLimitsServiceProvider);
                }
                if safe_fetch {
                    providers.add(SafeFetchServiceProvider);
                }
            })
            .with_envs(all)
            .create();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build();
        runtime.map(|runtime| runtime.block_on(app.boot()))
    });
    matches!(booted, Ok(Ok(Ok(()))))
}

#[test]
fn every_needed_provider_must_be_registered() {
    assert!(boots(true, true, true, &[]));
    assert!(!boots(false, true, true, &[]), "booted without sentinel");
    assert!(!boots(true, false, true, &[]), "booted without the rate limits");
    assert!(!boots(true, true, false, &[]), "booted without the SSRF guard");
}

#[test]
fn an_invalid_setting_stops_the_boot() {
    for (key, value) in [
        ("WEBHOOKS_KEY_TYPE", "guid"),
        ("WEBHOOKS_INBOUND_ON_DUPLICATE", "ignore"),
        ("WEBHOOKS_SSRF_ALLOWED_PORTS", "70000"),
        ("WEBHOOKS_DELIVERY_RETENTION_DAYS", "0"),
    ] {
        assert!(!boots(true, true, true, &[(key, value)]), "{key}={value} booted");
    }
}

#[tokio::test]
async fn the_helper_errors_outside_an_application() {
    match webhooks_for_rust_laravel::webhooks().await {
        Err(error) => assert!(
            error
                .downcast_ref::<package_toolkit_for_rust_laravel::app::NoApplication>()
                .is_some()
        ),
        Ok(_) => panic!("resolved outside an application"),
    }
}
