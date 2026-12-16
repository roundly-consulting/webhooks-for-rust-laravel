<!-- roundly-hero:start -->
<p align="center">
  <a href="https://roundly-consulting.com/open-source/docs/webhooks-for-rust-laravel?utm_source=github&utm_medium=readme&utm_campaign=open-source&utm_content=webhooks-for-rust-laravel">
    <img src="https://raw.githubusercontent.com/roundly-consulting/webhooks-for-rust-laravel/main/art/hero.png" alt="Webhooks for Rust Laravel — Roundly open source" width="100%">
  </a>
</p>
<!-- roundly-hero:end -->

<!-- roundly-badges:start -->
<p align="center">
  <a href="https://crates.io/crates/webhooks-for-rust-laravel"><img src="https://img.shields.io/crates/v/webhooks-for-rust-laravel?style=flat-square&label=release" alt="Latest release"></a>
  <a href="https://docs.rs/webhooks-for-rust-laravel"><img src="https://img.shields.io/docsrs/webhooks-for-rust-laravel?style=flat-square&label=docs.rs" alt="docs.rs"></a>
  <a href="https://github.com/roundly-consulting/webhooks-for-rust-laravel/actions/workflows/run-tests.yml"><img src="https://img.shields.io/github/actions/workflow/status/roundly-consulting/webhooks-for-rust-laravel/run-tests.yml?branch=main&style=flat-square&label=tests" alt="Tests"></a>
  <a href="https://github.com/roundly-consulting/webhooks-for-rust-laravel/actions/workflows/lint.yml"><img src="https://img.shields.io/github/actions/workflow/status/roundly-consulting/webhooks-for-rust-laravel/lint.yml?branch=main&style=flat-square&label=lint" alt="Lint"></a>
  <a href="https://donate.stripe.com/dRmeVe8FX5PF1Qd9pXcEw00"><img src="https://img.shields.io/badge/donate-support%20our%20open%20source-F24E29?style=flat-square&logo=stripe&logoColor=white" alt="Donate"></a>
  <a href="https://www.patreon.com/cw/roundly"><img src="https://img.shields.io/badge/patreon-become%20a%20patron-F96854?style=flat-square&logo=patreon&logoColor=white" alt="Patreon"></a>
  <a href="https://roundly-consulting.com/support-us?utm_source=github&utm_medium=readme&utm_campaign=open-source&utm_content=webhooks-for-rust-laravel#crypto"><img src="https://img.shields.io/badge/crypto-BTC%20%C2%B7%20ETH%20%C2%B7%20BNB%20%C2%B7%20SOL-F7931A?style=flat-square&logo=bitcoin&logoColor=white" alt="Crypto"></a>
</p>
<!-- roundly-badges:end -->

# Webhooks for Rust Laravel

Receive signed webhooks from any sender and send signed webhooks your customers can verify. Inbound
deliveries are verified, deduplicated and handed to a queued handler exactly once; outbound
deliveries are signed, retried with backoff, throttled per endpoint and SSRF-guarded, with a full
delivery log, secret rotation and replay. Wire-compatible with
[Webhooks for Laravel](https://roundly-consulting.com/open-source/docs/webhooks-for-laravel).

## Installation

Requires Rust 1.99 and Laravel Rust 0.3.

```bash
cargo add webhooks-for-rust-laravel
cargo add sentinel-for-rust-laravel
cargo add safe-fetch-for-rust-laravel
cargo add http-client-rate-limits-for-rust-laravel
```

Your application's own `laravel-rust` driver feature (`database-sqlite`, `database-postgres` or
`database-mysql`) completes the build: the crate's `sqlite` / `postgres` / `mysql` features are for
standalone builds, tests and docs.rs only. The three providers webhooks builds on
must be registered too. `ModelRef` and `RefKey`, for naming an owner yourself, are re-exported at
the crate root.

Hosts keyed by UUID or ULID (`WEBHOOKS_KEY_TYPE`, `WEBHOOKS_PRIMARY_KEY_TYPE`) enable the key
features in `Cargo.toml`:

```toml
webhooks-for-rust-laravel = { version = "0.1", features = ["uuid-keys", "uuid-ids"] } # or "ulid-keys", "ulid-ids"
```

## Usage

Register the provider next to the three it builds on, then receive: one endpoint per sender. Give
the sender the URL and the secret, which is shown once.

```rust
use http_client_rate_limits_for_rust_laravel::HttpClientRateLimitsServiceProvider;
use laravel::Application;
use safe_fetch_for_rust_laravel::SafeFetchServiceProvider;
use sentinel_for_rust_laravel::SentinelServiceProvider;
use serde_json::json;
use webhooks_for_rust_laravel::data::{CreateInboundEndpoint, CreateOutboundEndpoint};
use webhooks_for_rust_laravel::handlers::handlers;
use webhooks_for_rust_laravel::{HasWebhooks, WebhooksServiceProvider, webhooks};

// The model that owns endpoints (`Team`, a `#[model]`) gets `webhook_owner()`.
impl HasWebhooks for Team {}

Application::configure().with_providers(|providers| {
    providers.add(SentinelServiceProvider);
    providers.add(HttpClientRateLimitsServiceProvider);
    providers.add(SafeFetchServiceProvider);
    providers.add(WebhooksServiceProvider);
});

// Runs on the queue, once per delivery.
handlers().register_fn("billing", |webhook| async move {
    if webhook.event_type.as_deref() == Some("invoice.paid") {
        // …
    }
    Ok(())
})?;

let inbound = webhooks().await?.for_owner(team.webhook_owner()).inbound()
    .create(CreateInboundEndpoint::new().handler("billing"))
    .await?;
inbound.url;    // https://app.test/webhooks/q8Zr…  (an unguessable 32-character key)
inbound.secret; // whsec_…  (never readable again)
```

Send: signed, retried, throttled and SSRF-guarded.

```rust
let outbound = webhooks().await?.for_owner(team.webhook_owner()).outbound()
    .create(CreateOutboundEndpoint::new("https://example.com/webhooks").events(["invoice.*"]))
    .await?;
outbound.secret; // whsec_…  (hand it to the receiver once)

webhooks().await?.outbound().send(&outbound.endpoint, "invoice.paid", json!({"invoice": 42}), None).await?;
```

<!-- roundly-docs:start -->
## Documentation

The full documentation (configuration, every feature and its API, and testing) lives on our
website: **[roundly-consulting.com/open-source/docs/webhooks-for-rust-laravel](https://roundly-consulting.com/open-source/docs/webhooks-for-rust-laravel?utm_source=github&utm_medium=readme&utm_campaign=open-source&utm_content=webhooks-for-rust-laravel)**

Release notes are in [CHANGELOG.md](CHANGELOG.md). To contribute, see the
[contributing guide](https://github.com/roundly-consulting/.github/blob/main/CONTRIBUTING.md).
<!-- roundly-docs:end -->

<!-- roundly-support:start -->
## Support our work

This crate is free and open source, built and maintained by
[Roundly Consulting](https://roundly-consulting.com/open-source?utm_source=github&utm_medium=readme&utm_campaign=open-source&utm_content=webhooks-for-rust-laravel).
If it saves you time, please consider supporting our open-source work — a one-time donation, a
monthly pledge on Patreon or a crypto donation helps fund maintenance, new features and new
packages.

<a href="https://donate.stripe.com/dRmeVe8FX5PF1Qd9pXcEw00"><img src="https://img.shields.io/badge/Donate-Support%20Roundly%20open%20source-F24E29?style=for-the-badge&logo=stripe&logoColor=white" alt="Donate to Roundly open source"></a>
<a href="https://www.patreon.com/cw/roundly"><img src="https://img.shields.io/badge/Patreon-Become%20a%20patron-F96854?style=for-the-badge&logo=patreon&logoColor=white" alt="Become a patron on Patreon"></a>
<a href="https://roundly-consulting.com/support-us?utm_source=github&utm_medium=readme&utm_campaign=open-source&utm_content=webhooks-for-rust-laravel#crypto"><img src="https://img.shields.io/badge/Crypto-BTC%20%C2%B7%20ETH%20%C2%B7%20BNB%20%C2%B7%20SOL-F7931A?style=for-the-badge&logo=bitcoin&logoColor=white" alt="Donate crypto: BTC, ETH, BNB or SOL"></a>
<!-- roundly-support:end -->

## License

The MIT License (MIT). See [LICENSE.md](LICENSE.md).
