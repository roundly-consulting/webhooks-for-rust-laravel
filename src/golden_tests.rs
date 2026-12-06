//! The PHP twin's contract fixtures (`tests/goldens/contract/*.json`, copied byte-identical by
//! `./parity.sh`) against the crate's internals, vector by vector.

use std::sync::Arc;

use http_body_util::BodyExt;
use http_client_rate_limits_for_rust_laravel::FixedRandomizer;
use laravel::config::Env;
use serde_json::Value;

use crate::config::WebhooksConfig;
use crate::enums::{RejectionReason, SecretEncoding};
use crate::error::WebhooksError;
use crate::sanitizer::KeyRedactingSanitizer;
use crate::support::backoff::Backoff;
use crate::support::{body, event_types, headers, json, keys, secrets};

fn golden(name: &str) -> Value {
    let path = format!("{}/tests/goldens/contract/{name}", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn config(envs: &[(&str, String)]) -> WebhooksConfig {
    WebhooksConfig::from_env(&Env::from_iter(envs.iter().map(|(key, value)| (*key, value.as_str()))))
}

fn lang() {
    package_toolkit_for_rust_laravel::translation::register(crate::NAMESPACE, &crate::provider::LANG);
}

fn base64(text: &str) -> Vec<u8> {
    if text.is_empty() {
        return Vec::new();
    }
    crypto_for_rust_laravel::codec::base64::decode(text).unwrap()
}

fn list(value: &Value) -> Vec<String> {
    value
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item.as_str().unwrap().to_owned())
        .collect()
}

fn pairs(value: &Value) -> Vec<(String, String)> {
    match value {
        Value::Object(map) => map
            .iter()
            .map(|(name, value)| (name.clone(), value.as_str().unwrap().to_owned()))
            .collect(),
        _ => Vec::new(),
    }
}

#[test]
fn backoff_follows_the_php_vectors() {
    let fixture = golden("backoff.json");
    for vector in fixture["vectors"].as_array().unwrap() {
        let mut envs = Vec::new();
        for (key, value) in fixture["configs"][vector["config"].as_str().unwrap()]
            .as_object()
            .into_iter()
            .flatten()
        {
            let env = match key.as_str() {
                "webhooks.outbound.retry.schedule" => "WEBHOOKS_OUTBOUND_RETRY_SCHEDULE",
                "webhooks.outbound.retry.jitter_permille" => "WEBHOOKS_OUTBOUND_RETRY_JITTER",
                "webhooks.outbound.retry.base" => "WEBHOOKS_OUTBOUND_RETRY_BASE",
                "webhooks.outbound.retry.multiplier" => "WEBHOOKS_OUTBOUND_RETRY_MULTIPLIER",
                "webhooks.outbound.retry.cap" => "WEBHOOKS_OUTBOUND_RETRY_CAP",
                "webhooks.outbound.retry.max_retry_after" => "WEBHOOKS_OUTBOUND_MAX_RETRY_AFTER",
                other => panic!("unmapped config {other}"),
            };
            let value = match value {
                Value::Array(items) => items.iter().map(ToString::to_string).collect::<Vec<_>>().join(","),
                other => other.to_string(),
            };
            envs.push((env, value));
        }
        let config = config(&envs);
        let backoff = Backoff::with(Arc::new(FixedRandomizer(vector["jitter"].as_i64().unwrap())));
        let delay = backoff.delay(
            &config,
            vector["attempt"].as_i64().unwrap(),
            vector["retry_after"].as_i64(),
        );
        assert_eq!(delay, vector["delay"].as_i64().unwrap(), "{vector}");
    }
}

#[test]
fn errors_read_as_the_php_messages() {
    lang();
    let fixture = golden("errors.json");
    let long = |letter: char| letter.to_string().repeat(300);
    let cases: Vec<(&str, WebhooksError)> = vec![
        ("delivery_in_progress", WebhooksError::DeliveryInProgress),
        ("endpoint_disabled", WebhooksError::EndpointDisabled),
        (
            "endpoint_not_subscribed",
            WebhooksError::EndpointNotSubscribed {
                event_type: "invoice.paid".into(),
            },
        ),
        ("endpoint_not_found", WebhooksError::EndpointNotFound),
        ("invalid_url", WebhooksError::InvalidUrl),
        ("invalid_header", WebhooksError::InvalidHeader { why: "reserved" }),
        ("invalid_event_types", WebhooksError::InvalidEventTypes),
        ("invalid_secret", WebhooksError::InvalidSecret),
        (
            "scheme_cannot_sign",
            WebhooksError::SchemeCannotSign { name: "github".into() },
        ),
        (
            "invalid_option",
            WebhooksError::InvalidOption {
                option: "id_header".into(),
            },
        ),
        (
            "event_type_malformed",
            WebhooksError::MalformedEventType {
                event_type: "Bad Type".into(),
            },
        ),
        (
            "event_type_malformed_long",
            WebhooksError::MalformedEventType { event_type: long('a') },
        ),
        (
            "event_type_unknown",
            WebhooksError::UnknownEventType {
                event_type: "invoice.void".into(),
            },
        ),
        ("payload_pruned", WebhooksError::PayloadPruned),
        (
            "payload_too_large",
            WebhooksError::PayloadTooLarge {
                bytes: 300_000,
                limit: 262_144,
            },
        ),
        ("grace_too_long", WebhooksError::GraceTooLong { seconds: 604_800 }),
        ("grace_in_the_past", WebhooksError::GraceInThePast),
        ("signing_unavailable", WebhooksError::SigningUnavailable),
        (
            "unknown_handler",
            WebhooksError::UnknownHandler {
                alias: "billing".into(),
            },
        ),
        (
            "unknown_handler_long",
            WebhooksError::UnknownHandler { alias: long('h') },
        ),
        ("unknown_scheme", WebhooksError::UnknownScheme { name: "github".into() }),
        ("unknown_scheme_long", WebhooksError::UnknownScheme { name: long('s') }),
        (
            "signature_rejected",
            WebhooksError::rejected(RejectionReason::StaleTimestamp),
        ),
    ];
    // PHP's `notAHandler` / `notAScheme` refuse a configured class of the wrong type; Rust's
    // registries take typed values, so those two can't happen.
    assert_eq!(cases.len() + 2, fixture.as_object().unwrap().len());
    for (key, error) in cases {
        assert_eq!(error.to_string(), fixture[key].as_str().unwrap(), "{key}");
    }
}

#[test]
fn idempotency_keys_headers_and_nonces_follow_php() {
    let fixture = golden("idempotency-keys.json");
    for vector in fixture["keys"].as_array().unwrap() {
        assert_eq!(
            keys::normalised(vector["key"].as_str()),
            vector["normalised"].as_str().map(str::to_owned),
            "{vector}"
        );
    }
    for vector in fixture["headers"].as_array().unwrap() {
        assert_eq!(
            keys::header_key(vector["header"].as_str().unwrap()),
            vector["key"].as_str().unwrap(),
            "{vector}"
        );
    }
    for vector in fixture["nonces"].as_array().unwrap() {
        assert_eq!(
            keys::nonces(vector["signature_input"].as_str().unwrap()),
            list(&vector["nonces"]),
            "{vector}"
        );
    }
}

#[test]
fn outbound_bodies_public_ids_and_the_ping_follow_php() {
    let fixture = golden("outbound-messages.json");
    let now: laravel::time::Timestamp = fixture["now"].as_str().unwrap().parse().unwrap();
    let event_type = fixture["event_type"].as_str().unwrap();
    for vector in fixture["bodies"].as_array().unwrap() {
        let payload = json::decode_stored(vector["payload"].as_str().unwrap().as_bytes()).unwrap();
        let enveloped = crate::support::outbound::encode_at(event_type, payload, &config(&[]), now).unwrap();
        assert_eq!(enveloped, vector["enveloped"].as_str().unwrap(), "{}", vector["name"]);
    }
    let ping =
        crate::support::outbound::encode_at("webhook.ping", serde_json::json!({"ping": true}), &config(&[]), now)
            .unwrap();
    assert_eq!(ping, fixture["ping"].as_str().unwrap());
    // The PHP vectors key endpoints by integer; string-keyed builds pin the spelling in `keys`.
    #[cfg(not(any(feature = "ulid-ids", feature = "uuid-ids")))]
    for vector in fixture["public_ids"].as_array().unwrap() {
        let id = keys::public_id(vector["endpoint"].as_i64().unwrap(), vector["id"].as_str()).unwrap();
        assert_eq!(id, vector["public_id"].as_str().unwrap(), "{vector}");
    }
}

#[test]
fn bare_bodies_follow_php() {
    let fixture = golden("outbound-messages.json");
    let bare = config(&[("WEBHOOKS_OUTBOUND_ENVELOPE", "false".to_owned())]);
    for vector in fixture["bodies"].as_array().unwrap() {
        let payload = json::decode_stored(vector["payload"].as_str().unwrap().as_bytes()).unwrap();
        let body =
            crate::support::outbound::encode_at("invoice.paid", payload, &bare, laravel::time::Timestamp::UNIX_EPOCH)
                .unwrap();
        // Without an envelope the payload is the body.
        assert_eq!(body, vector["payload"].as_str().unwrap(), "{}", vector["name"]);
    }
}

async fn read(response: laravel::http::Response) -> (u16, String, String, Option<String>) {
    let response = response.into_http();
    let status = response.status().as_u16();
    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let retry_after = response
        .headers()
        .get("retry-after")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        content_type,
        String::from_utf8(bytes.to_vec()).unwrap(),
        retry_after,
    )
}

#[tokio::test]
async fn problems_are_the_php_bodies() {
    use crate::http::problem;
    lang();
    let fixture = golden("problems.json");
    for vector in fixture["problems"].as_array().unwrap() {
        let reason = match vector["reason"].as_str().unwrap() {
            "endpoint_disabled" => RejectionReason::NotFound,
            other => RejectionReason::from_value(other).unwrap_or_else(|| panic!("no reason {other}")),
        };
        let (status, content_type, body, _) = read(problem::response(reason, &[], None)).await;
        assert_eq!(u64::from(status), vector["status"].as_u64().unwrap(), "{vector}");
        assert_eq!(content_type, vector["content_type"].as_str().unwrap());
        assert_eq!(body, vector["body"].as_str().unwrap(), "{vector}");
    }
    let limited = &fixture["rate_limited"];
    let (status, _, body, retry_after) = read(problem::response(
        RejectionReason::RateLimited,
        &[("retry-after", "17".to_owned())],
        None,
    ))
    .await;
    assert_eq!(
        (u64::from(status), body.as_str(), retry_after.as_deref()),
        (
            limited["status"].as_u64().unwrap(),
            limited["body"].as_str().unwrap(),
            limited["retry_after"].as_str()
        )
    );
    let missing = &fixture["missing_id_400"];
    let (status, _, body, _) = read(problem::response(RejectionReason::MissingId, &[], Some(400))).await;
    assert_eq!(
        (u64::from(status), body.as_str()),
        (missing["status"].as_u64().unwrap(), missing["body"].as_str().unwrap())
    );
    let (status, _, body, _) = read(problem::accepted("01JCDEF0000000000000000000")).await;
    assert_eq!(
        (u64::from(status), body.as_str()),
        (
            fixture["accepted"]["status"].as_u64().unwrap(),
            fixture["accepted"]["body"].as_str().unwrap()
        )
    );
    let (status, _, body, _) = read(problem::duplicate()).await;
    assert_eq!(
        (u64::from(status), body.as_str()),
        (
            fixture["duplicate"]["status"].as_u64().unwrap(),
            fixture["duplicate"]["body"].as_str().unwrap()
        )
    );
}

#[test]
fn header_rules_follow_php() {
    lang();
    let fixture = golden("rules.json");
    for vector in fixture["headers"].as_array().unwrap() {
        let config = config(&[
            (
                "WEBHOOKS_OUTBOUND_ALLOWED_HEADER_OVERRIDES",
                list(&vector["overrides"]).join(","),
            ),
            ("WEBHOOKS_SSRF_GUARD", vector["ssrf"].as_bool().unwrap().to_string()),
        ]);
        let input = pairs(&vector["input"]);
        match (headers::validate(&input, &config), vector["result"].get("headers")) {
            (Ok(valid), Some(expected)) => assert_eq!(valid, pairs(expected), "{}", vector["name"]),
            (Err(error), None) => assert_eq!(
                error.to_string(),
                vector["result"]["error"].as_str().unwrap(),
                "{}",
                vector["name"]
            ),
            (other, _) => panic!("{}: {other:?}", vector["name"]),
        }
        assert_eq!(
            headers::sendable(&input, &config),
            pairs(&vector["sendable"]),
            "{}",
            vector["name"]
        );
    }
    for vector in fixture["secret_bearing"].as_array().unwrap() {
        assert_eq!(
            headers::secret_bearing(vector["name"].as_str().unwrap()),
            vector["secret_bearing"].as_bool().unwrap(),
            "{vector}"
        );
    }
}

#[test]
fn event_type_rules_follow_php() {
    let fixture = golden("rules.json");
    for vector in fixture["event_types"].as_array().unwrap() {
        assert_eq!(
            event_types::valid(vector["type"].as_str().unwrap()),
            vector["valid"].as_bool().unwrap(),
            "{vector}"
        );
    }
    for vector in fixture["subscriptions"].as_array().unwrap() {
        // A non-string entry (PHP's `[42]`) can't reach the typed Rust API.
        let Some(input) = vector["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item.as_str().map(str::to_owned))
            .collect::<Option<Vec<String>>>()
        else {
            continue;
        };
        match (event_types::subscriptions(input), vector["result"].get("list")) {
            (Ok(valid), Some(expected)) => assert_eq!(valid, list(expected), "{vector}"),
            (Err(_), None) => {}
            (other, _) => panic!("{vector}: {other:?}"),
        }
    }
    for vector in fixture["matches"].as_array().unwrap() {
        let subscriptions = list(&vector["subscriptions"]);
        assert_eq!(
            event_types::matches(&subscriptions, vector["type"].as_str().unwrap()),
            vector["matches"].as_bool().unwrap(),
            "{vector}"
        );
    }
    for vector in fixture["url_keys"].as_array().unwrap() {
        assert_eq!(
            keys::valid_url_key(vector["key"].as_str().unwrap()),
            vector["valid"].as_bool().unwrap(),
            "{vector}"
        );
    }
}

#[test]
fn the_sanitizer_body_reader_and_decoder_follow_php() {
    let fixture = golden("rules.json");
    let sanitizer = &fixture["sanitizer"];
    let redact = list(&sanitizer["redact_keys"]);
    for vector in sanitizer["cases"].as_array().unwrap() {
        let payload = json::decode_stored(vector["payload"].as_str().unwrap().as_bytes()).unwrap();
        let redacted = KeyRedactingSanitizer::redact(payload, &redact, sanitizer["replacement"].as_str().unwrap());
        assert_eq!(
            json::encode(&redacted),
            vector["sanitized"].as_str().unwrap(),
            "{vector}"
        );
    }
    for vector in fixture["body_reader"].as_array().unwrap() {
        let bytes = base64(vector["base64"].as_str().unwrap());
        let cap = usize::try_from(vector["cap"].as_u64().unwrap()).unwrap();
        let read = &bytes[..bytes.len().min(cap + 1)];
        let (text, truncated) = body::excerpt(read, cap, false);
        assert_eq!(text.as_deref(), vector["text"].as_str(), "{}", vector["base64"]);
        assert_eq!(truncated, vector["truncated"].as_bool().unwrap());
    }
    for vector in fixture["decode"].as_array().unwrap() {
        let decoded = json::decode(&base64(vector["base64"].as_str().unwrap()));
        assert_eq!(
            decoded.map(|value| json::encode(&value)).as_deref(),
            vector["stored"].as_str(),
            "{vector}"
        );
    }
}

#[test]
fn content_types_follow_php() {
    let fixture = golden("rules.json");
    let config = config(&[]);
    for vector in fixture["content_types"].as_array().unwrap() {
        let allowed = match &vector["allowed"] {
            Value::Null => config.content_types(),
            allowed => list(allowed),
        };
        // The PHP fixture builds its request with `Request::create()`, which sends a form
        // content type when none is given.
        let header = vector["content_type"]
            .as_str()
            .unwrap_or("application/x-www-form-urlencoded");
        let accepted = crate::actions::inbound::accepts_content_type(Some(header), &allowed);
        assert_eq!(accepted, vector["accepted"].as_bool().unwrap(), "{vector}");
    }
}

#[test]
fn secrets_follow_php() {
    let fixture = golden("secrets.json");
    let encoding = |name: &str| match name {
        "standard_webhooks" => SecretEncoding::StandardWebhooks,
        _ => SecretEncoding::Raw,
    };
    for vector in fixture["key_bytes"].as_array().unwrap() {
        let bytes = secrets::key_bytes(
            vector["input"].as_str().unwrap(),
            encoding(vector["encoding"].as_str().unwrap()),
        );
        let hex = bytes.map(crypto_for_rust_laravel::codec::hex::encode);
        assert_eq!(hex.as_deref(), vector["hex"].as_str(), "{vector}");
    }
    for vector in fixture["imported"].as_array().unwrap() {
        let accepted = secrets::imported(
            vector["input"].as_str().unwrap(),
            encoding(vector["encoding"].as_str().unwrap()),
        )
        .is_ok();
        assert_eq!(accepted, vector["accepted"].as_bool().unwrap(), "{vector}");
    }
}
