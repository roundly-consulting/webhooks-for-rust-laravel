//! The test application, the host fixture (a `Team`, morph name `Team` as in the PHP contract
//! scenario) and a local HTTP server that plays the receiver.

#![allow(dead_code, clippy::missing_panics_doc)]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use http_client_rate_limits_for_rust_laravel::HttpClientRateLimitsServiceProvider;
use laravel::foundation::ApplicationBuilder;
use laravel::model::model;
use laravel::testing::prelude::*;
use laravel::time::Timestamp;
use package_toolkit_for_rust_laravel::reference::ModelRef;
use safe_fetch_for_rust_laravel::{SafeFetchApi, SafeFetchFake, SafeFetchServiceProvider};
use sentinel_for_rust_laravel::SentinelServiceProvider;
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use webhooks_for_rust_laravel::data::{CreateInboundEndpoint, CreateOutboundEndpoint};
use webhooks_for_rust_laravel::models::{InboundEndpoint, OutboundEndpoint};
use webhooks_for_rust_laravel::{HasWebhooks, WebhooksServiceProvider, webhooks};

laravel::db::migrations!(pub fn fixture_migrations = "tests/migrations");

pub const DIR: &str = env!("CARGO_MANIFEST_DIR");

pub const APP_KEY: &str = "base64:ISIjJCUmJygpKissLS4vMDEyMzQ1Njc4OTo7PD0+P0A=";

/// An id no row holds, in this build's key type.
pub const MISSING_ID: &str = if cfg!(feature = "uuid-ids") {
    "0193b6a2-6f1e-7c3a-9d2b-4c5e6f708192"
} else if cfg!(feature = "ulid-ids") {
    "01HZY3M5Q8V2N4K6R9T0W1X2Y3"
} else {
    "999"
};

/// 2026-11-08T12:00:00Z, the contract scenario's "now".
pub const NOW: i64 = 1_794_139_200;

#[model(table = "teams", morph = "Team")]
pub struct Team {
    pub id: webhooks_for_rust_laravel::OwnerKey,
    #[default]
    pub name: String,
    pub created_at: Option<Timestamp>,
    pub updated_at: Option<Timestamp>,
}

impl HasWebhooks for Team {}

pub async fn team(name: &str) -> laravel::Result<Team> {
    Team::create().name(name.to_owned()).await
}

pub fn owner(team: &Team) -> ModelRef {
    ModelRef::of(team)
}

pub fn now() -> Timestamp {
    Timestamp::from_second(NOW).unwrap()
}

/// The database the tests run on: `DB_CONNECTION` / `DATABASE_URL`, in-memory SQLite otherwise.
pub fn database() -> Vec<(String, String)> {
    vec![
        (
            "DB_CONNECTION".to_owned(),
            std::env::var("DB_CONNECTION").unwrap_or_else(|_| "sqlite".to_owned()),
        ),
        (
            "DATABASE_URL".to_owned(),
            std::env::var("DATABASE_URL").unwrap_or_else(|_| "sqlite::memory:".to_owned()),
        ),
    ]
}

/// Whether sentinel's key owners take this build's endpoint ids, so an `rfc9421` key can be bound
/// to an endpoint (sentinel's `*-actor-keys` feature matching `*-ids`).
pub fn sentinel_binds_endpoints() -> bool {
    sentinel_for_rust_laravel::actor_key_type() == webhooks_for_rust_laravel::primary_key_type()
}

pub fn on_postgres() -> bool {
    std::env::var("DB_CONNECTION").is_ok_and(|driver| driver == "pgsql")
}

pub fn on_mysql() -> bool {
    std::env::var("DB_CONNECTION").is_ok_and(|driver| driver == "mysql")
}

/// The test application on a database of its own (`webhooks_<name>`) without the per-test
/// transaction, for a test that runs DDL: MySQL commits the test's transaction (and its
/// savepoints) at the first DDL statement. Start the test with `migrate:fresh --force`. The other
/// drivers keep [`create`]'s per-test transaction.
pub fn create_for_ddl(name: &str) -> Application {
    if !on_mysql() {
        return create();
    }
    let url = std::env::var("DATABASE_URL").unwrap_or_default();
    let url = match url.rfind('/') {
        Some(slash) => format!("{}/webhooks_{name}", &url[..slash]),
        None => url,
    };
    base(&[("DATABASE_URL", &url)]).create()
}

/// The test application with extra environment, on the configured database itself.
fn base(envs: &[(&str, &str)]) -> ApplicationBuilder {
    let mut all = database();
    all.extend([
        ("APP_KEY".to_owned(), APP_KEY.to_owned()),
        ("WEBHOOKS_ALLOW_HTTP".to_owned(), "true".to_owned()),
        ("WEBHOOKS_SSRF_ALLOWED_RANGES".to_owned(), "127.0.0.1/32".to_owned()),
        ("WEBHOOKS_OUTBOUND_RETRY_JITTER".to_owned(), "0".to_owned()),
        // The key types this build stores (`uuid-keys` / `ulid-keys`, `uuid-ids` / `ulid-ids`).
        (
            "WEBHOOKS_KEY_TYPE".to_owned(),
            webhooks_for_rust_laravel::owner_key_type().to_owned(),
        ),
        (
            "WEBHOOKS_PRIMARY_KEY_TYPE".to_owned(),
            webhooks_for_rust_laravel::primary_key_type().to_owned(),
        ),
        (
            "SENTINEL_ACTOR_KEY_TYPE".to_owned(),
            sentinel_for_rust_laravel::actor_key_type().to_owned(),
        ),
    ]);
    all.extend(envs.iter().map(|(key, value)| ((*key).to_owned(), (*value).to_owned())));
    testing_for_rust_laravel::app::configure(DIR, WebhooksServiceProvider)
        .with_providers(|providers| {
            providers.add(SentinelServiceProvider);
            providers.add(HttpClientRateLimitsServiceProvider);
            providers.add(SafeFetchServiceProvider);
        })
        .with_envs(all)
        .with_migrations(fixture_migrations())
}

/// The test application with extra environment.
pub fn configure_with(envs: &[(&str, &str)]) -> ApplicationBuilder {
    base(envs).refresh_database()
}

pub fn configure() -> ApplicationBuilder {
    configure_with(&[])
}

pub fn create() -> Application {
    configure().create()
}

pub fn golden(name: &str) -> Value {
    testing_for_rust_laravel::goldens::json(DIR, &format!("contract/{name}"))
}

/// A safe-fetch fake whose DNS pins `local.test` and `other.test` to the loopback address, real
/// requests allowed (to the local server); `hooks.example.com` resolves to a public address.
pub fn local_fake(app: &Application) -> Arc<SafeFetchFake> {
    let fake = Arc::new(SafeFetchFake::new());
    fake.dns()
        .resolve("local.test", ["127.0.0.1"])
        .resolve("other.test", ["127.0.0.1"]);
    fake.allow_real_requests();
    app.swap_as(fake.clone() as Arc<dyn SafeFetchApi>);
    fake
}

/// An inbound endpoint with the `default` scheme and its secret.
pub async fn inbound(handler: Option<&str>) -> laravel::Result<(InboundEndpoint, String)> {
    let mut input = CreateInboundEndpoint::new().name("Billing");
    if let Some(handler) = handler {
        input = input.handler(handler);
    }
    let created = webhooks().await?.inbound().create(input).await?;
    Ok((created.endpoint, created.secret))
}

/// An outbound endpoint for `url`, subscribed to everything.
pub async fn outbound(url: &str) -> laravel::Result<OutboundEndpoint> {
    let created = webhooks()
        .await?
        .outbound()
        .create(CreateOutboundEndpoint::new(url).events(["*"]))
        .await?;
    Ok(created.endpoint)
}

pub fn status(code: u16) -> Answer {
    Answer::Plain(code, Vec::new(), b"nope".to_vec())
}

/// A request the local server got.
#[derive(Debug, Clone)]
pub struct Seen {
    pub method: String,
    pub path: String,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

/// What the local server answers for a path.
#[derive(Debug, Clone)]
pub enum Answer {
    /// A status, headers and a body, the connection closed after it.
    Plain(u16, Vec<(String, String)>, Vec<u8>),
    /// A head, then the body chunks with a pause before each.
    Slow(Vec<(String, String)>, Vec<Vec<u8>>, Duration),
    /// Bytes that are no HTTP answer.
    Garbage,
}

/// A local HTTP/1.1 server answering by path, recording every request.
pub struct Server {
    pub port: u16,
    pub seen: Arc<Mutex<Vec<Seen>>>,
}

impl Server {
    pub async fn start(routes: Vec<(&str, Answer)>) -> Self {
        let routes: Vec<(String, Answer)> = routes
            .into_iter()
            .map(|(path, answer)| (path.to_owned(), answer))
            .collect();
        Self::start_with(move |_| routes).await
    }

    /// A server whose routes need its port (a redirect to another origin on it).
    pub async fn start_with(routes: impl FnOnce(u16) -> Vec<(String, Answer)>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let routes = routes(port);
        let seen: Arc<Mutex<Vec<Seen>>> = Arc::default();
        let routes: Arc<HashMap<String, Answer>> = Arc::new(routes.into_iter().collect());
        let recorded = seen.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let routes = routes.clone();
                let recorded = recorded.clone();
                tokio::spawn(async move {
                    let Some(request) = read_request(&mut socket).await else {
                        return;
                    };
                    let answer = routes
                        .get(&request.path)
                        .cloned()
                        .unwrap_or_else(|| Answer::Plain(404, Vec::new(), b"missing".to_vec()));
                    recorded.lock().unwrap().push(request);
                    match answer {
                        Answer::Plain(status, headers, body) => {
                            let mut head = format!("HTTP/1.1 {status} X\r\nconnection: close\r\n");
                            if !headers
                                .iter()
                                .any(|(name, _)| name.eq_ignore_ascii_case("content-length"))
                            {
                                let _ = write!(head, "content-length: {}\r\n", body.len());
                            }
                            for (name, value) in headers {
                                let _ = write!(head, "{name}: {value}\r\n");
                            }
                            head.push_str("\r\n");
                            let _ = socket.write_all(head.as_bytes()).await;
                            let _ = socket.write_all(&body).await;
                        }
                        Answer::Slow(headers, chunks, pause) => {
                            let mut head =
                                "HTTP/1.1 200 OK\r\nconnection: close\r\ntransfer-encoding: chunked\r\n".to_owned();
                            for (name, value) in headers {
                                let _ = write!(head, "{name}: {value}\r\n");
                            }
                            head.push_str("\r\n");
                            let _ = socket.write_all(head.as_bytes()).await;
                            for chunk in chunks {
                                tokio::time::sleep(pause).await;
                                let _ = socket.write_all(format!("{:x}\r\n", chunk.len()).as_bytes()).await;
                                let _ = socket.write_all(&chunk).await;
                                let _ = socket.write_all(b"\r\n").await;
                                let _ = socket.flush().await;
                            }
                            let _ = socket.write_all(b"0\r\n\r\n").await;
                        }
                        Answer::Garbage => {
                            let _ = socket.write_all(b"NOT HTTP AT ALL\r\n\r\n").await;
                        }
                    }
                    let _ = socket.shutdown().await;
                });
            }
        });
        Self { port, seen }
    }

    /// `http://local.test:<port><path>`.
    pub fn url(&self, path: &str) -> String {
        format!("http://local.test:{}{path}", self.port)
    }

    /// `http://other.test:<port><path>`, another origin on the same server.
    pub fn other(&self, path: &str) -> String {
        format!("http://other.test:{}{path}", self.port)
    }

    pub fn seen(&self) -> Vec<Seen> {
        self.seen.lock().unwrap().clone()
    }
}

async fn read_request(socket: &mut tokio::net::TcpStream) -> Option<Seen> {
    let mut buffer = Vec::new();
    let mut chunk = [0_u8; 4096];
    let head_end = loop {
        let read = socket.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(at) = buffer.windows(4).position(|window| window == b"\r\n\r\n") {
            break at + 4;
        }
    };
    let head = String::from_utf8_lossy(&buffer[..head_end]).into_owned();
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_owned();
    let path = first.next()?.to_owned();
    let headers: HashMap<String, String> = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_owned()))
        .collect();
    let length: usize = headers
        .get("content-length")
        .and_then(|length| length.parse().ok())
        .unwrap_or(0);
    let mut body = buffer[head_end..].to_vec();
    while body.len() < length {
        let read = socket.read(&mut chunk).await.ok()?;
        if read == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..read]);
    }
    Some(Seen {
        method,
        path,
        headers,
        body,
    })
}

/// A redirect answer.
pub fn redirect(status: u16, location: &str) -> Answer {
    Answer::Plain(
        status,
        vec![("location".to_owned(), location.to_owned())],
        b"redirect body".to_vec(),
    )
}

/// A 200 answer with `body`.
pub fn ok(body: &str) -> Answer {
    Answer::Plain(
        200,
        vec![("content-type".to_owned(), "text/plain".to_owned())],
        body.as_bytes().to_vec(),
    )
}

/// Runs one attempt of the delivery's queued job (the queue is faked, so nothing ran yet).
pub async fn attempt(
    app: &Application,
    id: webhooks_for_rust_laravel::WebhookId,
) -> laravel::Result<webhooks_for_rust_laravel::models::OutboundDelivery> {
    use webhooks_for_rust_laravel::DeliverWebhook;
    use webhooks_for_rust_laravel::models::OutboundDelivery;
    let delivery = OutboundDelivery::query()
        .filter(OutboundDelivery::id.eq(id))
        .first()
        .await?
        .unwrap();
    let token = delivery.dispatch_token.clone().unwrap_or_default();
    app.job(DeliverWebhook {
        delivery_id: id,
        dispatch_token: token,
    })
    .await;
    Ok(OutboundDelivery::query()
        .filter(OutboundDelivery::id.eq(id))
        .first()
        .await?
        .unwrap())
}

/// A slow answer: headers, then `chunks` after `pause` each.
pub fn slow(chunks: usize, pause: Duration) -> Answer {
    Answer::Slow(Vec::new(), vec![b"x".to_vec(); chunks], pause)
}

pub const PARTNER_SECRET: &str = "base64:cGFydG5lci1zaGFyZWQtc2VjcmV0LTMyLWJ5dGVzLWxvbmctZm9yLWhtYWM=";

/// The app with a `partner` signing ring (config driver) as sentinel's outbound ring: what a
/// sender holds. The receiver's verify-only copy is imported per test, bound to an endpoint.
pub fn create_signing() -> Application {
    create_signing_with(&[])
}

/// [`create_signing`] with extra env values.
pub fn create_signing_with(envs: &[(&str, &str)]) -> Application {
    use package_toolkit_for_rust_laravel::config::Secret;
    use sentinel_for_rust_laravel::{RingConfig, SentinelConfig};
    configure_with(envs)
        .with_config(|config, _| {
            let sentinel = config.section_mut::<SentinelConfig>();
            let mut partner = RingConfig::new("config");
            partner.key_id = Some("partner".to_owned());
            partner.algorithm = sentinel_for_rust_laravel::enums::Algorithm::HmacSha256;
            partner.key = Some(Secret::new(PARTNER_SECRET));
            sentinel.rings.0.insert("partner".to_owned(), partner);
            sentinel.outbound.ring = "partner".to_owned();
        })
        .create()
}

/// Posts a signed request the way a sender does.
pub async fn send(
    app: &Application,
    request: webhooks_for_rust_laravel::testing::SignedWebhookRequest,
) -> laravel::Result<laravel::testing::TestResponse> {
    let data = request.to_request().await?;
    let mut call = app.post(data.path());
    for (name, value) in &data.headers {
        call = call.header(name.as_str(), value.as_str());
    }
    Ok(call.body(data.body).await)
}

/// Posts `body` to `path` with `headers` (no signature unless given).
pub async fn raw(
    app: &Application,
    path: &str,
    body: &str,
    headers: &[(&str, &str)],
) -> laravel::testing::TestResponse {
    let mut call = app.post(path);
    for (name, value) in headers {
        call = call.header(name, *value);
    }
    call.body(body.to_owned()).await
}

/// A scheme that accepts anything and reports the (unsigned) id from `header`, if any.
#[derive(Debug)]
pub struct Unsigned(pub Option<&'static str>);

#[webhooks_for_rust_laravel::async_trait]
impl webhooks_for_rust_laravel::schemes::SignatureScheme for Unsigned {
    async fn verify(
        &self,
        request: &webhooks_for_rust_laravel::schemes::IncomingWebhook,
        _secrets: &webhooks_for_rust_laravel::schemes::EndpointSecrets,
    ) -> Result<webhooks_for_rust_laravel::schemes::VerifiedWebhook, webhooks_for_rust_laravel::WebhooksError> {
        Ok(webhooks_for_rust_laravel::schemes::VerifiedWebhook::new(
            self.0.and_then(|header| request.header(header)).map(str::to_owned),
            None,
            None,
            false,
            webhooks_for_rust_laravel::enums::SecretSlot::Current,
        ))
    }
}

/// An inbound endpoint on the scheme `name`.
pub async fn inbound_on(scheme: &str) -> laravel::Result<InboundEndpoint> {
    Ok(webhooks()
        .await?
        .inbound()
        .create(CreateInboundEndpoint::new().scheme(scheme))
        .await?
        .endpoint)
}

/// A fake resolver for `hooks.example.com` (a public address), so creating an endpoint for it
/// never needs the network.
pub fn example_dns(app: &Application) -> Arc<SafeFetchFake> {
    let fake = Arc::new(SafeFetchFake::new());
    fake.dns()
        .resolve("hooks.example.com", ["93.184.215.14"])
        .resolve("local.test", ["127.0.0.1"]);
    app.swap_as(fake.clone() as Arc<dyn SafeFetchApi>);
    fake
}

pub const EXAMPLE: &str = "https://hooks.example.com/in";
