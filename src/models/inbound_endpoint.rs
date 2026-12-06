//! The `webhook_inbound_endpoints` row: where one sender posts.

use laravel::crypt::Encrypted;
use laravel::db::Builder;
use laravel::model::{Faker, IntoCreate, create, factory, model};
use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use serde_json::Value;

use crate::enums::DisableReason;

/// Where one sender posts: an unguessable URL key, the secret(s) it signs with, the scheme and
/// the handler alias its deliveries go to. The secrets are encrypted and never serialised.
#[model(table = "webhook_inbound_endpoints")]
pub struct InboundEndpoint {
    /// The key.
    pub id: crate::ids::WebhookId,
    /// The owner's morph name.
    pub owner_type: Option<String>,
    /// The owner's key.
    pub owner_id: Option<crate::ids::OwnerKey>,
    /// A label.
    pub name: Option<String>,
    /// The URL key (`/webhooks/in/{url_key}`).
    pub url_key: String,
    /// The signature scheme.
    #[default]
    pub signature_scheme: String,
    /// The scheme's options (a string map).
    pub scheme_options: Option<Value>,
    /// The current secret.
    #[serde(skip)]
    pub secret: Option<Encrypted<String>>,
    /// The previous secret, during a rotation's grace.
    #[serde(skip)]
    pub previous_secret: Option<Encrypted<String>>,
    /// When the previous secret stops verifying.
    pub previous_secret_expires_at: Option<Timestamp>,
    /// When the secret last changed.
    pub secret_rotated_at: Option<Timestamp>,
    /// The handler alias.
    pub handler: Option<String>,
    /// Verified deliveries a minute (else the config's).
    pub rate_limit_per_minute: Option<i64>,
    /// The body limit (else the config's).
    pub max_payload_bytes: Option<i64>,
    /// Accepted content types (else the config's).
    pub allowed_content_types: Option<Value>,
    /// The timestamp tolerance (else the config's).
    pub tolerance_seconds: Option<i64>,
    /// Whether it accepts deliveries.
    #[default]
    pub enabled: bool,
    /// When it was disabled.
    pub disabled_at: Option<Timestamp>,
    /// Why it was disabled.
    pub disabled_reason: Option<DisableReason>,
    /// When the last delivery arrived.
    pub last_received_at: Option<Timestamp>,
    /// Created.
    pub created_at: Option<Timestamp>,
    /// Updated.
    pub updated_at: Option<Timestamp>,
    /// Soft-deleted.
    pub deleted_at: Option<Timestamp>,
}

impl InboundEndpoint {
    /// Rows that aren't soft-deleted.
    pub fn not_trashed() -> Builder<Self> {
        Self::query().filter(Self::deleted_at.is_null())
    }

    /// The URL a sender posts to.
    #[must_use]
    pub fn url(&self) -> String {
        crate::http::inbound_url(&self.url_key)
    }

    /// The secrets that verify right now.
    #[must_use]
    pub fn active_secrets(&self) -> Vec<String> {
        super::active_secrets(
            self.secret.as_deref().map(String::as_str),
            self.previous_secret.as_deref().map(String::as_str),
            self.previous_secret_expires_at,
        )
    }

    /// The scheme options.
    #[must_use]
    pub fn options(&self) -> Vec<(String, String)> {
        super::string_map(self.scheme_options.as_ref())
    }

    /// The endpoint's own content types, when it has them.
    #[must_use]
    pub fn content_types(&self) -> Option<Vec<String>> {
        self.allowed_content_types
            .as_ref()
            .map(|types| super::string_list(Some(types)))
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

/// The factory of [`InboundEndpoint`] rows.
#[factory(InboundEndpoint)]
pub struct InboundEndpointFactory;

impl InboundEndpointFactory {
    fn definition(fake: &mut Faker) -> impl IntoCreate<InboundEndpoint> {
        let config = crate::config::WebhooksConfig::current();
        create!(InboundEndpoint {
            owner_type: None::<String>,
            owner_id: None::<crate::ids::OwnerKey>,
            name: Some(format!("Sender {}", fake.word())),
            url_key: crate::support::keys::url_key().unwrap_or_default(),
            signature_scheme: "default",
            secret: Some(crate::support::secrets::generate(&config).unwrap_or_default()),
            enabled: true,
        })
    }
}
