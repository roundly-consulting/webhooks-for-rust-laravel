//! Signed inbound and outbound webhooks for Laravel Rust, the twin of `webhooks-for-laravel`.
//!
//! - **Inbound**: per-endpoint URLs (`POST /webhooks/{key}`) verified with Standard Webhooks
//!   HMAC or RFC 9421 HTTP message signatures, deduplicated, stored and handed to your handler
//!   on the queue.
//! - **Outbound**: signed deliveries to your customers' endpoints, through the SSRF guard on
//!   every attempt and redirect, rate-limited per endpoint, retried with backoff.
//!
//! The public API comes in three layers that run the same code:
//!
//! - [`webhooks()`]: the facade stand-in, resolving the [`WebhooksApi`] contract from the
//!   container (a test can swap in [`WebhooksFake`]);
//! - [`WebhooksManager`]: the contract's implementation, for dependency injection;
//! - [`actions`]: the use cases themselves.
//!
//! Register [`WebhooksServiceProvider`] in your application:
//!
//! ```no_run
//! use http_client_rate_limits_for_rust_laravel::HttpClientRateLimitsServiceProvider;
//! use safe_fetch_for_rust_laravel::SafeFetchServiceProvider;
//! use sentinel_for_rust_laravel::SentinelServiceProvider;
//!
//! laravel::Application::configure().with_providers(|providers| {
//!     providers.add(SentinelServiceProvider);
//!     providers.add(HttpClientRateLimitsServiceProvider);
//!     providers.add(SafeFetchServiceProvider);
//!     providers.add(webhooks_for_rust_laravel::WebhooksServiceProvider);
//! });
//! ```

mod accessors;
pub mod actions;
mod commands;
mod config;
mod contract;
pub mod data;
mod doctor;
pub mod enums;
mod error;
pub mod events;
mod fake;
#[cfg(test)]
mod golden_tests;
pub mod handlers;
pub mod http;
mod ids;
mod jobs;
mod listener;
mod manager;
pub mod models;
mod provider;
pub mod resources;
pub mod sanitizer;
pub mod schemes;
mod support;
pub mod testing;
mod traits;

pub use accessors::{InboundWebhooks, OutboundWebhooks, OwnerWebhooks};
pub use config::WebhooksConfig;
pub use contract::{WebhooksApi, webhooks};
/// Re-exported for the enums' `label()` and `options()`, so hosts need no enums line.
pub use enums_for_rust_laravel::Helpers;
pub use error::WebhooksError;
pub use fake::{AnyEndpoint, RecordedBroadcast, Sent, SentWebhook, WebhooksFake};
pub use ids::{OwnerKey, WebhookId, owner_key_type, parse_webhook_id, primary_key_type};
pub use jobs::{DeliverWebhook, HandlerTimedOut, MaxAttemptsExceeded, ProcessInboundDelivery};
pub use listener::{BroadcastsAsWebhook, broadcast_as_webhook};
pub use manager::WebhooksManager;
/// Re-exported for custom signature schemes (`#[async_trait] impl SignatureScheme for …`).
pub use package_toolkit_for_rust_laravel::async_trait;
/// Re-exported for naming owners (`ModelRef::of(&team)`), so hosts need no toolkit line.
pub use package_toolkit_for_rust_laravel::reference::{ModelRef, RefKey};
pub use provider::WebhooksServiceProvider;
pub use traits::HasWebhooks;

/// The translation namespace: `webhooks::problems.not_found`.
pub const NAMESPACE: &str = "webhooks";
