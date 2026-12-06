//! The package settings (`WEBHOOKS_*`, the PHP twin's `config/webhooks.php`).
//!
//! Every value comes from the environment. A list is comma separated; a blank value means "not
//! set", so the default applies. The PHP twin's class maps (schemes, handlers, the sanitizer, the
//! owner resource) are code in Rust: [`crate::schemes()`], [`crate::handlers()`], a
//! [`PayloadSanitizer`](crate::PayloadSanitizer) bound in the container and a
//! `RenderReference` for the `webhooks.owner` role.

use laravel::config::Section;
use laravel::context::Context;
use package_toolkit_for_rust_laravel::config::{ConfigError, Ranged};
use regex::Regex;

use crate::enums::DuplicateResponse;

/// The retry sweep frequencies `WEBHOOKS_SCHEDULE_RETRY` accepts.
pub const RETRY_FREQUENCIES: [&str; 3] = ["everyMinute", "everyTwoMinutes", "everyFiveMinutes"];

/// The prune frequencies `WEBHOOKS_SCHEDULE_PRUNE` accepts.
pub const PRUNE_FREQUENCIES: [&str; 3] = ["hourly", "daily", "weekly"];

// One switch per PHP config flag: the twin's settings, one to one.
#[allow(clippy::struct_excessive_bools)]
/// The package's settings, read from the environment.
#[derive(Clone, Debug, Section)]
pub struct WebhooksConfig {
    /// Run the package migrations (`WEBHOOKS_RUN_MIGRATIONS`); off when the host copies them.
    #[env("WEBHOOKS_RUN_MIGRATIONS", default = true)]
    pub run_migrations: bool,
    /// The owners' key type (`WEBHOOKS_KEY_TYPE`): `bigint`, `uuid` or `ulid`, the one the build
    /// stores ([`crate::owner_key_type`]; the `uuid-keys` / `ulid-keys` features).
    #[env("WEBHOOKS_KEY_TYPE", default = "bigint")]
    pub key_type: String,
    /// The package's own key type (`WEBHOOKS_PRIMARY_KEY_TYPE`): `bigint`, `uuid` or `ulid`, the one
    /// the build stores ([`crate::primary_key_type`]; the `uuid-ids` / `ulid-ids` features).
    #[env("WEBHOOKS_PRIMARY_KEY_TYPE", default = "bigint")]
    pub primary_key_type: String,
    /// The application name, for the default `User-Agent` (`APP_NAME`).
    #[env("APP_NAME", default = "")]
    pub app_name: String,

    /// The queue connection (`WEBHOOKS_QUEUE_CONNECTION`; blank = the default connection).
    #[env("WEBHOOKS_QUEUE_CONNECTION", default = "")]
    pub queue_connection: String,
    /// The queue both directions use unless set apart (`WEBHOOKS_QUEUE_NAME`).
    #[env("WEBHOOKS_QUEUE_NAME", default = "")]
    pub queue_name: String,
    /// The inbound processing queue (`WEBHOOKS_INBOUND_QUEUE`).
    #[env("WEBHOOKS_INBOUND_QUEUE", default = "")]
    pub inbound_queue: String,
    /// The outbound delivery queue (`WEBHOOKS_OUTBOUND_QUEUE`).
    #[env("WEBHOOKS_OUTBOUND_QUEUE", default = "")]
    pub outbound_queue: String,
    /// The longest delay a retry job is queued with; longer waits go to the sweep
    /// (`WEBHOOKS_QUEUE_MAX_DELAY`, 1–43200).
    #[env("WEBHOOKS_QUEUE_MAX_DELAY", default = "900")]
    pub max_delay: Ranged<1, 43_200>,

    /// Mount `POST {prefix}/{key}` (`WEBHOOKS_INBOUND_ROUTE`).
    #[env("WEBHOOKS_INBOUND_ROUTE", default = true)]
    pub route_enabled: bool,
    /// The inbound route prefix (`WEBHOOKS_INBOUND_ROUTE_PREFIX`).
    #[env("WEBHOOKS_INBOUND_ROUTE_PREFIX", default = "webhooks")]
    pub route_prefix: String,
    /// The public URL base a sender posts to, for an app behind a proxy (`WEBHOOKS_INBOUND_URL`).
    #[env("WEBHOOKS_INBOUND_URL", default = "")]
    pub url_base: String,
    /// Seconds a signed timestamp may be off (`WEBHOOKS_INBOUND_TOLERANCE`, 1–3600).
    #[env("WEBHOOKS_INBOUND_TOLERANCE", default = "300")]
    pub tolerance: Ranged<1, 3600>,
    /// The inbound body limit (`WEBHOOKS_INBOUND_MAX_PAYLOAD_BYTES`, up to the ceiling).
    #[env("WEBHOOKS_INBOUND_MAX_PAYLOAD_BYTES", default = "262144")]
    pub inbound_max_payload_bytes: Ranged<1, 67_108_864>,
    /// The highest limit an endpoint may set (`WEBHOOKS_INBOUND_MAX_PAYLOAD_BYTES_CEILING`).
    #[env("WEBHOOKS_INBOUND_MAX_PAYLOAD_BYTES_CEILING", default = "1048576")]
    pub inbound_payload_ceiling: Ranged<1, 67_108_864>,
    /// Accepted media types, `*` as a subtype wildcard (`WEBHOOKS_INBOUND_CONTENT_TYPES`).
    #[env("WEBHOOKS_INBOUND_CONTENT_TYPES", separator = ",", default = vec!["application/json".to_owned(), "application/*+json".to_owned()])]
    pub inbound_content_types: Vec<String>,
    /// How a duplicate is answered (`WEBHOOKS_INBOUND_ON_DUPLICATE`: accept or conflict).
    #[env("WEBHOOKS_INBOUND_ON_DUPLICATE", default = "accept")]
    pub on_duplicate: String,
    /// Accept an `Idempotency-Key` header as the delivery id (`WEBHOOKS_INBOUND_ACCEPT_IDEMPOTENCY_HEADER`).
    #[env("WEBHOOKS_INBOUND_ACCEPT_IDEMPOTENCY_HEADER", default = true)]
    pub accept_idempotency_header: bool,
    /// Seconds a delivery id is remembered (`WEBHOOKS_INBOUND_DEDUPE_TTL`, 60–2592000).
    #[env("WEBHOOKS_INBOUND_DEDUPE_TTL", default = "604800")]
    pub dedupe_ttl: Ranged<60, 2_592_000>,
    /// Verified deliveries per endpoint and minute (`WEBHOOKS_INBOUND_RATE_LIMIT`).
    #[env("WEBHOOKS_INBOUND_RATE_LIMIT", default = "600")]
    pub inbound_rate_limit: Ranged<1, { i64::MAX }>,
    /// Refused requests per endpoint, IP and minute (`WEBHOOKS_INBOUND_REJECTED_RATE_LIMIT`).
    #[env("WEBHOOKS_INBOUND_REJECTED_RATE_LIMIT", default = "60")]
    pub inbound_rejection_limit: Ranged<1, { i64::MAX }>,
    /// The cache store of the inbound limiters (`WEBHOOKS_INBOUND_RATE_LIMIT_STORE`; blank = default).
    #[env("WEBHOOKS_INBOUND_RATE_LIMIT_STORE", default = "")]
    pub rate_limit_cache_store: String,
    /// Request headers stored with a delivery (`WEBHOOKS_INBOUND_STORE_HEADERS`); credentials and
    /// signatures never are.
    #[env(
        "WEBHOOKS_INBOUND_STORE_HEADERS",
        separator = ",",
        default = vec!["content-type".to_owned(), "user-agent".to_owned(), "webhook-id".to_owned(), "webhook-timestamp".to_owned()]
    )]
    pub store_headers: Vec<String>,
    /// Seconds a stored but unqueued delivery waits for the sweep (`WEBHOOKS_INBOUND_REQUEUE_AFTER`).
    #[env("WEBHOOKS_INBOUND_REQUEUE_AFTER", default = "60")]
    pub inbound_requeue_after: Ranged<1, { i64::MAX }>,
    /// Tries of the inbound handler job (`WEBHOOKS_INBOUND_HANDLER_TRIES`, 1–100).
    #[env("WEBHOOKS_INBOUND_HANDLER_TRIES", default = "3")]
    pub handler_tries: Ranged<1, 100>,
    /// Seconds between handler tries (`WEBHOOKS_INBOUND_HANDLER_BACKOFF`, a list).
    #[env("WEBHOOKS_INBOUND_HANDLER_BACKOFF", separator = ",", default = vec!["10".to_owned(), "60".to_owned(), "300".to_owned()])]
    pub handler_backoff: Vec<String>,
    /// The handler job's timeout in seconds (`WEBHOOKS_INBOUND_HANDLER_TIMEOUT`, 1–86400).
    #[env("WEBHOOKS_INBOUND_HANDLER_TIMEOUT", default = "60")]
    pub handler_timeout: Ranged<1, 86_400>,

    /// Allow `http://` subscriber URLs (`WEBHOOKS_ALLOW_HTTP`).
    #[env("WEBHOOKS_ALLOW_HTTP", default = false)]
    pub allow_http: bool,
    /// Resolve and vet a subscriber URL when it is saved (`WEBHOOKS_OUTBOUND_VERIFY_ON_SAVE`).
    #[env("WEBHOOKS_OUTBOUND_VERIFY_ON_SAVE", default = true)]
    pub verify_on_save: bool,
    /// Wrap payloads in `{type, timestamp, data}` (`WEBHOOKS_OUTBOUND_ENVELOPE`).
    #[env("WEBHOOKS_OUTBOUND_ENVELOPE", default = true)]
    pub envelope: bool,
    /// The event types an endpoint may subscribe to; empty = any valid name
    /// (`WEBHOOKS_OUTBOUND_EVENT_TYPES`).
    #[env("WEBHOOKS_OUTBOUND_EVENT_TYPES", separator = ",", default = vec![])]
    pub event_types: Vec<String>,
    /// The outbound body limit (`WEBHOOKS_OUTBOUND_MAX_PAYLOAD_BYTES`).
    #[env("WEBHOOKS_OUTBOUND_MAX_PAYLOAD_BYTES", default = "262144")]
    pub outbound_max_payload_bytes: Ranged<1, 67_108_864>,
    /// Bytes of a receiver's answer kept (`WEBHOOKS_OUTBOUND_MAX_RESPONSE_BYTES`, 1–1048576).
    #[env("WEBHOOKS_OUTBOUND_MAX_RESPONSE_BYTES", default = "4096")]
    pub max_response_bytes: Ranged<1, 1_048_576>,
    /// Connect timeout in seconds (`WEBHOOKS_OUTBOUND_CONNECT_TIMEOUT`, 1–60).
    #[env("WEBHOOKS_OUTBOUND_CONNECT_TIMEOUT", default = "5")]
    pub connect_timeout: Ranged<1, 60>,
    /// The whole attempt's time budget in seconds, body included
    /// (`WEBHOOKS_OUTBOUND_TIMEOUT`, connect–300).
    #[env("WEBHOOKS_OUTBOUND_TIMEOUT", default = "10")]
    pub total_timeout: Ranged<1, 300>,
    /// Attempts per delivery series (`WEBHOOKS_OUTBOUND_MAX_ATTEMPTS`, 1–25).
    #[env("WEBHOOKS_OUTBOUND_MAX_ATTEMPTS", default = "8")]
    pub max_attempts: Ranged<1, 25>,
    /// The first retry delay (`WEBHOOKS_OUTBOUND_RETRY_BASE`, 1–86400).
    #[env("WEBHOOKS_OUTBOUND_RETRY_BASE", default = "60")]
    pub retry_base: Ranged<1, 86_400>,
    /// The growth per retry (`WEBHOOKS_OUTBOUND_RETRY_MULTIPLIER`, 1–100).
    #[env("WEBHOOKS_OUTBOUND_RETRY_MULTIPLIER", default = "4")]
    pub retry_multiplier: Ranged<1, 100>,
    /// The longest retry delay (`WEBHOOKS_OUTBOUND_RETRY_CAP`, 1–604800).
    #[env("WEBHOOKS_OUTBOUND_RETRY_CAP", default = "32400")]
    pub retry_cap: Ranged<1, 604_800>,
    /// Jitter in per mille of the delay (`WEBHOOKS_OUTBOUND_RETRY_JITTER`, 0–500).
    #[env("WEBHOOKS_OUTBOUND_RETRY_JITTER", default = "100")]
    pub jitter_permille: Ranged<0, 500>,
    /// The longest `Retry-After` honoured (`WEBHOOKS_OUTBOUND_MAX_RETRY_AFTER`, 1–604800).
    #[env("WEBHOOKS_OUTBOUND_MAX_RETRY_AFTER", default = "86400")]
    pub max_retry_after: Ranged<1, 604_800>,
    /// A fixed retry schedule in seconds, replacing the exponential one
    /// (`WEBHOOKS_OUTBOUND_RETRY_SCHEDULE`).
    #[env("WEBHOOKS_OUTBOUND_RETRY_SCHEDULE", separator = ",", default = vec![])]
    pub retry_schedule: Vec<String>,
    /// Requests per endpoint and minute (`WEBHOOKS_OUTBOUND_RATE_LIMIT`).
    #[env("WEBHOOKS_OUTBOUND_RATE_LIMIT", default = "60")]
    pub outbound_rate_limit: Ranged<1, { i64::MAX }>,
    /// Seconds an unclaimed job waits before the sweep dispatches it again
    /// (`WEBHOOKS_OUTBOUND_REQUEUE_AFTER`).
    #[env("WEBHOOKS_OUTBOUND_REQUEUE_AFTER", default = "120")]
    pub outbound_requeue_after: Ranged<1, { i64::MAX }>,
    /// Deliveries one sweep dispatches at most (`WEBHOOKS_OUTBOUND_SWEEP_BATCH`, 1–100000).
    #[env("WEBHOOKS_OUTBOUND_SWEEP_BATCH", default = "1000")]
    pub sweep_batch: Ranged<1, 100_000>,
    /// Failed deliveries in a row that disable an endpoint (`WEBHOOKS_OUTBOUND_DISABLE_AFTER`).
    #[env("WEBHOOKS_OUTBOUND_DISABLE_AFTER", default = "5")]
    pub disable_after: Ranged<1, { i64::MAX }>,
    /// Disable an endpoint that answers 410 (`WEBHOOKS_OUTBOUND_DISABLE_ON_GONE`).
    #[env("WEBHOOKS_OUTBOUND_DISABLE_ON_GONE", default = true)]
    pub disable_on_gone: bool,
    /// Follow redirects, re-vetting every hop (`WEBHOOKS_OUTBOUND_FOLLOW_REDIRECTS`).
    #[env("WEBHOOKS_OUTBOUND_FOLLOW_REDIRECTS", default = false)]
    pub follow_redirects: bool,
    /// The most redirects followed (`WEBHOOKS_OUTBOUND_MAX_REDIRECTS`, 0–10).
    #[env("WEBHOOKS_OUTBOUND_MAX_REDIRECTS", default = "3")]
    pub max_redirects: Ranged<0, 10>,
    /// Reserved header names an endpoint may still set (`WEBHOOKS_OUTBOUND_ALLOWED_HEADER_OVERRIDES`).
    #[env("WEBHOOKS_OUTBOUND_ALLOWED_HEADER_OVERRIDES", separator = ",", default = vec![])]
    pub allowed_header_overrides: Vec<String>,
    /// The `User-Agent` sent (`WEBHOOKS_USER_AGENT`; blank = `<APP_NAME> Webhooks`).
    #[env("WEBHOOKS_USER_AGENT", default = "")]
    pub user_agent: String,

    /// The SSRF guard on subscriber URLs (`WEBHOOKS_SSRF_GUARD`).
    #[env("WEBHOOKS_SSRF_GUARD", default = true)]
    pub ssrf_enabled: bool,
    /// Refuse the app's own hosts (`WEBHOOKS_SSRF_BLOCK_APP_HOSTS`).
    #[env("WEBHOOKS_SSRF_BLOCK_APP_HOSTS", default = true)]
    pub block_app_hosts: bool,
    /// The app's own host names (`WEBHOOKS_SSRF_APP_HOSTS`).
    #[env("WEBHOOKS_SSRF_APP_HOSTS", separator = ",", default = vec![])]
    pub app_hosts: Vec<String>,
    /// A strict host allowlist (`WEBHOOKS_SSRF_ALLOWED_HOSTS`).
    #[env("WEBHOOKS_SSRF_ALLOWED_HOSTS", separator = ",", default = vec![])]
    pub allowed_hosts: Vec<String>,
    /// Refused host patterns (`WEBHOOKS_SSRF_BLOCKED_HOSTS`).
    #[env("WEBHOOKS_SSRF_BLOCKED_HOSTS", separator = ",", default = vec![])]
    pub blocked_hosts: Vec<String>,
    /// Ranges allowed despite the private-range block (`WEBHOOKS_SSRF_ALLOWED_RANGES`).
    #[env("WEBHOOKS_SSRF_ALLOWED_RANGES", separator = ",", default = vec![])]
    pub allowed_ranges: Vec<String>,
    /// More refused ranges (`WEBHOOKS_SSRF_BLOCKED_RANGES`).
    #[env("WEBHOOKS_SSRF_BLOCKED_RANGES", separator = ",", default = vec![])]
    pub blocked_ranges: Vec<String>,
    /// The only ports allowed; empty = any (`WEBHOOKS_SSRF_ALLOWED_PORTS`).
    #[env("WEBHOOKS_SSRF_ALLOWED_PORTS", separator = ",", default = vec![])]
    pub allowed_ports: Vec<String>,

    /// Random bytes in a generated secret (`WEBHOOKS_SECRET_BYTES`, 24–64).
    #[env("WEBHOOKS_SECRET_BYTES", default = "32")]
    pub secret_bytes: Ranged<24, 64>,
    /// Seconds a rotated-out secret keeps working (`WEBHOOKS_SECRET_GRACE`).
    #[env("WEBHOOKS_SECRET_GRACE", default = "86400")]
    pub grace_seconds: Ranged<0, 31_536_000>,
    /// The longest grace a rotation may ask for (`WEBHOOKS_SECRET_MAX_GRACE`).
    #[env("WEBHOOKS_SECRET_MAX_GRACE", default = "604800")]
    pub max_grace_seconds: Ranged<0, 31_536_000>,

    /// Sentinel's signature profile for RFC 9421 endpoints (`WEBHOOKS_RFC9421_PROFILE`).
    #[env("WEBHOOKS_RFC9421_PROFILE", default = "default")]
    pub rfc9421_profile: String,
    /// The sentinel key id outbound RFC 9421 endpoints sign with (`WEBHOOKS_RFC9421_OUTBOUND_KEY_ID`).
    #[env("WEBHOOKS_RFC9421_OUTBOUND_KEY_ID", default = "")]
    pub rfc9421_outbound_key_id: String,

    /// Payload keys the default sanitizer redacts, case-insensitively (`WEBHOOKS_SANITIZER_REDACT_KEYS`).
    #[env(
        "WEBHOOKS_SANITIZER_REDACT_KEYS",
        separator = ",",
        default = vec!["password".to_owned(), "secret".to_owned(), "token".to_owned(), "api_key".to_owned(), "authorization".to_owned(), "card_number".to_owned(), "cvc".to_owned(), "ssn".to_owned()]
    )]
    pub redact_keys: Vec<String>,
    /// What a redacted value becomes (`WEBHOOKS_SANITIZER_REPLACEMENT`).
    #[env("WEBHOOKS_SANITIZER_REPLACEMENT", default = "[redacted]")]
    pub redact_replacement: String,

    /// Encrypt stored payloads and bodies (`WEBHOOKS_ENCRYPT_PAYLOADS`).
    #[env("WEBHOOKS_ENCRYPT_PAYLOADS", default = true)]
    pub encrypt_payloads: bool,
    /// Days a finished delivery keeps its payload (`WEBHOOKS_PAYLOAD_RETENTION_DAYS`).
    #[env("WEBHOOKS_PAYLOAD_RETENTION_DAYS", default = "30")]
    pub retention_days: Ranged<1, 36_500>,
    /// Days a finished delivery is kept at all (`WEBHOOKS_DELIVERY_RETENTION_DAYS`); `forever` (or
    /// blank in code config) keeps them. A blank or `null` environment value reads as unset (90).
    #[env("WEBHOOKS_DELIVERY_RETENTION_DAYS", default = "90")]
    pub delivery_retention_days: String,

    /// Schedule `webhooks:retry` and `webhooks:prune` (`WEBHOOKS_SCHEDULE`).
    #[env("WEBHOOKS_SCHEDULE", default = true)]
    pub schedule_enabled: bool,
    /// How often the retry sweep runs (`WEBHOOKS_SCHEDULE_RETRY`).
    #[env("WEBHOOKS_SCHEDULE_RETRY", default = "everyMinute")]
    pub retry_frequency: String,
    /// How often prune runs (`WEBHOOKS_SCHEDULE_PRUNE`).
    #[env("WEBHOOKS_SCHEDULE_PRUNE", default = "daily")]
    pub prune_frequency: String,
}

/// A retention in days; `None` for forever (blank or `forever`).
fn retention_days(value: &str) -> Option<String> {
    blank(value).filter(|days| !days.eq_ignore_ascii_case("forever"))
}

fn blank(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

fn items(list: &[String]) -> impl Iterator<Item = &str> {
    list.iter().map(|item| item.trim()).filter(|item| !item.is_empty())
}

/// A media type (`type/subtype`, `*` allowed in the subtype).
pub(crate) fn media_type(value: &str) -> bool {
    static PATTERN: std::sync::LazyLock<Option<Regex>> =
        std::sync::LazyLock::new(|| Regex::new(r"(?i)^[a-z0-9!#$&^_.+-]+/[a-z0-9!#$&^_.+*-]+$").ok());
    PATTERN.as_ref().is_some_and(|pattern| pattern.is_match(value.trim()))
}

fn integers(key: &str, list: &[String], min: i64) -> Result<Vec<i64>, ConfigError> {
    items(list)
        .map(|item| match item.parse::<i64>() {
            Ok(value) if value >= min && item.len() <= 10 => Ok(value),
            _ => Err(ConfigError::invalid(
                key,
                item,
                format!("whole numbers of at least {min}"),
            )),
        })
        .collect()
}

impl WebhooksConfig {
    /// The current settings; the defaults outside an application.
    #[must_use]
    pub fn current() -> Self {
        Context::current()
            .and_then(|_| laravel::config().get::<Self>().cloned())
            .unwrap_or_default()
    }

    /// The queue connection, `None` for the default one.
    #[must_use]
    pub fn connection(&self) -> Option<String> {
        blank(&self.queue_connection)
    }

    /// The inbound queue name, `None` for the connection's default.
    #[must_use]
    pub fn inbound_queue_name(&self) -> Option<String> {
        blank(&self.inbound_queue).or_else(|| blank(&self.queue_name))
    }

    /// The outbound queue name, `None` for the connection's default.
    #[must_use]
    pub fn outbound_queue_name(&self) -> Option<String> {
        blank(&self.outbound_queue).or_else(|| blank(&self.queue_name))
    }

    /// The route prefix without surrounding slashes.
    #[must_use]
    pub fn prefix(&self) -> String {
        self.route_prefix.trim().trim_matches('/').to_owned()
    }

    /// The public URL base without a trailing slash, when set.
    #[must_use]
    pub fn inbound_url_base(&self) -> Option<String> {
        blank(&self.url_base).map(|base| base.trim_end_matches('/').to_owned())
    }

    /// The inbound content types, lower case.
    #[must_use]
    pub fn content_types(&self) -> Vec<String> {
        items(&self.inbound_content_types)
            .map(str::to_ascii_lowercase)
            .collect()
    }

    /// How a duplicate is answered.
    #[must_use]
    pub fn duplicate_response(&self) -> DuplicateResponse {
        DuplicateResponse::from_value(self.on_duplicate.trim()).unwrap_or(DuplicateResponse::Accept)
    }

    /// The inbound limiters' cache store, `None` for the default one.
    #[must_use]
    pub fn limiter_store(&self) -> Option<String> {
        blank(&self.rate_limit_cache_store)
    }

    /// The stored request headers, lower case, never a credential or signature.
    #[must_use]
    pub fn stored_headers(&self) -> Vec<String> {
        items(&self.store_headers)
            .map(str::to_ascii_lowercase)
            .filter(|header| !crate::support::headers::secret_bearing(header))
            .collect()
    }

    /// The handler backoff in seconds (validated at boot).
    #[must_use]
    pub fn handler_backoff_seconds(&self) -> Vec<i64> {
        integers("WEBHOOKS_INBOUND_HANDLER_BACKOFF", &self.handler_backoff, 0).unwrap_or_default()
    }

    /// The configured event types (validated at boot).
    #[must_use]
    pub fn known_event_types(&self) -> Vec<String> {
        items(&self.event_types).map(str::to_owned).collect()
    }

    /// The fixed retry schedule, when set (validated at boot).
    #[must_use]
    pub fn schedule(&self) -> Option<Vec<i64>> {
        let schedule = integers("WEBHOOKS_OUTBOUND_RETRY_SCHEDULE", &self.retry_schedule, 1).unwrap_or_default();
        (!schedule.is_empty()).then_some(schedule)
    }

    /// The reserved headers an endpoint may still set, lower case.
    #[must_use]
    pub fn header_overrides(&self) -> Vec<String> {
        items(&self.allowed_header_overrides)
            .map(str::to_ascii_lowercase)
            .collect()
    }

    /// The `User-Agent` sent: the configured one, else `<APP_NAME> Webhooks`.
    #[must_use]
    pub fn agent(&self) -> String {
        if let Some(agent) = blank(&self.user_agent) {
            return agent;
        }
        let name: String = self
            .app_name
            .chars()
            .map(|character| if character.is_ascii_control() { ' ' } else { character })
            .collect();
        let name = name
            .split(' ')
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let name = if name.trim().is_empty() { "Laravel" } else { name.trim() };
        format!("{name} Webhooks")
    }

    /// The allowed ports, `None` for any (validated at boot).
    #[must_use]
    pub fn ports(&self) -> Option<Vec<u16>> {
        let ports: Vec<u16> = items(&self.allowed_ports)
            .filter_map(|port| port.parse::<u16>().ok())
            .collect();
        (!ports.is_empty()).then_some(ports)
    }

    /// A list setting's non-blank items.
    #[must_use]
    pub fn list(list: &[String]) -> Vec<String> {
        items(list).map(str::to_owned).collect()
    }

    /// The redacted keys, lower case.
    #[must_use]
    pub fn redacted_keys(&self) -> Vec<String> {
        items(&self.redact_keys).map(str::to_lowercase).collect()
    }

    /// The outbound RFC 9421 key id, when set.
    #[must_use]
    pub fn outbound_key_id(&self) -> Option<String> {
        blank(&self.rfc9421_outbound_key_id)
    }

    /// Days a finished delivery is kept, `None` for forever.
    #[must_use]
    pub fn delivery_retention(&self) -> Option<i64> {
        retention_days(&self.delivery_retention_days).and_then(|days| days.parse::<i64>().ok())
    }

    /// The inbound limit an endpoint without its own gets.
    #[must_use]
    pub fn inbound_limit(&self) -> i64 {
        self.inbound_max_payload_bytes
            .get()
            .min(self.inbound_payload_ceiling.get())
    }

    /// The key settings: PHP's spellings of the types this build stores.
    fn check_key_types(&self) -> Result<(), ConfigError> {
        for (key, value, stored, features) in [
            (
                "WEBHOOKS_KEY_TYPE",
                &self.key_type,
                crate::ids::owner_key_type(),
                "`uuid-keys` or `ulid-keys`",
            ),
            (
                "WEBHOOKS_PRIMARY_KEY_TYPE",
                &self.primary_key_type,
                crate::ids::primary_key_type(),
                "`uuid-ids` or `ulid-ids`",
            ),
        ] {
            // PHP's `KeyType::fromConfig`: case-insensitive and trimmed; blank is bigint.
            let spelled = value.trim().to_ascii_lowercase();
            let named = if spelled.is_empty() { "bigint" } else { spelled.as_str() };
            if !matches!(named, "bigint" | "uuid" | "ulid") {
                return Err(ConfigError::invalid(
                    key,
                    value,
                    "bigint, uuid or ulid (case-insensitive)",
                ));
            }
            if named != stored {
                return Err(ConfigError::invalid(
                    key,
                    value,
                    format!("this build stores `{stored}` keys (enable the {features} feature for another)"),
                ));
            }
        }
        Ok(())
    }

    /// Checks what the environment parser can't.
    ///
    /// # Errors
    ///
    /// The first invalid setting.
    pub fn validate(&self) -> Result<(), ConfigError> {
        self.check_key_types()?;
        if self.inbound_max_payload_bytes.get() > self.inbound_payload_ceiling.get() {
            return Err(ConfigError::invalid(
                "WEBHOOKS_INBOUND_MAX_PAYLOAD_BYTES",
                self.inbound_max_payload_bytes,
                format!("at most the ceiling ({})", self.inbound_payload_ceiling),
            ));
        }
        if self.total_timeout.get() < self.connect_timeout.get() {
            return Err(ConfigError::invalid(
                "WEBHOOKS_OUTBOUND_TIMEOUT",
                self.total_timeout,
                format!("at least the connect timeout ({})", self.connect_timeout),
            ));
        }
        if self.grace_seconds.get() > self.max_grace_seconds.get() {
            return Err(ConfigError::invalid(
                "WEBHOOKS_SECRET_GRACE",
                self.grace_seconds,
                format!("at most WEBHOOKS_SECRET_MAX_GRACE ({})", self.max_grace_seconds),
            ));
        }
        package_toolkit_for_rust_laravel::config::ensure_one_of(
            "WEBHOOKS_INBOUND_ON_DUPLICATE",
            self.on_duplicate.trim(),
            &["accept", "conflict"],
        )?;
        package_toolkit_for_rust_laravel::config::ensure_one_of(
            "WEBHOOKS_SCHEDULE_RETRY",
            self.retry_frequency.trim(),
            &RETRY_FREQUENCIES,
        )?;
        package_toolkit_for_rust_laravel::config::ensure_one_of(
            "WEBHOOKS_SCHEDULE_PRUNE",
            self.prune_frequency.trim(),
            &PRUNE_FREQUENCIES,
        )?;
        for content_type in items(&self.inbound_content_types) {
            if !media_type(content_type) {
                return Err(ConfigError::invalid(
                    "WEBHOOKS_INBOUND_CONTENT_TYPES",
                    content_type,
                    "media types",
                ));
            }
        }
        for event_type in items(&self.event_types) {
            if !crate::support::event_types::valid(event_type) {
                return Err(ConfigError::invalid(
                    "WEBHOOKS_OUTBOUND_EVENT_TYPES",
                    event_type,
                    "event type names",
                ));
            }
        }
        integers("WEBHOOKS_INBOUND_HANDLER_BACKOFF", &self.handler_backoff, 0)?;
        integers("WEBHOOKS_OUTBOUND_RETRY_SCHEDULE", &self.retry_schedule, 1)?;
        for port in integers("WEBHOOKS_SSRF_ALLOWED_PORTS", &self.allowed_ports, 1)? {
            if port > 65_535 {
                return Err(ConfigError::invalid(
                    "WEBHOOKS_SSRF_ALLOWED_PORTS",
                    port,
                    "ports 1–65535",
                ));
            }
        }
        if let Some(days) = retention_days(&self.delivery_retention_days)
            && !days.parse::<i64>().is_ok_and(|days| (1..=36_500).contains(&days))
        {
            return Err(ConfigError::invalid(
                "WEBHOOKS_DELIVERY_RETENTION_DAYS",
                days,
                "1–36500 days, or forever",
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use laravel::config::Env;

    use super::*;

    /// The settings from `envs`, over the key types this build stores.
    fn with(envs: &[(&str, &str)]) -> WebhooksConfig {
        let keys = [
            ("WEBHOOKS_KEY_TYPE", crate::ids::owner_key_type()),
            ("WEBHOOKS_PRIMARY_KEY_TYPE", crate::ids::primary_key_type()),
        ];
        WebhooksConfig::from_env(&Env::from_iter(
            keys.iter()
                .chain(envs)
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned())),
        ))
    }

    #[test]
    fn the_defaults_are_valid() {
        let config = with(&[]);
        assert!(config.validate().is_ok());
        assert_eq!(config.prefix(), "webhooks");
        assert_eq!(config.inbound_url_base(), None);
        assert_eq!(config.content_types(), vec!["application/json", "application/*+json"]);
        assert_eq!(config.duplicate_response(), DuplicateResponse::Accept);
        assert_eq!(config.handler_backoff_seconds(), vec![10, 60, 300]);
        assert_eq!(config.schedule(), None);
        assert_eq!(config.ports(), None);
        assert_eq!(config.delivery_retention(), Some(90));
        assert_eq!(config.outbound_key_id(), None);
        assert_eq!(config.agent(), "Laravel Webhooks");
        assert_eq!(config.connection(), None);
        assert_eq!(config.inbound_queue_name(), None);
        assert_eq!(config.outbound_queue_name(), None);
        assert_eq!(config.limiter_store(), None);
        assert_ne!(config.stored_headers(), Vec::<String>::new());
        assert_ne!(config.redacted_keys(), Vec::<String>::new());
        assert_eq!(config.inbound_limit(), 262_144);
    }

    #[test]
    fn env_strings_read_the_way_they_are_meant() {
        let config = with(&[
            ("APP_NAME", "Acme\tShop "),
            ("WEBHOOKS_INBOUND_URL", "https://hooks.app.test/in/"),
            ("WEBHOOKS_INBOUND_ROUTE_PREFIX", "/in/"),
            ("WEBHOOKS_QUEUE_CONNECTION", "redis"),
            ("WEBHOOKS_QUEUE_NAME", "hooks"),
            ("WEBHOOKS_INBOUND_QUEUE", "in"),
            ("WEBHOOKS_OUTBOUND_RETRY_SCHEDULE", "5, 10 ,"),
            ("WEBHOOKS_SSRF_ALLOWED_PORTS", "443,8443"),
            ("WEBHOOKS_RFC9421_OUTBOUND_KEY_ID", "partner"),
            ("WEBHOOKS_INBOUND_ON_DUPLICATE", "conflict"),
            ("WEBHOOKS_INBOUND_RATE_LIMIT_STORE", "redis"),
        ]);
        assert!(config.validate().is_ok());
        assert_eq!(config.agent(), "Acme Shop Webhooks");
        assert_eq!(config.inbound_url_base().as_deref(), Some("https://hooks.app.test/in"));
        assert_eq!(config.prefix(), "in");
        assert_eq!(config.connection().as_deref(), Some("redis"));
        assert_eq!(config.inbound_queue_name().as_deref(), Some("in"));
        assert_eq!(config.outbound_queue_name().as_deref(), Some("hooks"));
        assert_eq!(config.schedule(), Some(vec![5, 10]));
        assert_eq!(config.ports(), Some(vec![443, 8443]));
        assert_eq!(config.outbound_key_id().as_deref(), Some("partner"));
        assert_eq!(config.duplicate_response(), DuplicateResponse::Conflict);
        assert_eq!(config.limiter_store().as_deref(), Some("redis"));
    }

    #[test]
    fn a_blank_retention_keeps_deliveries_forever() {
        // An empty env value reads as unset (the default); code config can blank it.
        let mut config = with(&[]);
        config.delivery_retention_days = String::new();
        assert_eq!(config.delivery_retention(), None);
        assert!(config.validate().is_ok());
    }

    #[test]
    fn forever_keeps_deliveries_from_the_environment() {
        // The environment can't say blank or null (both read as unset): `forever` says it.
        for value in ["forever", " Forever "] {
            let config = with(&[("WEBHOOKS_DELIVERY_RETENTION_DAYS", value)]);
            assert_eq!(config.delivery_retention(), None, "{value}");
            assert!(config.validate().is_ok(), "{value}");
        }
    }

    #[test]
    fn the_key_types_take_the_php_spellings_of_the_builds_type() {
        let (owner, primary) = (crate::ids::owner_key_type(), crate::ids::primary_key_type());
        for (key, stored) in [("WEBHOOKS_KEY_TYPE", owner), ("WEBHOOKS_PRIMARY_KEY_TYPE", primary)] {
            // PHP's `KeyType::fromConfig`: case-insensitive, trimmed, blank is bigint.
            for spelling in [stored.to_owned(), stored.to_uppercase(), format!(" {stored} ")] {
                assert!(with(&[(key, &spelling)]).validate().is_ok(), "{key}={spelling}");
            }
            assert_eq!(with(&[(key, "")]).validate().is_ok(), stored == "bigint", "{key} blank");
            // Another real type names the feature that stores it.
            let other = if stored == "uuid" { "ulid" } else { "uuid" };
            let error = with(&[(key, other)]).validate().err().map(|error| error.to_string());
            let error = error.unwrap_or_default();
            assert!(error.contains(key) && error.contains("feature"), "{error}");
        }
    }

    #[test]
    fn invalid_settings_are_refused() {
        for envs in [
            vec![("WEBHOOKS_KEY_TYPE", "guid")],
            vec![("WEBHOOKS_PRIMARY_KEY_TYPE", "serial")],
            vec![("WEBHOOKS_INBOUND_MAX_PAYLOAD_BYTES", "2000000")],
            vec![
                ("WEBHOOKS_OUTBOUND_TIMEOUT", "2"),
                ("WEBHOOKS_OUTBOUND_CONNECT_TIMEOUT", "5"),
            ],
            vec![("WEBHOOKS_SECRET_GRACE", "900000")],
            vec![("WEBHOOKS_INBOUND_ON_DUPLICATE", "ignore")],
            vec![("WEBHOOKS_SCHEDULE_RETRY", "hourlyish")],
            vec![("WEBHOOKS_SCHEDULE_PRUNE", "never")],
            vec![("WEBHOOKS_INBOUND_CONTENT_TYPES", "not a type")],
            vec![("WEBHOOKS_OUTBOUND_EVENT_TYPES", "Bad Type")],
            vec![("WEBHOOKS_INBOUND_HANDLER_BACKOFF", "10,soon")],
            vec![("WEBHOOKS_OUTBOUND_RETRY_SCHEDULE", "0")],
            vec![("WEBHOOKS_SSRF_ALLOWED_PORTS", "70000")],
            vec![("WEBHOOKS_DELIVERY_RETENTION_DAYS", "0")],
        ] {
            assert!(with(&envs).validate().is_err(), "{envs:?}");
        }
    }
}
