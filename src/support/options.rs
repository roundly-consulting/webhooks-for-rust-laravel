//! Per-endpoint settings, validated into column values.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use crate::config::{WebhooksConfig, media_type};
use crate::data::{InboundEndpointOptions, OutboundEndpointOptions};
use crate::error::WebhooksError;

static OPTION_NAME: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"^[a-z0-9_]{1,64}$").ok());

fn invalid(option: &str) -> WebhooksError {
    WebhooksError::InvalidOption {
        option: option.to_owned(),
    }
}

fn between(value: i64, min: i64, max: i64, option: &str) -> Result<i64, WebhooksError> {
    if (min..=max).contains(&value) {
        Ok(value)
    } else {
        Err(invalid(option))
    }
}

/// Validated inbound overrides.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct InboundColumns {
    pub rate_limit_per_minute: Option<i64>,
    pub max_payload_bytes: Option<i64>,
    pub allowed_content_types: Option<Value>,
    pub tolerance_seconds: Option<i64>,
    pub scheme_options: Option<Value>,
}

/// Validates inbound overrides.
pub(crate) fn inbound(
    options: &InboundEndpointOptions,
    config: &WebhooksConfig,
) -> Result<InboundColumns, WebhooksError> {
    Ok(InboundColumns {
        rate_limit_per_minute: options
            .rate_limit_per_minute
            .map(|value| between(value, 1, 1_000_000, "rate_limit_per_minute"))
            .transpose()?,
        max_payload_bytes: options
            .max_payload_bytes
            .map(|value| between(value, 1, config.inbound_payload_ceiling.get(), "max_payload_bytes"))
            .transpose()?,
        allowed_content_types: options.content_types.as_deref().map(content_types).transpose()?,
        tolerance_seconds: options
            .tolerance_seconds
            .map(|value| between(value, 1, 3600, "tolerance_seconds"))
            .transpose()?,
        scheme_options: options.scheme_options.as_deref().map(scheme_options).transpose()?,
    })
}

/// Validated outbound settings.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct OutboundColumns {
    pub rate_limit_per_minute: Option<i64>,
    pub scheme_options: Option<Value>,
    pub description: Option<String>,
}

/// Validates outbound settings.
pub(crate) fn outbound(options: &OutboundEndpointOptions) -> Result<OutboundColumns, WebhooksError> {
    Ok(OutboundColumns {
        rate_limit_per_minute: options
            .rate_limit_per_minute
            .map(|value| between(value, 1, 1_000_000, "rate_limit_per_minute"))
            .transpose()?,
        scheme_options: options.scheme_options.as_deref().map(scheme_options).transpose()?,
        description: options
            .description
            .as_ref()
            .map(|description| {
                if description.chars().count() <= 1000 {
                    Ok(description.clone())
                } else {
                    Err(invalid("description"))
                }
            })
            .transpose()?,
    })
}

/// Scheme options: `[a-z0-9_]{1,64}` names, string values of at most 255 bytes.
pub(crate) fn scheme_options(options: &[(String, String)]) -> Result<Value, WebhooksError> {
    let mut valid = serde_json::Map::new();
    for (name, value) in options {
        if !OPTION_NAME.as_ref().is_some_and(|pattern| pattern.is_match(name)) || value.len() > 255 {
            return Err(invalid("scheme_options"));
        }
        valid.insert(name.clone(), Value::String(value.clone()));
    }
    Ok(Value::Object(valid))
}

fn content_types(types: &[String]) -> Result<Value, WebhooksError> {
    let mut valid: Vec<String> = Vec::new();
    for content_type in types {
        if !media_type(content_type) || content_type.trim() != content_type {
            return Err(invalid("content_types"));
        }
        let lower = content_type.to_ascii_lowercase();
        if !valid.contains(&lower) {
            valid.push(lower);
        }
    }
    if valid.is_empty() {
        return Err(invalid("content_types"));
    }
    Ok(Value::Array(valid.into_iter().map(Value::String).collect()))
}

/// A name of at most 191 characters.
pub(crate) fn name(name: &str) -> Result<String, WebhooksError> {
    if name.chars().count() > 191 {
        Err(invalid("name"))
    } else {
        Ok(name.to_owned())
    }
}
