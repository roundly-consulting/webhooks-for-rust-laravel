//! Event type names and subscriptions (`invoice.paid`, `invoice.*`, `*`).

use std::sync::LazyLock;

use regex::Regex;

use crate::config::WebhooksConfig;
use crate::error::WebhooksError;

/// The longest event type name.
pub(crate) const MAX_LENGTH: usize = 100;

static NAME: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[a-z0-9_]+(\.[a-z0-9_]+)*$").ok());

/// Whether `name` is a valid event type: dot-separated `[a-z0-9_]` segments, at most 100 bytes.
pub(crate) fn valid(name: &str) -> bool {
    name.len() <= MAX_LENGTH && NAME.as_ref().is_some_and(|pattern| pattern.is_match(name))
}

/// Refuses a malformed name, or one outside the configured list.
pub(crate) fn assert_sendable(name: &str, config: &WebhooksConfig) -> Result<(), WebhooksError> {
    if !valid(name) {
        return Err(WebhooksError::MalformedEventType {
            event_type: name.to_owned(),
        });
    }
    let known = config.known_event_types();
    if !known.is_empty() && !known.iter().any(|known| known == name) {
        return Err(WebhooksError::UnknownEventType {
            event_type: name.to_owned(),
        });
    }
    Ok(())
}

/// The subscription list an endpoint stores: 1–100 distinct entries, each `*`, a name or
/// `prefix.*`.
pub(crate) fn subscriptions<I, S>(entries: I) -> Result<Vec<String>, WebhooksError>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut list: Vec<String> = Vec::new();
    for entry in entries {
        let entry = entry.into();
        let prefix = entry.strip_suffix(".*").unwrap_or(&entry);
        if entry != "*" && !valid(prefix) {
            return Err(WebhooksError::InvalidEventTypes);
        }
        if !list.contains(&entry) {
            list.push(entry);
        }
    }
    if list.is_empty() || list.len() > 100 {
        return Err(WebhooksError::InvalidEventTypes);
    }
    Ok(list)
}

/// Whether `subscriptions` take `name`.
pub(crate) fn matches(subscriptions: &[String], name: &str) -> bool {
    subscriptions.iter().any(|entry| {
        entry == "*"
            || entry == name
            || entry
                .strip_suffix('*')
                .is_some_and(|prefix| prefix.ends_with('.') && name.starts_with(prefix))
    })
}
