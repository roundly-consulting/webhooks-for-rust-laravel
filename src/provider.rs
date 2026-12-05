//! The service provider.

use std::sync::Arc;

use http_client_rate_limits_for_rust_laravel::RateLimitsApi;
use laravel::config::{Config, Env};
use laravel::container::{Container, Registrar};
use laravel::embed::Embedded;
use laravel::foundation::ServiceProvider;
use package_toolkit_for_rust_laravel::{reference, translation};
use safe_fetch_for_rust_laravel::SafeFetchApi;
use sentinel_for_rust_laravel::SentinelConfig;

use crate::config::WebhooksConfig;
use crate::{NAMESPACE, WebhooksApi, WebhooksManager};

pub(crate) static LANG: Embedded = laravel::embed!("resources/lang");

laravel::db::migrations!(fn migrations = "database/migrations");

/// Registers the package: config, translations, migrations, the API, the commands, the inbound
/// route and the schedule (`webhooks:retry`, `webhooks:prune`).
///
/// Register `SentinelServiceProvider`, `HttpClientRateLimitsServiceProvider` and
/// `SafeFetchServiceProvider` next to it: booting checks all three are there.
#[derive(Debug, Clone, Copy, Default)]
pub struct WebhooksServiceProvider;

impl ServiceProvider for WebhooksServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        package_toolkit_for_rust_laravel::configure(config, env);
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));
        translation::register(NAMESPACE, &LANG);
        reference::register_default(app);
        app.instance_as(Arc::new(WebhooksManager) as Arc<dyn WebhooksApi>);
        let config = app.config().section::<WebhooksConfig>().clone();
        if config.run_migrations {
            app.migrations().add(migrations());
        }
        if config.route_enabled {
            let prefix = config.prefix();
            app.routing().routes(move |route| crate::http::mount(route, &prefix));
        }
        if config.schedule_enabled {
            crate::commands::schedule(app, &config);
        }
    }

    async fn boot(&self, app: &Container) -> laravel::Result<()> {
        app.config().section::<WebhooksConfig>().validate()?;
        // Composer discovers the PHP twin's dependencies; a Rust host registers them itself.
        if app.config().get::<SentinelConfig>().is_none() {
            return Err(laravel::Error::msg(
                "webhooks needs SentinelServiceProvider (idempotency, nonces, RFC 9421 keys): register it",
            ));
        }
        if app.resolve::<dyn RateLimitsApi>().await.is_err() {
            return Err(laravel::Error::msg(
                "webhooks needs HttpClientRateLimitsServiceProvider (per-endpoint send limits): register it",
            ));
        }
        if app.resolve::<dyn SafeFetchApi>().await.is_err() {
            return Err(laravel::Error::msg(
                "webhooks needs SafeFetchServiceProvider (the SSRF guard on every outbound URL): register it",
            ));
        }
        Ok(())
    }
}
