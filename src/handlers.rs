//! Inbound handlers and the process-wide registry (PHP's `Webhooks::handlers()`).

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, LazyLock, PoisonError, RwLock};

use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::async_trait;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use regex::Regex;
use serde_json::Value;

use crate::error::WebhooksError;
use crate::models::InboundEndpoint;

/// Handles an endpoint's verified deliveries on the queue, once per delivery (and once more per
/// replay, with [`InboundWebhook::is_replay`]). The payload is untrusted input: validate it.
#[async_trait]
pub trait InboundHandler: Send + Sync + 'static {
    /// Handles one delivery. An error leaves the job to retry.
    ///
    /// # Errors
    ///
    /// Whatever the handler fails with.
    async fn handle(&self, webhook: &InboundWebhook) -> laravel::Result<()>;
}

struct ClosureHandler<F>(F);

#[async_trait]
impl<F, Fut> InboundHandler for ClosureHandler<F>
where
    F: Fn(InboundWebhook) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = laravel::Result<()>> + Send + 'static,
{
    async fn handle(&self, webhook: &InboundWebhook) -> laravel::Result<()> {
        (self.0)(webhook.clone()).await
    }
}

/// What a handler receives: the sanitized payload (untrusted input: validate it), the stored
/// headers and whether this run is a replay. Use `delivery_id` as your own idempotency key for
/// side effects that must never repeat.
#[derive(Debug, Clone)]
pub struct InboundWebhook {
    /// The delivery's public id.
    pub delivery_id: String,
    /// The endpoint.
    pub endpoint: InboundEndpoint,
    /// The event type, when the payload names one.
    pub event_type: Option<String>,
    /// The sanitized payload.
    pub payload: Value,
    /// The stored request headers (`WEBHOOKS_INBOUND_STORE_HEADERS`).
    pub headers: Vec<(String, String)>,
    /// When it arrived.
    pub received_at: Timestamp,
    /// Whether this run is a replay.
    pub is_replay: bool,
    /// The run.
    pub run: i64,
    /// The attempt within the run.
    pub attempt: i64,
}

impl InboundWebhook {
    /// A payload value by dot path (`data.invoice.id`). Untrusted: validate it.
    #[must_use]
    pub fn get(&self, path: &str) -> Option<&Value> {
        path.split('.').try_fold(&self.payload, |value, segment| match value {
            Value::Object(map) => map.get(segment),
            Value::Array(items) => segment.parse::<usize>().ok().and_then(|index| items.get(index)),
            _ => None,
        })
    }

    /// A stored request header, case-insensitive.
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(header, _)| *header == name)
            .map(|(_, value)| value.as_str())
    }

    /// The endpoint's owner, when it has one.
    #[must_use]
    pub fn owner(&self) -> Option<ModelRef> {
        self.endpoint.owner()
    }

    /// Whether this is the first attempt of the run (`WebhookReceived` fires on every attempt).
    #[must_use]
    pub const fn is_first_attempt(&self) -> bool {
        self.attempt <= 1
    }
}

type Shared = Arc<dyn InboundHandler>;

static REGISTERED: LazyLock<RwLock<BTreeMap<String, Shared>>> = LazyLock::new(RwLock::default);
static ALIAS: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_.-]{0,99}$").ok());

/// The inbound handlers by alias. An endpoint stores the alias, never a type. One registry per
/// process: register in a provider's `boot` and the handler runs for every job a worker
/// processes. [`Handlers::forget`] removes one (tests).
#[derive(Debug, Clone, Copy, Default)]
pub struct Handlers;

/// The handler registry.
#[must_use]
pub fn handlers() -> Handlers {
    Handlers
}

impl Handlers {
    /// Registers `handler` under `alias`.
    ///
    /// # Errors
    ///
    /// [`WebhooksError::UnknownHandler`] for an alias outside `[a-z0-9][a-z0-9_.-]{0,99}`.
    pub fn register(&self, alias: &str, handler: impl InboundHandler) -> Result<(), WebhooksError> {
        if !ALIAS.as_ref().is_some_and(|pattern| pattern.is_match(alias)) {
            return Err(WebhooksError::UnknownHandler {
                alias: alias.to_owned(),
            });
        }
        REGISTERED
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(alias.to_owned(), Arc::new(handler));
        Ok(())
    }

    /// Registers an async closure under `alias`.
    ///
    /// # Errors
    ///
    /// [`WebhooksError::UnknownHandler`] for an invalid alias.
    pub fn register_fn<F, Fut>(&self, alias: &str, handler: F) -> Result<(), WebhooksError>
    where
        F: Fn(InboundWebhook) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = laravel::Result<()>> + Send + 'static,
    {
        self.register(alias, ClosureHandler(handler))
    }

    /// Drops a handler.
    pub fn forget(&self, alias: &str) {
        REGISTERED.write().unwrap_or_else(PoisonError::into_inner).remove(alias);
    }

    /// Every alias, sorted.
    #[must_use]
    pub fn aliases(&self) -> Vec<String> {
        REGISTERED
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .keys()
            .cloned()
            .collect()
    }

    /// Whether `alias` is registered.
    #[must_use]
    pub fn has(&self, alias: &str) -> bool {
        REGISTERED
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(alias)
    }

    /// The handler under `alias`.
    ///
    /// # Errors
    ///
    /// [`WebhooksError::UnknownHandler`].
    pub fn resolve(&self, alias: &str) -> Result<Arc<dyn InboundHandler>, WebhooksError> {
        REGISTERED
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(alias)
            .cloned()
            .ok_or_else(|| WebhooksError::UnknownHandler {
                alias: alias.to_owned(),
            })
    }
}
