//! Inputs and results (the PHP twin's DTOs).

use std::fmt;

use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use serde::{Deserialize, Serialize};

use crate::enums::FindingLevel;
use crate::models::{InboundEndpoint, OutboundEndpoint};

/// A new inbound endpoint (`inbound().create(..)`).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct CreateInboundEndpoint {
    /// The handler alias its deliveries go to (none: the `WebhookReceived` event only).
    pub handler: Option<String>,
    /// The signature scheme (default `default`).
    pub scheme: String,
    /// A label.
    pub name: Option<String>,
    /// The sender's secret, imported verbatim (none: one is generated).
    pub secret: Option<String>,
    /// Per-endpoint overrides.
    pub options: Option<InboundEndpointOptions>,
    /// The owner (a team, an account); none for an application-level endpoint.
    pub owner: Option<ModelRef>,
}

impl fmt::Debug for CreateInboundEndpoint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CreateInboundEndpoint")
            .field("handler", &self.handler)
            .field("scheme", &self.scheme)
            .field("name", &self.name)
            .field("secret", &self.secret.as_ref().map(|_| "[redacted]"))
            .field("options", &self.options)
            .field("owner", &self.owner)
            .finish()
    }
}

impl CreateInboundEndpoint {
    /// An endpoint on the default scheme with a generated secret.
    #[must_use]
    pub fn new() -> Self {
        Self {
            scheme: "default".to_owned(),
            ..Self::default()
        }
    }

    /// Its handler alias.
    #[must_use]
    pub fn handler(mut self, handler: impl Into<String>) -> Self {
        self.handler = Some(handler.into());
        self
    }

    /// Its signature scheme.
    #[must_use]
    pub fn scheme(mut self, scheme: impl Into<String>) -> Self {
        self.scheme = scheme.into();
        self
    }

    /// Its label.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// The sender's secret, imported verbatim.
    #[must_use]
    pub fn secret(mut self, secret: impl Into<String>) -> Self {
        self.secret = Some(secret.into());
        self
    }

    /// Per-endpoint overrides.
    #[must_use]
    pub fn options(mut self, options: InboundEndpointOptions) -> Self {
        self.options = Some(options);
        self
    }

    /// Its owner.
    #[must_use]
    pub fn owner(mut self, owner: ModelRef) -> Self {
        self.owner = Some(owner);
        self
    }
}

/// Per-endpoint overrides of the inbound settings; `None` = the configured value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InboundEndpointOptions {
    /// Verified deliveries a minute (1–1 000 000).
    pub rate_limit_per_minute: Option<i64>,
    /// The body limit (1 – the payload ceiling).
    pub max_payload_bytes: Option<i64>,
    /// Accepted content types (media types, `*` allowed in the subtype).
    pub content_types: Option<Vec<String>>,
    /// The timestamp tolerance (1–3600 seconds).
    pub tolerance_seconds: Option<i64>,
    /// Scheme options (`[a-z0-9_]{1,64}` names, values of at most 255 bytes).
    pub scheme_options: Option<Vec<(String, String)>>,
}

/// What to change on an inbound endpoint: the fields given change; `clear` names nullable fields
/// to reset (`name`, `handler`, `rate_limit_per_minute`, `max_payload_bytes`,
/// `allowed_content_types`, `tolerance_seconds`, `scheme_options`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InboundEndpointChanges {
    /// A new label.
    pub name: Option<String>,
    /// A new handler alias.
    pub handler: Option<String>,
    /// A new scheme.
    pub scheme: Option<String>,
    /// New overrides.
    pub options: Option<InboundEndpointOptions>,
    /// Fields to reset.
    pub clear: Vec<String>,
}

/// A new outbound endpoint (`outbound().create(..)`).
#[derive(Clone, PartialEq, Eq)]
pub struct CreateOutboundEndpoint {
    /// The receiver's URL (judged by the SSRF guard).
    pub url: String,
    /// The subscriptions (`*`, a type, `prefix.*`).
    pub events: Vec<String>,
    /// A label.
    pub name: Option<String>,
    /// Custom headers.
    pub headers: Vec<(String, String)>,
    /// The signature scheme (default `default`).
    pub scheme: String,
    /// Per-endpoint settings.
    pub options: Option<OutboundEndpointOptions>,
    /// The owner; none for an application-level endpoint.
    pub owner: Option<ModelRef>,
}

impl fmt::Debug for CreateOutboundEndpoint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CreateOutboundEndpoint")
            .field("url", &"[redacted]")
            .field("events", &self.events)
            .field("name", &self.name)
            .field(
                "headers",
                &self.headers.iter().map(|(name, _)| name).collect::<Vec<_>>(),
            )
            .field("scheme", &self.scheme)
            .field("options", &self.options)
            .field("owner", &self.owner)
            .finish()
    }
}

impl CreateOutboundEndpoint {
    /// An endpoint for `url`, subscribed to everything, on the default scheme.
    #[must_use]
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            events: vec!["*".to_owned()],
            name: None,
            headers: Vec::new(),
            scheme: "default".to_owned(),
            options: None,
            owner: None,
        }
    }

    /// Its subscriptions.
    #[must_use]
    pub fn events<I: IntoIterator<Item = S>, S: Into<String>>(mut self, events: I) -> Self {
        self.events = events.into_iter().map(Into::into).collect();
        self
    }

    /// Its label.
    #[must_use]
    pub fn name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    /// A custom header.
    #[must_use]
    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// Its signature scheme.
    #[must_use]
    pub fn scheme(mut self, scheme: impl Into<String>) -> Self {
        self.scheme = scheme.into();
        self
    }

    /// Per-endpoint settings.
    #[must_use]
    pub fn options(mut self, options: OutboundEndpointOptions) -> Self {
        self.options = Some(options);
        self
    }

    /// Its owner.
    #[must_use]
    pub fn owner(mut self, owner: ModelRef) -> Self {
        self.owner = Some(owner);
        self
    }
}

/// Per-endpoint outbound settings; `None` = the configured value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutboundEndpointOptions {
    /// Attempts a minute (1–1 000 000).
    pub rate_limit_per_minute: Option<i64>,
    /// Scheme options (`key_id` for RFC 9421).
    pub scheme_options: Option<Vec<(String, String)>>,
    /// A description (at most 1000 characters).
    pub description: Option<String>,
}

/// What to change on an outbound endpoint; `clear` names nullable fields to reset (`name`,
/// `description`, `headers`, `rate_limit_per_minute`, `scheme_options`).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct OutboundEndpointChanges {
    /// A new URL (judged like a new endpoint's).
    pub url: Option<String>,
    /// New subscriptions.
    pub events: Option<Vec<String>>,
    /// A new label.
    pub name: Option<String>,
    /// New custom headers.
    pub headers: Option<Vec<(String, String)>>,
    /// A new scheme.
    pub scheme: Option<String>,
    /// New settings.
    pub options: Option<OutboundEndpointOptions>,
    /// Fields to reset.
    pub clear: Vec<String>,
}

impl fmt::Debug for OutboundEndpointChanges {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("OutboundEndpointChanges")
            .field("url", &self.url.as_ref().map(|_| "[redacted]"))
            .field("events", &self.events)
            .field("name", &self.name)
            .field(
                "headers",
                &self
                    .headers
                    .as_ref()
                    .map(|headers| headers.iter().map(|(name, _)| name).collect::<Vec<_>>()),
            )
            .field("scheme", &self.scheme)
            .field("options", &self.options)
            .field("clear", &self.clear)
            .finish()
    }
}

/// A new inbound endpoint with its URL and its secret: the only time the secret is readable.
/// `Debug` and `Serialize` never show it.
#[derive(Clone)]
pub struct CreatedInboundEndpoint {
    /// The endpoint.
    pub endpoint: InboundEndpoint,
    /// The URL the sender posts to.
    pub url: String,
    /// The secret.
    pub secret: String,
}

impl fmt::Debug for CreatedInboundEndpoint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CreatedInboundEndpoint")
            .field("endpoint", &self.endpoint.id)
            .field("url", &self.url)
            .field("secret", &"[redacted]")
            .finish()
    }
}

impl Serialize for CreatedInboundEndpoint {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(3))?;
        map.serialize_entry("endpoint", &self.endpoint.id)?;
        map.serialize_entry("url", &self.url)?;
        map.serialize_entry("secret", "[redacted]")?;
        map.end()
    }
}

/// A new outbound endpoint and its signing secret: the only time the secret is readable.
#[derive(Clone)]
pub struct CreatedOutboundEndpoint {
    /// The endpoint.
    pub endpoint: OutboundEndpoint,
    /// The signing secret.
    pub secret: String,
}

impl fmt::Debug for CreatedOutboundEndpoint {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("CreatedOutboundEndpoint")
            .field("endpoint", &self.endpoint.id)
            .field("secret", &"[redacted]")
            .finish()
    }
}

impl Serialize for CreatedOutboundEndpoint {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry("endpoint", &self.endpoint.id)?;
        map.serialize_entry("secret", "[redacted]")?;
        map.end()
    }
}

/// The new secret after a rotation (shown once) and when the old one stops working.
#[derive(Clone, PartialEq, Eq)]
pub struct RotatedSecret {
    /// The new secret.
    pub secret: String,
    /// When the previous secret stops working.
    pub grace_ends_at: Timestamp,
}

impl fmt::Debug for RotatedSecret {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("RotatedSecret")
            .field("secret", &"[redacted]")
            .field("grace_ends_at", &self.grace_ends_at)
            .finish()
    }
}

impl Serialize for RotatedSecret {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry("secret", "[redacted]")?;
        map.serialize_entry("graceEndsAt", &crate::support::clock::zulu(self.grace_ends_at))?;
        map.end()
    }
}

/// What a prune does.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PruneOptions {
    /// Count only.
    pub dry_run: bool,
    /// The moment to prune as of (default now).
    pub now: Option<Timestamp>,
}

/// What a prune cleared (or, on a dry run, would clear).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PruneResult {
    /// Inbound payloads cleared.
    pub inbound_payloads: u64,
    /// Outbound bodies cleared.
    pub outbound_bodies: u64,
    /// Attempt answers cleared.
    pub attempt_bodies: u64,
    /// Inbound deliveries deleted.
    pub inbound_deliveries: u64,
    /// Outbound deliveries deleted.
    pub outbound_deliveries: u64,
    /// Attempts deleted.
    pub attempts: u64,
    /// Expired previous secrets wiped.
    pub expired_secrets: u64,
    /// Whether it was a dry run.
    pub dry_run: bool,
    /// Deleted endpoints removed.
    pub endpoints: u64,
}

impl PruneResult {
    /// Everything cleared.
    #[must_use]
    pub const fn total(&self) -> u64 {
        self.inbound_payloads
            + self.outbound_bodies
            + self.attempt_bodies
            + self.inbound_deliveries
            + self.outbound_deliveries
            + self.attempts
            + self.expired_secrets
            + self.endpoints
    }
}

/// What a bulk redelivery did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RedeliveryResult {
    /// Deliveries queued again.
    pub queued: u64,
    /// Deliveries skipped because retention cleared their body.
    pub skipped_pruned: u64,
}

/// One `webhooks:doctor` finding: its level, the check's stable name and an optional detail
/// (an endpoint id, a count or a config error). Never a secret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorFinding {
    /// Error or warning.
    pub level: FindingLevel,
    /// The check's stable name (`sweep_stalled`, ...).
    pub check: String,
    /// A detail.
    pub detail: Option<String>,
}

impl DoctorFinding {
    /// An error.
    #[must_use]
    pub fn error(check: &str, detail: Option<String>) -> Self {
        Self {
            level: FindingLevel::Error,
            check: check.to_owned(),
            detail,
        }
    }

    /// A warning.
    #[must_use]
    pub fn warning(check: &str, detail: Option<String>) -> Self {
        Self {
            level: FindingLevel::Warning,
            check: check.to_owned(),
            detail,
        }
    }

    /// The translated message.
    #[must_use]
    pub fn message(&self) -> String {
        package_toolkit_for_rust_laravel::translation::trans(&format!("webhooks::commands.doctor.{}", self.check))
    }
}

/// A signed inbound request built for a test: where to post it, its headers and its exact body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedRequestData {
    /// The path to post to.
    pub uri: String,
    /// The headers.
    pub headers: Vec<(String, String)>,
    /// The exact body.
    pub body: String,
}
