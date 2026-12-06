//! The `webhook_outbound_endpoints` row: one receiver.

use laravel::crypt::Encrypted;
use laravel::db::Builder;
use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use serde_json::{Value, json};

use crate::enums::DisableReason;

/// One receiver: its URL (encrypted, as it may be a capability URL; `url_host` stays readable
/// for listings), signing secret(s), subscriptions and custom headers.
#[model(table = "webhook_outbound_endpoints")]
pub struct OutboundEndpoint {
    /// The key.
    pub id: crate::ids::WebhookId,
    /// The owner's morph name.
    pub owner_type: Option<String>,
    /// The owner's key.
    pub owner_id: Option<crate::ids::OwnerKey>,
    /// A label.
    pub name: Option<String>,
    /// A description.
    pub description: Option<String>,
    /// The URL.
    #[serde(skip)]
    pub url: Encrypted<String>,
    /// The URL's host.
    pub url_host: String,
    /// The signature scheme.
    #[default]
    pub signature_scheme: String,
    /// The scheme's options (a string map).
    pub scheme_options: Option<Value>,
    /// The current secret.
    #[serde(skip)]
    pub secret: Encrypted<String>,
    /// The previous secret, during a rotation's grace.
    #[serde(skip)]
    pub previous_secret: Option<Encrypted<String>>,
    /// When the previous secret stops signing.
    pub previous_secret_expires_at: Option<Timestamp>,
    /// When the secret last changed.
    pub secret_rotated_at: Option<Timestamp>,
    /// The subscriptions.
    pub event_types: Value,
    /// Custom headers (an encrypted string map).
    #[serde(skip)]
    pub headers: Option<Encrypted<Value>>,
    /// Attempts a minute (unlimited when unset).
    pub rate_limit_per_minute: Option<i64>,
    /// Whether it receives deliveries.
    #[default]
    pub enabled: bool,
    /// When it was disabled.
    pub disabled_at: Option<Timestamp>,
    /// Why it was disabled.
    pub disabled_reason: Option<DisableReason>,
    /// Failed deliveries in a row.
    #[default]
    pub consecutive_failures: i64,
    /// The last success.
    pub last_success_at: Option<Timestamp>,
    /// The last failure.
    pub last_failure_at: Option<Timestamp>,
    /// Created.
    pub created_at: Option<Timestamp>,
    /// Updated.
    pub updated_at: Option<Timestamp>,
    /// Soft-deleted.
    pub deleted_at: Option<Timestamp>,
}

impl OutboundEndpoint {
    /// Rows that aren't soft-deleted.
    pub fn not_trashed() -> Builder<Self> {
        Self::query().filter(Self::deleted_at.is_null())
    }

    /// Whether it subscribes to `event_type`.
    #[must_use]
    pub fn subscribes_to(&self, event_type: &str) -> bool {
        crate::support::event_types::matches(&self.subscriptions(), event_type)
    }

    /// The subscriptions.
    #[must_use]
    pub fn subscriptions(&self) -> Vec<String> {
        super::string_list(Some(&self.event_types))
    }

    /// The secrets that sign right now.
    #[must_use]
    pub fn active_secrets(&self) -> Vec<String> {
        super::active_secrets(
            Some(self.secret.as_str()),
            self.previous_secret.as_deref().map(String::as_str),
            self.previous_secret_expires_at,
        )
    }

    /// The scheme options.
    #[must_use]
    pub fn options(&self) -> Vec<(String, String)> {
        super::string_map(self.scheme_options.as_ref())
    }

    /// The custom headers.
    #[must_use]
    pub fn custom_headers(&self) -> Vec<(String, String)> {
        super::string_map(self.headers.as_deref())
    }

    /// The owner, when it has one.
    #[must_use]
    pub fn owner(&self) -> Option<ModelRef> {
        super::owner(self.owner_type.as_deref(), self.owner_id)
    }

    /// Whether it is soft-deleted.
    #[must_use]
    pub const fn trashed(&self) -> bool {
        self.deleted_at.is_some()
    }
}

/// The factory of [`OutboundEndpoint`] rows.
#[factory(OutboundEndpoint)]
pub struct OutboundEndpointFactory;

impl OutboundEndpointFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<OutboundEndpoint> {
        let config = crate::config::WebhooksConfig::current();
        create!(OutboundEndpoint {
            owner_type: None::<String>,
            owner_id: None::<crate::ids::OwnerKey>,
            name: Some(format!("Receiver {}", fake.word())),
            description: None::<String>,
            url: "https://hooks.example.com/in",
            url_host: "hooks.example.com",
            signature_scheme: "default",
            secret: crate::support::secrets::generate(&config).unwrap_or_default(),
            event_types: json!(["*"]),
            enabled: true,
            consecutive_failures: 0_i64,
        })
    }
}
