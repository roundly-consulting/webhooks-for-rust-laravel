//! The PHP twin's `Support` helpers: building blocks only the package itself uses.

pub(crate) mod backoff;
pub(crate) mod body;
pub(crate) mod clock;
pub(crate) mod committed;
pub(crate) mod event_types;
pub(crate) mod headers;
pub(crate) mod idempotent;
pub(crate) mod json;
pub(crate) mod keys;
pub(crate) mod limiter;
pub(crate) mod message;
pub(crate) mod options;
pub(crate) mod outbound;
pub(crate) mod owner;
pub(crate) mod policy;
pub(crate) mod queues;
pub(crate) mod rotation;
pub(crate) mod secrets;
pub(crate) mod stored;
