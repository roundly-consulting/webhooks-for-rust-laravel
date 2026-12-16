//! The `webhooks:*` console commands, with the PHP twin's names, arguments, options and output,
//! and the schedule.

use laravel::console::{Console, command};
use laravel::container::Registrar;
use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::reference::RefKey;
use package_toolkit_for_rust_laravel::translation::{trans, trans_with};
use serde_json::{Value, json};

use crate::config::WebhooksConfig;
use crate::contract::webhooks;
use crate::data::PruneOptions;
use crate::doctor as checks;
use crate::enums::FindingLevel;
use crate::error::WebhooksError;
use crate::models::{InboundDelivery, InboundEndpoint, OutboundDelivery, OutboundEndpoint};
use crate::support::{clock, json as php_json, keys};

const SUCCESS: u8 = 0;
const FAILURE: u8 = 1;
const INVALID: u8 = 2;
const DASH: &str = "—";

fn line(key: &str) -> String {
    trans(&format!("webhooks::commands.{key}"))
}

fn line_with(key: &str, replace: &[(&str, &str)]) -> String {
    trans_with(&format!("webhooks::commands.{key}"), replace)
}

/// Schedules `webhooks:retry` and `webhooks:prune` (`WEBHOOKS_SCHEDULE_*`), each on one runner
/// and never overlapping.
pub(crate) fn schedule(app: &mut Registrar, config: &WebhooksConfig) {
    for (name, frequency) in [
        ("webhooks:retry", &config.retry_frequency),
        ("webhooks:prune", &config.prune_frequency),
    ] {
        let task = app.schedule().command(name);
        task.without_overlapping().on_one_runner();
        match frequency.trim() {
            "everyTwoMinutes" => task.every_two_minutes(),
            "everyFiveMinutes" => task.every_five_minutes(),
            "hourly" => task.hourly(),
            "weekly" => task.weekly(),
            "daily" => task.daily(),
            _ => task.every_minute(),
        };
    }
}

/// Publishes nothing (migrations and config ship in the crate) and lists the next steps.
#[command("webhooks:install")]
pub async fn install(console: &mut Console) -> laravel::Result<u8> {
    console.info(line("installed"));
    for step in ["next_migrate", "next_queue", "next_schedule"] {
        // The lines are the PHP twin's, byte for byte: its console is `php artisan`, ours `laravel`.
        console.line(format!("  • {}", line(step).replace("php artisan", "laravel")));
    }
    Ok(SUCCESS)
}

/// Checks the webhooks setup.
#[command("webhooks:doctor")]
pub async fn doctor(
    /// Print the findings as JSON.
    #[arg(long)]
    json: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let findings = checks::findings().await?;
    let failed = findings.iter().any(|finding| finding.level == FindingLevel::Error);
    let code = if failed { FAILURE } else { SUCCESS };
    if json {
        let rows: Vec<Value> = findings
            .iter()
            .map(|finding| {
                json!({
                    "level": finding.level.as_str(),
                    "check": finding.check,
                    "message": finding.message(),
                    "detail": finding.detail,
                })
            })
            .collect();
        console.line(php_json::encode(&Value::Array(rows)));
        return Ok(code);
    }
    if findings.is_empty() {
        console.info(line("doctor_ok"));
        return Ok(SUCCESS);
    }
    for finding in &findings {
        let text = match &finding.detail {
            Some(detail) => format!("{} [{detail}]", finding.message()),
            None => finding.message(),
        };
        if finding.level == FindingLevel::Error {
            console.error(text);
        } else {
            console.warn(text);
        }
    }
    Ok(code)
}

/// Prunes expired webhook payloads, deliveries and secrets.
#[command("webhooks:prune")]
pub async fn prune(
    /// Count what would be pruned, change nothing.
    #[arg(long)]
    dry_run: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let result = webhooks().await?.prune(PruneOptions { dry_run, now: None }).await?;
    let total = result.total().to_string();
    console.info(line_with(
        if result.dry_run { "pruned_dry" } else { "pruned" },
        &[("count", &total)],
    ));
    for (label, count) in [
        ("inbound payloads", result.inbound_payloads),
        ("outbound bodies", result.outbound_bodies),
        ("attempt bodies", result.attempt_bodies),
        ("inbound deliveries", result.inbound_deliveries),
        ("outbound deliveries", result.outbound_deliveries),
        ("attempts", result.attempts),
        ("expired secrets", result.expired_secrets),
        ("deleted endpoints", result.endpoints),
    ] {
        console.line(format!(
            "  {label} {} {count}",
            ".".repeat(40_usize.saturating_sub(label.len()))
        ));
    }
    Ok(SUCCESS)
}

/// Dispatches due webhook deliveries.
#[command("webhooks:retry")]
pub async fn retry(console: &mut Console) -> laravel::Result<u8> {
    let api = webhooks().await?;
    let count = api.outbound().dispatch_due().await?;
    console.info(line_with("dispatched", &[("count", &count.to_string())]));
    Ok(SUCCESS)
}

/// The endpoint id, canonical spellings only (`05` and ` 5` name no endpoint).
fn endpoint_id(id: &str) -> Option<crate::ids::WebhookId> {
    crate::ids::parse_webhook_id(id)
}

/// Rotates a webhook endpoint secret.
#[command("webhooks:rotate-secret")]
pub async fn rotate_secret(
    /// inbound or outbound.
    direction: String,
    /// The endpoint id.
    endpoint: String,
    /// Seconds the old secret keeps working.
    #[arg(long)]
    grace: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let grace_valid = grace
        .as_deref()
        .is_none_or(|grace| !grace.is_empty() && grace.bytes().all(|byte| byte.is_ascii_digit()));
    if !matches!(direction.as_str(), "inbound" | "outbound") || !grace_valid {
        console.error(line("invalid_arguments"));
        return Ok(INVALID);
    }
    let until: Option<Timestamp> = grace
        .as_deref()
        // Digits only (checked above): past i64 saturates, as PHP's `(int)` cast does, and the
        // rotation refuses it as too long; never the default grace.
        .map(|grace| grace.parse::<i64>().unwrap_or(i64::MAX))
        .map(|grace| clock::plus(clock::now(), grace));
    let api = webhooks().await?;
    let id = endpoint_id(&endpoint).unwrap_or_else(crate::ids::unmatched_id);
    let rotated = if direction == "inbound" {
        match api.inbound().find(id).await {
            Ok(mut found) => api.inbound().rotate_secret(&mut found, until, None).await,
            Err(error) => Err(error),
        }
    } else {
        match api.outbound().find(id).await {
            Ok(mut found) => api.outbound().rotate_secret(&mut found, until).await,
            Err(error) => Err(error),
        }
    };
    match rotated {
        Ok(rotated) => {
            console.info(line_with("rotated", &[("until", &clock::zulu(rotated.grace_ends_at))]));
            console.line(&rotated.secret);
            Ok(SUCCESS)
        }
        Err(WebhooksError::EndpointNotFound) => {
            console.error(line("endpoint_not_found"));
            Ok(FAILURE)
        }
        Err(error @ (WebhooksError::GraceInThePast | WebhooksError::GraceTooLong { .. })) => {
            console.error(error.to_string());
            Ok(FAILURE)
        }
        Err(error) => Err(error.into()),
    }
}

/// Redelivers an outbound webhook, or every failed delivery of an endpoint.
#[command("webhooks:redeliver")]
pub async fn redeliver(
    /// The delivery id (msg_…).
    delivery: Option<String>,
    /// Redeliver every failed delivery of this outbound endpoint id.
    #[arg(long)]
    endpoint: Option<String>,
    /// With --endpoint: only deliveries created since this date/time.
    #[arg(long)]
    since: Option<String>,
    /// With --endpoint: the deliveries a disable cancelled too.
    #[arg(long)]
    cancelled: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let api = webhooks().await?;
    if let Some(endpoint) = endpoint.filter(|endpoint| !endpoint.is_empty()) {
        let since = match since.as_deref().filter(|since| !since.is_empty()) {
            None => None,
            Some(since) => {
                if let Some(moment) = parse_moment(since) {
                    Some(moment)
                } else {
                    console.error(line("invalid_since"));
                    return Ok(FAILURE);
                }
            }
        };
        let Ok(found) = api
            .outbound()
            .find(endpoint_id(&endpoint).unwrap_or_else(crate::ids::unmatched_id))
            .await
        else {
            console.error(line("endpoint_not_found"));
            return Ok(FAILURE);
        };
        return match api.outbound().redeliver_failed(&found, since, cancelled).await {
            Ok(result) => {
                console.info(line_with(
                    "redelivered_bulk",
                    &[
                        ("queued", &result.queued.to_string()),
                        ("skipped", &result.skipped_pruned.to_string()),
                    ],
                ));
                Ok(SUCCESS)
            }
            Err(error @ WebhooksError::EndpointDisabled) => {
                console.error(error.to_string());
                Ok(FAILURE)
            }
            Err(error) => Err(error.into()),
        };
    }
    let Some(id) = delivery.filter(|id| !id.is_empty()) else {
        console.error(line("redeliver_arguments"));
        return Ok(FAILURE);
    };
    let id = id.strip_prefix(keys::ID_PREFIX).unwrap_or(&id).to_owned();
    let found = api
        .outbound()
        .deliveries(None)
        .await?
        .filter(OutboundDelivery::public_id.eq(id))
        .first()
        .await?;
    let Some(found) = found else {
        console.error(line("delivery_not_found"));
        return Ok(FAILURE);
    };
    match api.outbound().redeliver(found).await {
        Ok(_) => {
            console.info(line("redelivered"));
            Ok(SUCCESS)
        }
        Err(
            error @ (WebhooksError::DeliveryInProgress
            | WebhooksError::PayloadPruned
            | WebhooksError::EndpointDisabled
            | WebhooksError::EndpointNotFound),
        ) => {
            console.error(error.to_string());
            Ok(FAILURE)
        }
        Err(error) => Err(error.into()),
    }
}

/// A `--since` value: a date (`2026-11-08`), a date-time (`2026-11-08 12:00:00`, `T` allowed) in
/// UTC, or an RFC 3339 instant.
fn parse_moment(text: &str) -> Option<Timestamp> {
    let text = text.trim();
    let instant = text.replacen(' ', "T", 1);
    [text.to_owned(), format!("{instant}Z"), format!("{instant}T00:00:00Z")]
        .iter()
        .find_map(|candidate| candidate.parse::<Timestamp>().ok())
}

/// Replays an inbound webhook.
#[command("webhooks:replay")]
pub async fn replay(
    /// The delivery id.
    delivery: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let api = webhooks().await?;
    let found = api
        .inbound()
        .deliveries(None)
        .await?
        .filter(InboundDelivery::public_id.eq(delivery))
        .first()
        .await?;
    let Some(found) = found else {
        console.error(line("delivery_not_found"));
        return Ok(FAILURE);
    };
    match api.inbound().replay(found).await {
        Ok(_) => {
            console.info(line("replayed"));
            Ok(SUCCESS)
        }
        Err(
            error
            @ (WebhooksError::DeliveryInProgress | WebhooksError::PayloadPruned | WebhooksError::EndpointNotFound),
        ) => {
            console.error(error.to_string());
            Ok(FAILURE)
        }
        Err(error) => Err(error.into()),
    }
}

fn owner_label(kind: Option<&str>, id: Option<crate::ids::OwnerKey>) -> String {
    match (kind, id) {
        (Some(kind), Some(id)) => format!("{kind}:{id}"),
        _ => DASH.to_owned(),
    }
}

/// Lists the webhook endpoints.
#[command("webhooks:endpoints")]
pub async fn endpoints(
    /// Only this owner's endpoints, as "morph:id".
    #[arg(long)]
    owner: Option<String>,
    console: &mut Console,
) -> laravel::Result<u8> {
    let mut scope: Option<(String, crate::ids::OwnerKey)> = None;
    if let Some(owner) = owner.filter(|owner| !owner.is_empty()) {
        let parsed = owner
            .rsplit_once(':')
            .filter(|(kind, id)| !kind.is_empty() && !id.is_empty())
            .and_then(|(kind, id)| {
                crate::ids::parse_owner_key(&RefKey::String(id.to_owned())).map(|id| (kind.to_owned(), id))
            });
        let Some(parsed) = parsed else {
            console.error(line("invalid_owner"));
            return Ok(INVALID);
        };
        scope = Some(parsed);
    }
    let mut inbound = InboundEndpoint::not_trashed();
    let mut outbound = OutboundEndpoint::not_trashed();
    if let Some((kind, id)) = &scope {
        inbound = inbound
            .filter(InboundEndpoint::owner_type.eq(kind.as_str()))
            .filter(InboundEndpoint::owner_id.eq(*id));
        outbound = outbound
            .filter(OutboundEndpoint::owner_type.eq(kind.as_str()))
            .filter(OutboundEndpoint::owner_id.eq(*id));
    }
    let yes_no = |flag: bool| if flag { "yes" } else { "no" }.to_owned();
    let mut rows: Vec<[String; 8]> = Vec::new();
    for endpoint in inbound.order_by(InboundEndpoint::id).get().await? {
        rows.push([
            "inbound".to_owned(),
            endpoint.id.to_string(),
            endpoint.name.clone().unwrap_or_default(),
            owner_label(endpoint.owner_type.as_deref(), endpoint.owner_id),
            format!("/{}", endpoint.url_key),
            endpoint.signature_scheme.clone(),
            endpoint.handler.clone().unwrap_or_else(|| DASH.to_owned()),
            yes_no(endpoint.enabled),
        ]);
    }
    for endpoint in outbound.order_by(OutboundEndpoint::id).get().await? {
        rows.push([
            "outbound".to_owned(),
            endpoint.id.to_string(),
            endpoint.name.clone().unwrap_or_default(),
            owner_label(endpoint.owner_type.as_deref(), endpoint.owner_id),
            endpoint.url_host.clone(),
            endpoint.signature_scheme.clone(),
            endpoint.subscriptions().join(", "),
            yes_no(endpoint.enabled),
        ]);
    }
    if rows.is_empty() {
        console.info(line("no_endpoints"));
        return Ok(SUCCESS);
    }
    console.table(
        [
            "direction",
            "id",
            "name",
            "owner",
            "where",
            "scheme",
            "handler / events",
            "enabled",
        ],
        rows,
    );
    Ok(SUCCESS)
}

/// Enables a webhook endpoint.
#[command("webhooks:enable")]
pub async fn enable(
    /// inbound or outbound.
    direction: String,
    /// The endpoint id.
    endpoint: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    if !matches!(direction.as_str(), "inbound" | "outbound") {
        console.error(line("invalid_direction"));
        return Ok(INVALID);
    }
    let api = webhooks().await?;
    let id = endpoint_id(&endpoint).unwrap_or_else(crate::ids::unmatched_id);
    let enabled = if direction == "inbound" {
        match api.inbound().find(id).await {
            Ok(found) => api.inbound().enable(found).await.map(|_| ()),
            Err(error) => Err(error),
        }
    } else {
        match api.outbound().find(id).await {
            Ok(found) => api.outbound().enable(found).await.map(|_| ()),
            Err(error) => Err(error),
        }
    };
    match enabled {
        Ok(()) => {
            console.info(line("enabled"));
            Ok(SUCCESS)
        }
        Err(WebhooksError::EndpointNotFound) => {
            console.error(line("endpoint_not_found"));
            Ok(FAILURE)
        }
        Err(error) => Err(error.into()),
    }
}

/// Sends a test event to an outbound webhook endpoint.
#[command("webhooks:ping")]
pub async fn ping(
    /// The outbound endpoint id.
    endpoint: String,
    console: &mut Console,
) -> laravel::Result<u8> {
    let api = webhooks().await?;
    let pinged = match api
        .outbound()
        .find(endpoint_id(&endpoint).unwrap_or_else(crate::ids::unmatched_id))
        .await
    {
        Ok(found) => api.outbound().ping(&found).await,
        Err(error) => Err(error),
    };
    match pinged {
        Ok(delivery) => {
            console.info(line_with("pinged", &[("id", &delivery.webhook_id())]));
            Ok(SUCCESS)
        }
        Err(WebhooksError::EndpointNotFound) => {
            console.error(line("endpoint_not_found"));
            Ok(FAILURE)
        }
        Err(WebhooksError::EndpointDisabled) => {
            console.error(line("endpoint_disabled"));
            Ok(FAILURE)
        }
        Err(error) => Err(error.into()),
    }
}

const RECIPES: [(&str, &str, &str); 3] = [
    ("github", "GitHubScheme", include_str!("../stubs/scheme.github.rs.stub")),
    ("stripe", "StripeScheme", include_str!("../stubs/scheme.stripe.rs.stub")),
    ("blank", "WebhookScheme", include_str!("../stubs/scheme.blank.rs.stub")),
];

/// `GitHubScheme` → `git_hub_scheme`.
fn snake(name: &str) -> String {
    let mut snake = String::new();
    for (index, character) in name.chars().enumerate() {
        if character.is_ascii_uppercase() {
            if index > 0 {
                snake.push('_');
            }
            snake.push(character.to_ascii_lowercase());
        } else {
            snake.push(character);
        }
    }
    snake
}

/// `my-scheme` / `my_scheme` / `myScheme` → `MyScheme`.
fn studly(name: &str) -> String {
    name.split(|character: char| character == '-' || character == '_' || character.is_whitespace())
        .filter(|part| !part.is_empty())
        .map(|part| {
            let mut characters = part.chars();
            characters
                .next()
                .map_or_default(|first| first.to_ascii_uppercase().to_string() + characters.as_str())
        })
        .collect()
}

/// Creates a webhook signature scheme from a recipe, in `src/webhooks/schemes/`.
#[command("webhooks:make-scheme")]
pub async fn make_scheme(
    /// github, stripe or blank.
    #[arg(default_value = "blank")]
    recipe: String,
    /// The struct name (`GitHubScheme`, `StripeScheme`, `WebhookScheme` by default).
    name: Option<String>,
    /// Overwrite an existing file.
    #[arg(long)]
    force: bool,
    console: &mut Console,
) -> laravel::Result<u8> {
    let Some((_, default_name, stub)) = RECIPES.iter().find(|(known, _, _)| *known == recipe) else {
        console.error(line("invalid_recipe"));
        return Ok(INVALID);
    };
    let class = name
        .filter(|name| !name.is_empty())
        .map_or_else(|| (*default_name).to_owned(), |name| studly(&name));
    let valid = class.chars().next().is_some_and(|first| first.is_ascii_uppercase())
        && class
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_');
    if !valid {
        console.error(line("invalid_recipe"));
        return Ok(INVALID);
    }
    let relative = std::path::Path::new("src/webhooks/schemes").join(format!("{}.rs", snake(&class)));
    let shown = relative.display().to_string();
    // Under the application's root (`APP_BASE_PATH`), as `make:migration` writes.
    let path = laravel::config().app.base_path.join(&relative);
    if tokio::fs::try_exists(&path).await.unwrap_or(false) && !force {
        console.error(line_with("scheme_exists", &[("path", &shown)]));
        return Ok(FAILURE);
    }
    if let Some(parent) = path.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    tokio::fs::write(&path, stub.replace("{{ class }}", &class)).await?;
    console.info(line_with("scheme_created", &[("path", &shown), ("scheme", &class)]));
    Ok(SUCCESS)
}
