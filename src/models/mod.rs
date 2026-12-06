//! The package's tables.

mod inbound_delivery;
mod inbound_endpoint;
mod outbound_attempt;
mod outbound_delivery;
mod outbound_endpoint;

pub use inbound_delivery::{InboundDelivery, InboundDeliveryFactory};
pub use inbound_endpoint::{InboundEndpoint, InboundEndpointFactory};
pub use outbound_attempt::{OutboundAttempt, OutboundAttemptFactory};
pub use outbound_delivery::{OutboundDelivery, OutboundDeliveryFactory};
pub use outbound_endpoint::{OutboundEndpoint, OutboundEndpointFactory};

use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use serde_json::{Map, Value};

/// The secrets that work right now: the current one, then the previous one until its grace ends.
pub(crate) fn active_secrets(
    current: Option<&str>,
    previous: Option<&str>,
    expires_at: Option<Timestamp>,
) -> Vec<String> {
    let mut secrets: Vec<String> = current
        .filter(|secret| !secret.is_empty())
        .map(str::to_owned)
        .into_iter()
        .collect();
    if let (Some(previous), Some(expires_at)) = (previous.filter(|secret| !secret.is_empty()), expires_at)
        && expires_at > crate::support::clock::now()
    {
        secrets.push(previous.to_owned());
    }
    secrets
}

/// A JSON column read as a string map (scheme options, stored headers).
pub(crate) fn string_map(value: Option<&Value>) -> Vec<(String, String)> {
    match value {
        Some(Value::Object(map)) => map
            .iter()
            .filter_map(|(name, value)| value.as_str().map(|value| (name.clone(), value.to_owned())))
            .collect(),
        _ => Vec::new(),
    }
}

/// A JSON column read as a string list.
pub(crate) fn string_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

/// A string map as a JSON object.
pub(crate) fn object(pairs: &[(String, String)]) -> Value {
    Value::Object(
        pairs
            .iter()
            .map(|(name, value)| (name.clone(), Value::String(value.clone())))
            .collect::<Map<_, _>>(),
    )
}

/// The owner a row names, when it names one.
pub(crate) fn owner(kind: Option<&str>, id: Option<crate::ids::OwnerKey>) -> Option<ModelRef> {
    match (kind, id) {
        (Some(kind), Some(id)) => Some(ModelRef::new(kind, id)),
        _ => None,
    }
}
