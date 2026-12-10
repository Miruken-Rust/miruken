//! The http client (Go's `api/http.Router`): [`HttpRouter`] sends
//! [`Routed`] messages whose route is an `http://` or `https://` url to a miruken
//! [server](crate::server::router).
//!
//! ```no_run
//! # use miruken::api::Routed;
//! # async fn run(ctx: miruken::Context) -> Result<(), miruken::Error> {
//! # struct GetQuote;
//! // POST http://quotes.example/api/process {"payload": {"@type": .., ..}}
//! let routed = Routed::new(GetQuote, "http://quotes.example/api");
//! let quote = ctx.send_routed(&routed).await?.await?;
//!
//! // POST http://quotes.example/api/publish
//! ctx.publish(&routed).await?;
//! # Ok(())
//! # }
//! ```
//!
//! **Process or publish.** A routed message that is *sent* (`send`, `send_routed`,
//! `post`) goes to `<route>/process`; one that is *published* (`publish`) goes to
//! `<route>/publish`, as in Go, which decides by `HandleContext.Greedy`. Handler
//! methods can't see that flag, so the router's binding carries a private filter, after
//! the [`Routes`] filter, that sees it and posts published messages itself. Inside a
//! [batch](miruken::Composer::batch) the `Routes` filter groups messages into one
//! `ConcurrentBatch` per route (sent to `/process`; published ones travel wrapped in
//! `Published`), so the router only sends single messages.
//!
//! **Responses.** A 2xx response's `{"payload": ..}` is decoded polymorphically (no
//! payload, or `{}`, is `()`). A 415 is [`Error::NotHandled`], as in Go. Any other
//! status decodes the error payload: Go's `json.Outcome` becomes [`Error::Validation`]
//! and `json.Error` an [`Error::Failed`] holding a
//! [`RemoteError`](miruken::api::json::RemoteError); a body that can't be decoded is an
//! `Error::Failed` holding an [`HttpError`]. Transport failures are `Error::Failed`
//! holding the `reqwest::Error`.
//!
//! As with every route, outside a batch a failure is returned by `send_routed` itself;
//! inside one, by the `Deferred`.
//!
//! Requests go through `reqwest`, so they must run inside a tokio runtime.

use std::fmt;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use miruken::api::json::Json;
use miruken::api::{Routed, Routes};
use miruken::{handler, Composer, Error, Filter, HandleContext, Instance, Next, Outcome};
use reqwest::header::CONTENT_TYPE;
use reqwest::StatusCode;
use serde_json::Value;

const APPLICATION_JSON: &str = "application/json";
const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Options for [`HttpRouter`] (Go's `http.Options`). Store them in the context to
/// apply them: `ctx.store(HttpOptions::new().timeout(..))`.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
#[must_use]
pub struct HttpOptions {
    /// The path, relative to the route, that sent messages are posted to
    /// (default `process`).
    pub process_path: Option<String>,
    /// The path, relative to the route, that published messages are posted to
    /// (default `publish`).
    pub publish_path: Option<String>,
    /// The timeout of each request (default 30 seconds).
    pub timeout: Option<Duration>,
}

impl HttpOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn process_path(mut self, path: impl Into<String>) -> Self {
        self.process_path = Some(path.into());
        self
    }

    pub fn publish_path(mut self, path: impl Into<String>) -> Self {
        self.publish_path = Some(path.into());
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }
}

/// A non-2xx response whose body isn't an error payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpError {
    pub status: u16,
    /// The response body as text.
    pub body: String,
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let reason = StatusCode::from_u16(self.status)
            .ok()
            .and_then(|s| s.canonical_reason())
            .unwrap_or("");
        write!(f, "http {} {reason}", self.status)?;
        if !self.body.is_empty() {
            write!(f, ": {}", self.body)?;
        }
        Ok(())
    }
}

impl std::error::Error for HttpError {}

/// Routes messages to `http`/`https` routes (Go's `http.Router`). Installed by
/// [`Feature`](crate::Feature). See the [module docs](self).
#[derive(Debug, Default)]
pub struct HttpRouter;

#[handler]
impl HttpRouter {
    #[handles]
    #[skip_filters]
    #[filter(instance = Routes::schemes(["http", "https"]))]
    #[filter(instance = Publishes)]
    async fn route(
        routed: &Routed,
        composer: Composer,
        options: Option<Arc<HttpOptions>>,
    ) -> Result<Instance, Error> {
        post(routed, &composer, options.as_deref(), false).await
    }
}

/// Posts published (greedy) routed messages to the publish path; sent ones go on to
/// [`HttpRouter::route`]. Runs after `Routes`, so batched messages never reach it.
#[derive(Debug)]
struct Publishes;

impl Filter for Publishes {
    fn order(&self) -> i32 {
        1
    }

    fn required(&self) -> bool {
        true
    }

    async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        let Some(routed) = ctx.callback.input::<Routed>().filter(|_| ctx.greedy) else {
            return next.pipe().await;
        };
        let options = ctx.composer.resolve::<HttpOptions>().await?;
        let response = post(routed, ctx.composer, options.as_deref(), true).await?;
        Ok(Outcome::Value(response))
    }
}

fn client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .timeout(DEFAULT_TIMEOUT)
            .build()
            .unwrap_or_default()
    })
}

/// `route` and `path` joined with one `/` (Go's `url.JoinPath`).
fn resource_uri(route: &str, path: &str) -> String {
    format!(
        "{}/{}",
        route.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

async fn post(
    routed: &Routed,
    composer: &Composer,
    options: Option<&HttpOptions>,
    publish: bool,
) -> Result<Instance, Error> {
    let path = match (publish, options) {
        (
            true,
            Some(HttpOptions {
                publish_path: Some(path),
                ..
            }),
        ) => path.as_str(),
        (true, _) => "publish",
        (
            false,
            Some(HttpOptions {
                process_path: Some(path),
                ..
            }),
        ) => path.as_str(),
        (false, _) => "process",
    };
    let json = Json::new(composer);
    let body = json.encode_message(&routed.message).await?;
    let mut request = client()
        .post(resource_uri(&routed.route, path))
        .header(CONTENT_TYPE, APPLICATION_JSON)
        .body(body);
    if let Some(timeout) = options.and_then(|o| o.timeout) {
        request = request.timeout(timeout);
    }
    let response = request.send().await.map_err(Error::failed)?;
    let status = response.status();
    let bytes = response.bytes().await.map_err(Error::failed)?;
    if status.is_success() {
        decode_response(&json, &bytes).await
    } else if status == StatusCode::UNSUPPORTED_MEDIA_TYPE {
        Err(Error::not_handled(routed))
    } else {
        Err(match json.decode_error_message(&bytes).await {
            Ok(error) => error,
            Err(_) => Error::failed(HttpError {
                status: status.as_u16(),
                body: String::from_utf8_lossy(&bytes).into_owned(),
            }),
        })
    }
}

/// The payload of `{"payload": ..}`; no payload (or `null`) is `()`.
async fn decode_response(json: &Json<'_>, bytes: &[u8]) -> Result<Instance, Error> {
    let has_payload = bytes.iter().any(|b| !b.is_ascii_whitespace())
        && serde_json::from_slice::<Value>(bytes)
            .map_err(Error::failed)?
            .get("payload")
            .is_some_and(|p| !p.is_null());
    if !has_payload {
        return Ok(Instance::new(()));
    }
    Ok(json.decode_message(bytes).await?.instance().clone())
}
