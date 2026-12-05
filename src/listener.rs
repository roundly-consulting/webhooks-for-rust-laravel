//! Host events that go out as webhooks.

use package_toolkit_for_rust_laravel::reference::ModelRef;
use serde_json::Value;

use crate::contract::webhooks;

/// A host event that is also a webhook: broadcast to every subscribed endpoint (of its owner)
/// when it fires. Listen for it with [`broadcast_as_webhook`]:
///
/// ```no_run
/// use laravel::event::{Event, listener};
/// # use serde_json::{Value, json};
/// # use webhooks_for_rust_laravel::BroadcastsAsWebhook;
/// # #[derive(Debug, Clone, laravel::event::Event)]
/// # pub struct InvoicePaid { id: i64 }
/// # impl BroadcastsAsWebhook for InvoicePaid {
/// #     fn webhook_type(&self) -> String { "invoice.paid".to_owned() }
/// #     fn webhook_payload(&self) -> Value { json!({"invoice": self.id}) }
/// # }
///
/// #[listener]
/// pub async fn invoice_paid_webhook(event: Event<InvoicePaid>) -> laravel::Result<()> {
///     webhooks_for_rust_laravel::broadcast_as_webhook(&*event).await
/// }
/// ```
pub trait BroadcastsAsWebhook: Send + Sync {
    /// The event type (`invoice.paid`).
    fn webhook_type(&self) -> String;

    /// The payload.
    fn webhook_payload(&self) -> Value;

    /// The owner whose endpoints receive it (none: the ownerless endpoints).
    fn webhook_owner(&self) -> Option<ModelRef> {
        None
    }
}

/// Broadcasts `event` as a webhook (the PHP twin's `BroadcastEventAsWebhook` listener).
///
/// # Errors
///
/// An invalid event type, a payload over the limit, a queue or a database failure.
pub async fn broadcast_as_webhook<E: BroadcastsAsWebhook + ?Sized>(event: &E) -> laravel::Result<()> {
    let owner = event.webhook_owner();
    webhooks()
        .await?
        .broadcast(&event.webhook_type(), event.webhook_payload(), owner.as_ref())
        .await?;
    Ok(())
}
