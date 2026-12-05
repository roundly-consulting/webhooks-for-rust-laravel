//! The inbound route, its responses and the endpoint URLs.

use laravel::context::Context;
use laravel::http::middleware::LimitBody;
use laravel::http::{Request, Response};
use laravel::routing::{Params, Router};
use serde_json::json;

use crate::config::WebhooksConfig;
use crate::contract::webhooks;

/// Mounts `POST {prefix}/{key}` on `route`. The provider mounts it (`WEBHOOKS_INBOUND_ROUTE`);
/// with the route off, a host mounts it itself, inside its own group to add middleware or a
/// domain. Never inside the `web` group: its session and CSRF check refuse every sender (419).
///
/// The route reads its body without the framework's 2 MB limit: the pipeline reads at most the
/// endpoint's own limit and answers a larger body with its problem JSON (and `WebhookRejected`).
///
/// ```no_run
/// laravel::Application::configure().with_routing(|routing, _| {
///     routing.routes(|route| webhooks_for_rust_laravel::http::mount(route, "hooks"));
/// });
/// ```
pub fn mount(route: &mut Router, prefix: &str) {
    let prefix = prefix.trim().trim_matches('/');
    let path = if prefix.is_empty() {
        "/{key}".to_owned()
    } else {
        format!("/{prefix}/{{key}}")
    };
    route.post(&path, receive).middleware(LimitBody::none());
}

/// The inbound handler: the whole pipeline, then one of its responses.
///
/// # Errors
///
/// A database, cache or queue failure (every refusal is a response).
pub async fn receive(
    Params(key): Params<String>,
    request: laravel::axum::extract::Request,
) -> laravel::Result<Response> {
    // The raw request: the framework's `Request` extractor would decode (and refuse) a JSON
    // body before the pipeline reads its exact bytes, as the PHP twin's route never does.
    Ok(webhooks()
        .await?
        .inbound()
        .receive(&key, Request::from_http(request))
        .await?)
}

/// The public URL of an inbound endpoint: `WEBHOOKS_INBOUND_URL` + `/{key}`, else the
/// application's URL + `{prefix}/{key}` (outside an application: the path alone).
pub(crate) fn inbound_url(key: &str) -> String {
    let config = WebhooksConfig::current();
    if let Some(base) = config.inbound_url_base() {
        return format!("{base}/{key}");
    }
    let prefix = config.prefix();
    let path = if prefix.is_empty() {
        format!("/{key}")
    } else {
        format!("/{prefix}/{key}")
    };
    if Context::current().is_some() {
        laravel::url::to(&path)
    } else {
        path
    }
}

/// The pipeline's JSON answers, encoded as the PHP twin's `JsonResponse` encodes them.
pub(crate) mod problem {
    use super::{Response, json};
    use crate::enums::RejectionReason;
    use crate::support::json::encode_response;

    fn respond(status: u16, content_type: &str, body: String, headers: &[(&str, String)]) -> Response {
        let mut builder = http::Response::builder()
            .status(status)
            .header("content-type", content_type);
        for (name, value) in headers {
            builder = builder.header(*name, value.as_str());
        }
        match builder.body(body.into()) {
            Ok(response) => Response::from_http(response),
            Err(_) => Response::from_http(http::Response::new(String::new().into())),
        }
    }

    /// An RFC 9457 problem: `{"title", "status", "code"}`, `application/problem+json`.
    pub(crate) fn response(reason: RejectionReason, headers: &[(&str, String)], status: Option<u16>) -> Response {
        let code = reason.public_code();
        let key = format!("webhooks::problems.{code}");
        let title = package_toolkit_for_rust_laravel::translation::trans(&key);
        let title = if title == key { code.to_owned() } else { title };
        let status = status.unwrap_or_else(|| reason.status());
        let body = encode_response(&json!({ "title": title, "status": status, "code": code }));
        respond(status, "application/problem+json", body, headers)
    }

    /// `202 {"status": "accepted", "id": …}`.
    pub(crate) fn accepted(id: &str) -> Response {
        let body = encode_response(&json!({ "status": "accepted", "id": id }));
        respond(202, "application/json", body, &[])
    }

    /// `200 {"status": "duplicate"}`.
    pub(crate) fn duplicate() -> Response {
        respond(
            200,
            "application/json",
            encode_response(&json!({ "status": "duplicate" })),
            &[],
        )
    }
}
