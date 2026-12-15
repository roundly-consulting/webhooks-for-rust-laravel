//! Custom outbound headers: which an endpoint may set, and which are never stored inbound.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::config::WebhooksConfig;
use crate::error::WebhooksError;

const ALWAYS_RESERVED: [&str; 11] = [
    "content-length",
    "content-type",
    "transfer-encoding",
    "connection",
    "te",
    "upgrade",
    "cookie",
    "content-digest",
    "keep-alive",
    "expect",
    "trailer",
];

const OVERRIDABLE: [&str; 2] = ["host", "authorization"];

static NAME: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[!#$%&'*+.^_`|~0-9A-Za-z-]{1,128}$").ok());

/// Validates an endpoint's custom headers: names lower-cased, at most 20, 8 KiB in all.
pub(crate) fn validate(
    headers: &[(String, String)],
    config: &WebhooksConfig,
) -> Result<Vec<(String, String)>, WebhooksError> {
    if headers.len() > 20 {
        return Err(WebhooksError::InvalidHeader { why: "too_many" });
    }
    let overrides = config.header_overrides();
    let mut valid = Map::new();
    let mut size = 0;
    for (name, value) in headers {
        if let Some(problem) = problem(name, value, &overrides, config.ssrf_enabled) {
            return Err(WebhooksError::InvalidHeader { why: problem });
        }
        size += name.len() + value.len();
        valid.insert(name.to_ascii_lowercase(), Value::String(value.clone()));
    }
    if size > 8192 {
        return Err(WebhooksError::InvalidHeader { why: "too_large" });
    }
    Ok(pairs(valid))
}

/// The stored headers that may still be sent (the rules may have tightened since they were saved).
pub(crate) fn sendable(headers: &[(String, String)], config: &WebhooksConfig) -> Vec<(String, String)> {
    let overrides = config.header_overrides();
    let mut sendable = Map::new();
    for (name, value) in headers {
        if problem(name, value, &overrides, config.ssrf_enabled).is_none() {
            sendable.insert(name.to_ascii_lowercase(), Value::String(value.clone()));
        }
    }
    pairs(sendable)
}

fn pairs(map: Map<String, Value>) -> Vec<(String, String)> {
    map.into_iter()
        .map(|(name, value)| (name, value.as_str().unwrap_or_default().to_owned()))
        .collect()
}

fn problem(name: &str, value: &str, overrides: &[String], ssrf: bool) -> Option<&'static str> {
    // PHP keys a decimal integer name (`0`, `-5`) as an int, which its twin refuses as a name.
    if !NAME.as_ref().is_some_and(|pattern| pattern.is_match(name)) || integer_key(name) {
        return Some("name");
    }
    let lower = name.to_ascii_lowercase();
    // Any byte the HTTP layer refuses (control bytes but tab, DEL): stored, it would fail every
    // delivery without ever disabling the endpoint.
    if value.contains(['\r', '\n', '\0']) || http::HeaderValue::from_str(value).is_err() {
        return Some("value");
    }
    // `host` only with the SSRF guard off: the guard always sends the vetted host.
    let overridable = OVERRIDABLE.contains(&lower.as_str()) && overrides.contains(&lower) && !(lower == "host" && ssrf);
    if reserved(&lower) && !overridable {
        return Some("reserved");
    }
    None
}

/// Whether PHP would turn `name` into an integer array key.
fn integer_key(name: &str) -> bool {
    let digits = name.strip_prefix('-').unwrap_or(name);
    let canonical = digits == "0" && name == "0" || (!digits.is_empty() && !digits.starts_with('0'));
    canonical && digits.bytes().all(|byte| byte.is_ascii_digit()) && name.parse::<i64>().is_ok()
}

/// Whether the package (or the HTTP layer) owns the header.
pub(crate) fn reserved(name: &str) -> bool {
    ALWAYS_RESERVED.contains(&name)
        || OVERRIDABLE.contains(&name)
        || name.starts_with("webhook-")
        || name.starts_with("signature")
        || name.starts_with("proxy-")
}

/// Whether the header may carry a credential or a signature (never stored).
pub(crate) fn secret_bearing(name: &str) -> bool {
    [
        "authorization",
        "cookie",
        "set-cookie",
        "proxy-authorization",
        "webhook-signature",
    ]
    .contains(&name)
        || name.starts_with("signature")
        || name.contains("token")
        || name.contains("secret")
        || name.contains("signature")
        || name.contains("api-key")
}
