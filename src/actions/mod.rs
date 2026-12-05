//! The use cases. Every public action is reachable from [`WebhooksManager`](crate::WebhooksManager).

pub mod inbound;
pub mod outbound;
mod prune;

pub use prune::Prune;
