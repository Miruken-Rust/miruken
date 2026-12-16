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
//! `<route>/publish`, as in Go, which decides by `HandleContext.Greedy`: the router's
//! method takes a [`HandleContext`] parameter and reads
//! [`greedy`](HandleContext::greedy). Inside a
//! [batch](miruken::Composer::batch) the `Routes` filter groups messages into one
//! `ConcurrentBatch` per route (sent to `/process`; published ones travel wrapped in
//! `Published`), so the router only sends single messages.
//!
//! **Formats.** A message is sent as [`HttpOptions::format`] (default
//! `application/json`), written by a `#[maps(to = ..)]` method as on the
//! [server](crate::server#formats). Content is sent as multipart: a
//! [`PartContainer`] with its own media type, whose main part is the message for the
//! server's handlers, and a [`Part`] as the main part of a `multipart/form-data` one.
//! Inside a batch, content can't be sent: the batch is json.
//!
//! **Responses.** A 2xx response is decoded by its `Content-Type`, json as the
//! polymorphic `{"payload": ..}` (no payload, or `{}`, is `()`); a multipart one is a
//! [`PartContainer`], and a type nothing maps is an [`Error::Content`]. A 415 is [`Error::NotHandled`], as in Go. Any other
//! status decodes the error payload: Go's `json.Outcome` becomes [`Error::Validation`]
//! and `json.Error` an [`Error::Failed`] holding a
//! [`RemoteError`](miruken::api::json::RemoteError); a body that can't be decoded is an
//! `Error::Failed` holding an [`HttpError`]. Transport failures are `Error::Failed`
//! holding the `reqwest::Error`.
//!
//! As with every route, outside a batch a failure is returned by `send_routed` itself;
//! inside one, by the `Deferred`.
//!
//! **Policies.** Every request goes through the [`HttpPolicy`] pipeline in
//! [`HttpOptions::pipeline`], in order, and then the client (Go's `http.Pipeline`):
//! a policy can change the request (headers, say), answer it itself, or look at the
//! response. [`BasicAuth`] adds an `Authorization` header and [`WithClient`] sends the
//! rest of the pipeline through a `reqwest::Client` of its own.
//!
//! ```
//! use miruken::Error;
//! use miruken_http::client::{BasicAuth, HttpPolicy, PolicyNext};
//! use miruken_http::HttpOptions;
//!
//! #[derive(Debug)]
//! struct Tenant(&'static str);
//!
//! impl HttpPolicy for Tenant {
//!     async fn apply(
//!         &self,
//!         mut request: reqwest::Request,
//!         next: PolicyNext<'_>,
//!     ) -> Result<reqwest::Response, Error> {
//!         let value = reqwest::header::HeaderValue::from_static(self.0);
//!         request.headers_mut().insert("x-tenant", value);
//!         next.run(request).await
//!     }
//! }
//!
//! let options = HttpOptions::new()
//!     .policy(Tenant("acme"))
//!     .policy(BasicAuth::new("user", "password"));
//! # let _ = options;
//! ```
//!
//! Requests go through `reqwest`, so they must run inside a tokio runtime.

use std::fmt;
use std::future::Future;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures::future::BoxFuture;
use miruken::api::content::{is_json, media_type_format, Part, PartContainer};
use miruken::api::json::{Json, APPLICATION_JSON};
use miruken::api::{Message, Routed, Routes};
use miruken::maps::Direction;
use miruken::{handler, Composer, Error, HandleContext, Instance, Options};
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use reqwest::{Request, Response, StatusCode};
use serde_json::Value;

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Options for [`HttpRouter`] (Go's `http.Options`), merged like any
/// [`Options`]: add them per call with
/// `ctx.with_options(HttpOptions::new().timeout(..))`, or for every call with
/// `Setup::with_options`.
///
/// Options stored in the context (`ctx.store(HttpOptions::new()..)`) are still read,
/// after every layer's, for one release; prefer `with_options`.
#[derive(Clone, Default, miruken::Options)]
#[non_exhaustive]
#[must_use]
pub struct HttpOptions {
    /// The path, relative to the route, that sent messages are posted to
    /// (default `process`).
    pub process_path: Option<String>,
    /// The path, relative to the route, that published messages are posted to
    /// (default `publish`).
    pub publish_path: Option<String>,
    /// The media type messages are sent as, and responses asked for (default
    /// `application/json`, Go's `http.Format`).
    pub format: Option<String>,
    /// The timeout of each request (default 30 seconds).
    pub timeout: Option<Duration>,
    /// The policies every request goes through, in order (Go's `http.Pipeline`).
    /// Add them with [`policy`](HttpOptions::policy).
    pub pipeline: Vec<Arc<dyn DynHttpPolicy>>,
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

    /// Sends messages as `media_type`, with a `#[maps(to = "..")]` method from
    /// `&Message` to `Vec<u8>` (and a `from` one for the response).
    pub fn format(mut self, media_type: impl Into<String>) -> Self {
        self.format = Some(media_type.into());
        self
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = Some(timeout);
        self
    }

    /// Appends `policy` to the [pipeline](HttpOptions::pipeline).
    pub fn policy(mut self, policy: impl HttpPolicy) -> Self {
        self.pipeline.push(Arc::new(policy));
        self
    }
}

impl fmt::Debug for HttpOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpOptions")
            .field("process_path", &self.process_path)
            .field("publish_path", &self.publish_path)
            .field("format", &self.format)
            .field("timeout", &self.timeout)
            .field("pipeline", &self.pipeline)
            .finish()
    }
}

/// Middleware around the requests [`HttpRouter`] sends (Go's `http.Policy`). Add
/// policies with [`HttpOptions::policy`]; see the [module docs](self) for an example.
///
/// A policy calls [`next.run(request)`](PolicyNext::run) to go on to the rest of the
/// pipeline and, last, the client; it may change the request first or the response
/// after, or return a response (or an error) without calling it.
pub trait HttpPolicy: fmt::Debug + Send + Sync + 'static {
    fn apply(
        &self,
        request: Request,
        next: PolicyNext<'_>,
    ) -> impl Future<Output = Result<Response, Error>> + Send;
}

/// The object-safe form of [`HttpPolicy`], implemented for every policy; it is what
/// [`HttpOptions::pipeline`] holds. Implement [`HttpPolicy`] instead.
pub trait DynHttpPolicy: fmt::Debug + Send + Sync {
    fn dyn_apply<'a>(
        &'a self,
        request: Request,
        next: PolicyNext<'a>,
    ) -> BoxFuture<'a, Result<Response, Error>>;
}

impl<P: HttpPolicy> DynHttpPolicy for P {
    fn dyn_apply<'a>(
        &'a self,
        request: Request,
        next: PolicyNext<'a>,
    ) -> BoxFuture<'a, Result<Response, Error>> {
        Box::pin(self.apply(request, next))
    }
}

/// The rest of an [`HttpPolicy`] pipeline (Go's `next` function).
#[derive(Clone, Copy)]
pub struct PolicyNext<'a> {
    pipeline: &'a [Arc<dyn DynHttpPolicy>],
    client: &'a reqwest::Client,
    composer: &'a Composer,
}

impl<'a> PolicyNext<'a> {
    /// Runs the rest of the pipeline and then sends `request` with the
    /// [client](PolicyNext::client). Transport failures are [`Error::Failed`] holding
    /// the `reqwest::Error`.
    pub fn run(self, request: Request) -> BoxFuture<'a, Result<Response, Error>> {
        match self.pipeline.split_first() {
            Some((policy, rest)) => policy.dyn_apply(
                request,
                PolicyNext {
                    pipeline: rest,
                    ..self
                },
            ),
            None => {
                Box::pin(async move { self.client.execute(request).await.map_err(Error::failed) })
            }
        }
    }

    /// The rest of the pipeline, sending through `client` instead.
    pub fn with_client(self, client: &'a reqwest::Client) -> Self {
        PolicyNext { client, ..self }
    }

    /// The client that will send the request.
    pub fn client(&self) -> &'a reqwest::Client {
        self.client
    }

    /// The composer the message is routed through (Go passes it to `Apply`).
    pub fn composer(&self) -> &'a Composer {
        self.composer
    }
}

impl fmt::Debug for PolicyNext<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PolicyNext")
            .field("pipeline", &self.pipeline)
            .finish_non_exhaustive()
    }
}

/// Sends requests with http basic authentication (Go's `http.BasicAuth`).
#[derive(Clone)]
pub struct BasicAuth {
    username: String,
    password: Option<String>,
}

impl BasicAuth {
    pub fn new(username: impl Into<String>, password: impl Into<String>) -> Self {
        BasicAuth {
            username: username.into(),
            password: Some(password.into()),
        }
    }

    /// Basic authentication with a user name and no password.
    pub fn username(username: impl Into<String>) -> Self {
        BasicAuth {
            username: username.into(),
            password: None,
        }
    }
}

impl fmt::Debug for BasicAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BasicAuth")
            .field("username", &self.username)
            .field("password", &self.password.as_ref().map(|_| "***"))
            .finish()
    }
}

impl HttpPolicy for BasicAuth {
    async fn apply(&self, request: Request, next: PolicyNext<'_>) -> Result<Response, Error> {
        let request = reqwest::RequestBuilder::from_parts(next.client().clone(), request)
            .basic_auth(&self.username, self.password.as_ref())
            .build()
            .map_err(Error::failed)?;
        next.run(request).await
    }
}

/// Sends requests with the given `reqwest::Client` instead of the router's shared one
/// (Go's `http.Client`). Policies after it in the pipeline still run.
#[derive(Clone, Debug)]
pub struct WithClient(pub reqwest::Client);

impl HttpPolicy for WithClient {
    async fn apply(&self, request: Request, next: PolicyNext<'_>) -> Result<Response, Error> {
        next.with_client(&self.0).run(request).await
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
    /// Sent messages go to the process path, published (greedy) ones to the publish
    /// path. Runs after `Routes`, so batched messages never reach it.
    #[handles]
    #[skip_filters]
    #[filter(instance = Routes::schemes(["http", "https"]))]
    async fn route(routed: &Routed, ctx: &HandleContext<'_>) -> Result<Instance, Error> {
        let composer = ctx.composer();
        let options = http_options(composer).await?;
        post(routed, composer, options.as_ref(), ctx.greedy()).await
    }
}

/// The merged [`HttpOptions`] of `composer`'s layers, then those stored in the
/// context (the fallback kept for one release).
async fn http_options(composer: &Composer) -> Result<Option<HttpOptions>, Error> {
    let mut options = composer.options::<HttpOptions>();
    if let Some(stored) = composer.resolve::<HttpOptions>().await? {
        match &mut options {
            Some(options) => options.merge(&stored),
            None => options = Some((*stored).clone()),
        }
    }
    Ok(options)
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
    let (message, content_type) = content(&routed.message, options)?;
    let to = media_type_format(&content_type, Direction::To)?;
    let body = composer
        .map_to::<Vec<u8>>(&message, to)
        .await
        .map_err(|error| unmapped(error, "to", &content_type))?;
    // Only content is sent as multipart, so a response isn't expected to be.
    let accept = match message.is::<PartContainer>() {
        true => APPLICATION_JSON,
        false => &content_type,
    };
    let mut request = client()
        .post(resource_uri(&routed.route, path))
        .header(CONTENT_TYPE, &content_type)
        .header(ACCEPT, accept)
        .body(body);
    if let Some(timeout) = options.and_then(|o| o.timeout) {
        request = request.timeout(timeout);
    }
    let request = request.build().map_err(Error::failed)?;
    let next = PolicyNext {
        pipeline: options.map_or(&[], |o| o.pipeline.as_slice()),
        client: client(),
        composer,
    };
    let response = next.run(request).await?;
    let status = response.status();
    let response_type = response
        .headers()
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or(accept)
        .to_owned();
    let bytes = response.bytes().await.map_err(Error::failed)?;
    if status.is_success() {
        decode_response(composer, &response_type, bytes.into()).await
    } else if status == StatusCode::UNSUPPORTED_MEDIA_TYPE {
        Err(Error::not_handled(routed))
    } else {
        Err(
            match Json::new(composer).decode_error_message(&bytes).await {
                Ok(error) => error,
                Err(_) => Error::failed(HttpError {
                    status: status.as_u16(),
                    body: String::from_utf8_lossy(&bytes).into_owned(),
                }),
            },
        )
    }
}

/// What to send, and its `Content-Type`: content as multipart (a [`Part`] as the main
/// part of one), any other message in the options' format.
fn content(message: &Message, options: Option<&HttpOptions>) -> Result<(Message, String), Error> {
    if let Some(container) = message.get::<PartContainer>() {
        return Ok((message.clone(), container.content_type()?));
    }
    if let Some(part) = message.get::<Part>() {
        let container = PartContainer::write_builder()
            .main_part(part.clone())
            .build()?;
        let content_type = container.content_type()?;
        return Ok((Message::new(container), content_type));
    }
    let format = options.and_then(|o| o.format.as_deref());
    Ok((
        message.clone(),
        format.unwrap_or(APPLICATION_JSON).to_owned(),
    ))
}

/// A format nothing maps. Not "not handled": the router did take the message.
fn unmapped(error: Error, direction: &str, media_type: &str) -> Error {
    match error {
        Error::NotHandled { .. } => {
            Error::Content(format!("nothing maps messages {direction} {media_type:?}"))
        }
        error => error,
    }
}

/// The message in a response; no body, or json without a payload (or `null`), is `()`.
async fn decode_response(
    composer: &Composer,
    content_type: &str,
    bytes: Vec<u8>,
) -> Result<Instance, Error> {
    let empty = bytes.iter().all(u8::is_ascii_whitespace)
        || (is_json(content_type)
            && serde_json::from_slice::<Value>(&bytes)
                .map_err(Error::failed)?
                .get("payload")
                .is_none_or(Value::is_null));
    if empty {
        return Ok(Instance::new(()));
    }
    let from = media_type_format(content_type, Direction::From)?;
    let message = composer
        .map_from::<Message>(&bytes, from)
        .await
        .map_err(|error| unmapped(error, "from", content_type))?;
    Ok(message.instance().clone())
}
