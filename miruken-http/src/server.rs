//! The http server (Go's `api/http/httpsrv`): [`router`] serves `POST /process` and
//! `POST /publish` for polymorphic json messages.
//!
//! | Request | Response |
//! |---|---|
//! | `POST /process` `{"payload": {"@type": "x.Get", ..}}` | `200 {"payload": {"@type": "x.Got", ..}}`, or `200 {}` when the handler returns `()` |
//! | `POST /publish` (same body) | `200 {}` once every handler ran; no handler is fine |
//! | no `Content-Type` | `400` |
//! | a `Content-Type` nothing maps messages from | `415` |
//! | an `Accept` nothing maps the response to | `406` |
//! | the message fails | `{"payload": <error>}` with a status code from [`StatusCodeMapper`] |
//!
//! Errors are written with the surrogates the json feature uses for batches: Go's
//! `json.Outcome` for [`Error::Validation`] and `json.Error` (`{"Message": ..}`) for
//! everything else ([`Json::encode_error_message`]).
//!
//! # Formats
//!
//! Bodies are mapped through miruken, as in Go: a request with `#[maps(from = ..)]`
//! methods from `&Vec<u8>` to a [`Message`], by its `Content-Type`, and a response with
//! `#[maps(to = ..)]` methods from `&Message` to `Vec<u8>`, by the `Accept` header. The
//! json feature maps `application/json`, the default, and `multipart/*` bodies are read
//! by [`MultipartMapper`](miruken::api::content::MultipartMapper); an application adds
//! formats with methods of its own:
//!
//! ```
//! use miruken::api::Message;
//! use miruken::maps;
//!
//! #[maps(to = "text/plain")]
//! fn to_text(message: &Message) -> Option<Vec<u8>> {
//!     message.get::<String>().map(|text| text.clone().into_bytes())
//! }
//! ```
//!
//! The message of a multipart request is the body of its main part, which its handlers
//! can take with the other parts as an `Arc<PartContainer>` (or `Arc<dyn Content>`). A
//! handler that returns a [`PartContainer`] or a [`Part`] answers with its media type,
//! its metadata as headers and its body, whatever the `Accept` header says.
//!
//! # Status codes
//!
//! The status code of a failure is mapped through miruken: the server calls
//! `ctx.map_to::<u16>(&error, STATUS_CODE)`, answered by `#[maps(to =
//! "http:status-code")]` methods taking a `&miruken::Error`. Errors no method maps are
//! `500`. The [`StatusCodeMapper`] installed by [`Feature`](crate::Feature) answers
//! the errors it knows (see [`default_status_code`]) and leaves the rest to others, so an
//! application can add codes for its own errors with a mapper of its own:
//!
//! ```
//! use miruken::{handler, Error};
//!
//! #[derive(Default)]
//! struct ConflictCodes;
//!
//! #[handler]
//! impl ConflictCodes {
//!     #[maps(to = "http:status-code")]
//!     fn status(error: &Error) -> Option<u16> {
//!         // `None` means not handled: the next mapper (or 500) decides.
//!         matches!(error, Error::Invalid(m) if m.starts_with("conflict")).then_some(409)
//!     }
//! }
//! ```
//!
//! Mappers of `&Error` are asked in registration order, so to *change* a code the
//! `StatusCodeMapper` already gives, register the application's mapper on the
//! [`Setup`](miruken::Setup), or insert it first in the context with
//! [`Context::insert_handler(0, ..)`](miruken::Context::insert_handler). A mapper of
//! `&dyn Any` is asked after them.

use std::convert::Infallible;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::Bytes;
use axum::extract::{FromRequestParts, State};
use axum::http::header::{ACCEPT, CONTENT_LENGTH, CONTENT_TYPE, TRANSFER_ENCODING};
use axum::http::request::Parts;
use axum::http::{HeaderMap, HeaderName, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use futures::FutureExt;
use miruken::api::content::{
    body_bytes, format_media_type, media_type_format, new_header, parse_media_type, Content,
    Metadata, Part, PartContainer,
};
use miruken::api::json::{Json, JsonError, APPLICATION_JSON};
use miruken::api::Message;
use miruken::maps::{Direction, Format, FormatRule};
use miruken::{
    handler, Composer, Context, Error, Filter, FilterSpec, HandleContext, Instance, Key, Next,
    Outcome,
};

use crate::scope::request_composer;

/// The [`Maps`](miruken::Maps) format that turns an error into an http status code
/// (Go's `maps.To("http:status-code")`).
pub const STATUS_CODE: &str = "http:status-code";

/// An axum router serving `POST /process` and `POST /publish` (and paths below them,
/// as Go does) through `ctx` (Go's `httpsrv.PolyHandler`).
///
/// `ctx` needs [`Feature`](crate::Feature) installed, with the message and response
/// types registered. Merge or nest the router into an application's own as usual.
///
/// Behind a [`request_scope`](crate::scope::request_scope) layer, messages are sent
/// through each request's own child context instead of `ctx`, so their handlers can
/// resolve the request's `Parts`, per-request `scoped` services and whatever other
/// layers stored there.
pub fn router(ctx: Context) -> Router {
    Router::new()
        .route("/process", post(process))
        .route("/process/{*rest}", post(process))
        .route("/publish", post(publish))
        .route("/publish/{*rest}", post(publish))
        .with_state(ctx)
}

/// The composer of the request's scope, if it has one.
struct Scoped(Option<Composer>);

impl<S: Send + Sync> FromRequestParts<S> for Scoped {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        Ok(Scoped(request_composer(&parts.extensions)))
    }
}

async fn process(
    State(ctx): State<Context>,
    Scoped(scoped): Scoped,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    serve(scoped.as_ref().unwrap_or(&ctx), &headers, body, false).await
}

async fn publish(
    State(ctx): State<Context>,
    Scoped(scoped): Scoped,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    serve(scoped.as_ref().unwrap_or(&ctx), &headers, body, true).await
}

async fn serve(composer: &Composer, headers: &HeaderMap, body: Bytes, publish: bool) -> Response {
    let from = match request_format(headers) {
        Ok(from) => from,
        Err(rejected) => return rejected,
    };
    // `send_message` already turns handler panics into errors; this covers the rest
    // (a panicking serializer or status mapper), like Go's `handlePanic`.
    AssertUnwindSafe(dispatch(composer, headers, from, body, publish))
        .catch_unwind()
        .await
        .unwrap_or_else(|_| internal_error())
}

/// The answer to a panic.
pub(crate) fn internal_error() -> Response {
    #[cfg(feature = "tracing")]
    tracing::error!("panic while serving an http request");
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "500 internal server error",
    )
        .into_response()
}

fn bad_request(message: &'static str) -> Response {
    (StatusCode::BAD_REQUEST, message).into_response()
}

fn unsupported_media_type() -> Response {
    (
        StatusCode::UNSUPPORTED_MEDIA_TYPE,
        "415 unsupported 'Content-Type' header",
    )
        .into_response()
}

/// The format of the `Content-Type`: missing is 400, malformed is 415.
fn request_format(headers: &HeaderMap) -> Result<Format, Response> {
    let Some(content_type) = headers.get(CONTENT_TYPE) else {
        return Err(bad_request("400 missing 'Content-Type' header"));
    };
    content_type
        .to_str()
        .ok()
        .and_then(|value| media_type_format(value, Direction::From).ok())
        .ok_or_else(unsupported_media_type)
}

async fn dispatch(
    composer: &Composer,
    headers: &HeaderMap,
    from: Format,
    body: Bytes,
    publish: bool,
) -> Response {
    let decoded = composer.map_from::<Message>(&Vec::from(body), from).await;
    let message = match decoded {
        Ok(message) => message,
        Err(Error::NotHandled { .. }) => return unsupported_media_type(),
        Err(error) => {
            // Nothing but the request is at fault for malformed content.
            let status = match error {
                Error::Content(_) => StatusCode::BAD_REQUEST,
                _ => StatusCode::INTERNAL_SERVER_ERROR,
            };
            return error_response_or(composer, &error, status).await;
        }
    };
    let container = message.instance().get::<PartContainer>();
    let (message, composer) = match container {
        // The main part is the message; its handlers can take the container.
        Some(container) => {
            let Some(message) = container.body().cloned().and_then(Message::from_instance) else {
                return bad_request("400 missing content body");
            };
            let composer = composer
                .with_shared::<dyn Content>(container.clone())
                .with_shared(container);
            (message, composer)
        }
        None => (message, composer.clone()),
    };
    let result = if publish {
        composer
            .publish_message(&message)
            .await
            .map(|()| Instance::new(()))
    } else {
        composer.send_message(&message).await
    };
    let encoded = match result {
        Ok(result) => encode_result(&composer, headers, result).await,
        Err(error) => Err(error),
    };
    match encoded {
        Ok(response) => response,
        Err(error) => error_response(&composer, &error).await,
    }
}

/// The response for a handler's `result`: content as its own media type, anything else
/// in the first format of the `Accept` header something maps to (Go's `encodeResult`),
/// or 406.
async fn encode_result(
    composer: &Composer,
    headers: &HeaderMap,
    result: Instance,
) -> Result<Response, Error> {
    if let Some(container) = result.get::<PartContainer>() {
        let content_type = container.content_type()?;
        let body = match encode(composer, &Message::from_instance(result), &content_type).await? {
            Some(body) => body,
            None => return Ok(not_acceptable()),
        };
        return content_response(&content_type, container.metadata(), body);
    }
    if let Some(part) = result.get::<Part>() {
        let content_type = match part.media_type() {
            "" => "application/octet-stream",
            media_type => media_type,
        };
        let body = match part.body() {
            None => Vec::new(),
            Some(body) => match body_bytes(body) {
                Some(bytes) => bytes,
                None => {
                    let message = Message::from_instance(body.clone());
                    match encode(composer, &message, content_type).await? {
                        Some(body) => body,
                        None => return Ok(not_acceptable()),
                    }
                }
            },
        };
        return content_response(content_type, part.metadata(), body);
    }

    let unit = result.is::<()>();
    let message = Message::from_instance(result).ok_or(Error::NoResponse)?;
    for format in accepted(headers) {
        if unit && format.name() == APPLICATION_JSON {
            return Ok(body_response(APPLICATION_JSON, b"{}".to_vec()));
        }
        let matched = Arc::new(Mutex::new(None));
        let encoded = composer
            .use_filters([FilterSpec::instance(Matched(matched.clone()))])
            .map_to::<Vec<u8>>(&message, format.clone())
            .await;
        let body = match encoded {
            Ok(body) => body,
            Err(Error::NotHandled { .. }) => continue,
            Err(error) => return Err(error),
        };
        let content_type = if format.rule() == FormatRule::Equals {
            format_media_type(format.name(), format.params())?
        } else {
            let matched = matched.lock().unwrap_or_else(PoisonError::into_inner);
            match matched.clone() {
                Some(name) => name,
                None => continue,
            }
        };
        return Ok(body_response(&content_type, body));
    }
    Ok(not_acceptable())
}

/// `message` as `content_type`, or `None` when nothing maps to it.
async fn encode(
    composer: &Composer,
    message: &Option<Message>,
    content_type: &str,
) -> Result<Option<Vec<u8>>, Error> {
    let message = message.as_ref().ok_or(Error::NoResponse)?;
    let format = media_type_format(content_type, Direction::To)?;
    match composer.map_to::<Vec<u8>>(message, format).await {
        Ok(body) => Ok(Some(body)),
        Err(Error::NotHandled { .. }) => Ok(None),
        Err(error) => Err(error),
    }
}

fn not_acceptable() -> Response {
    (
        StatusCode::NOT_ACCEPTABLE,
        "406 no format for the 'Accept' header",
    )
        .into_response()
}

fn body_response(content_type: &str, body: Vec<u8>) -> Response {
    (
        StatusCode::OK,
        [(CONTENT_TYPE, content_type.to_owned())],
        body,
    )
        .into_response()
}

/// A response with the content's metadata as headers (Go's `MergeHeader`), except the
/// ones that describe the body, which are its own.
fn content_response(
    content_type: &str,
    metadata: &Metadata,
    body: Vec<u8>,
) -> Result<Response, Error> {
    let mut response = body_response(content_type, body);
    for (name, values) in new_header(metadata) {
        let name = HeaderName::try_from(name).map_err(Error::failed)?;
        if [CONTENT_TYPE, CONTENT_LENGTH, TRANSFER_ENCODING].contains(&name) {
            continue;
        }
        for value in values {
            let value = HeaderValue::try_from(value).map_err(Error::failed)?;
            response.headers_mut().append(&name, value);
        }
    }
    Ok(response)
}

/// Records the format of the binding that wrote the response, for wildcards (Go's
/// `It.Matched`). Only an exact one names a media type.
struct Matched(Arc<Mutex<Option<String>>>);

impl Filter for Matched {
    fn required(&self) -> bool {
        true
    }

    async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        let outcome = next.pipe().await?;
        // A mapper's own calls go through this filter too.
        let response = Key::pair(Key::of::<Message>(), Key::of::<Vec<u8>>());
        if outcome.is_handled() && ctx.key() == &response {
            let format = ctx.binding().find_constraint::<Format>();
            *self.0.lock().unwrap_or_else(PoisonError::into_inner) = format
                .filter(|format| format.rule() == FormatRule::Equals)
                .map(|format| format.name().to_owned());
        }
        Ok(outcome)
    }
}

/// The formats of the `Accept` header, most wanted first: by `q`, then exact types
/// before `type/*` and `*/*`, then as written. Without one (or nothing readable in it),
/// json; a wildcard that covers json tries it first.
fn accepted(headers: &HeaderMap) -> Vec<Format> {
    let mut ranges = Vec::new();
    for header in headers.get_all(ACCEPT) {
        let Ok(header) = header.to_str() else {
            continue;
        };
        for item in header.split(',') {
            let Ok(range) = parse_media_type(item) else {
                continue;
            };
            let q = match range.get_param("q") {
                Some(q) => q.as_str().parse::<f32>().unwrap_or(0.0),
                None => 1.0,
            };
            let specificity = match (range.type_().as_str(), range.subtype().as_str()) {
                ("*", _) => 0,
                (_, "*") => 1,
                _ => 2,
            };
            ranges.push((range, q, specificity));
        }
    }
    let json = || Format::parse(Direction::To, APPLICATION_JSON).ok();
    if ranges.is_empty() {
        return json().into_iter().collect();
    }
    let refuses_json = ranges
        .iter()
        .any(|(range, q, _)| *q <= 0.0 && range.essence_str() == APPLICATION_JSON);
    ranges.retain(|(_, q, _)| *q > 0.0);
    ranges.sort_by(|(_, q1, s1), (_, q2, s2)| q2.total_cmp(q1).then(s2.cmp(s1)));
    let mut formats = Vec::new();
    for (range, _, specificity) in ranges {
        let type_ = range.type_().as_str();
        if specificity < 2 && !refuses_json && ["*", "application"].contains(&type_) {
            formats.extend(json());
        }
        let format = match specificity {
            0 => Format::parse(Direction::To, "*"),
            // `/text//` starts with `text/`.
            1 => Format::parse(Direction::To, &format!("/{type_}//")),
            _ => Format::parse(Direction::To, range.essence_str()),
        };
        let params = range
            .params()
            .filter(|(name, _)| name.as_str() != "q")
            .map(|(name, value)| (name.as_str().to_ascii_lowercase(), value.as_str()));
        formats.extend(
            format
                .ok()
                .map(|format| params.fold(format, |f, (name, value)| f.param(name, value))),
        );
    }
    formats
}

/// `{"payload": <error>}` with the mapped status code (Go's `encodeError`).
async fn error_response(composer: &Composer, error: &Error) -> Response {
    error_response_or(composer, error, StatusCode::INTERNAL_SERVER_ERROR).await
}

/// [`error_response`], with `unmapped` as the status code when no mapper answers.
async fn error_response_or(composer: &Composer, error: &Error, unmapped: StatusCode) -> Response {
    let status = composer
        .map_to::<u16>(error, STATUS_CODE)
        .await
        .ok()
        .and_then(|code| StatusCode::from_u16(code).ok())
        .unwrap_or(unmapped);
    #[cfg(feature = "tracing")]
    if status.is_server_error() {
        tracing::error!(%error, "http message failed");
    }
    match Json::new(composer).encode_error_message(error).await {
        Ok(body) => (status, [(CONTENT_TYPE, APPLICATION_JSON)], body).into_response(),
        Err(_) => (status, error.to_string()).into_response(),
    }
}

/// The status code [`StatusCodeMapper`] gives `error`, if any (Go's
/// `httpsrv.StatusCodeMapper`):
///
/// | Error | Status |
/// |---|---|
/// | [`Error::NotHandled`] | 404 |
/// | [`JsonError::UnknownTypeId`] | 400 |
/// | [`JsonError::Malformed`] (e.g. a body without `payload`) | 400 |
/// | malformed json (a `serde_json` syntax, eof or data error) | 400 |
/// | [`Error::Validation`] | 422 |
/// | anything else | `None` (500 unless another mapper answers) |
pub fn default_status_code(error: &Error) -> Option<u16> {
    match error {
        Error::NotHandled { .. } => Some(404),
        Error::Json(JsonError::UnknownTypeId(_) | JsonError::Malformed(_)) => Some(400),
        Error::Validation(_) => Some(422),
        Error::Failed(cause) => cause
            .downcast_ref::<serde_json::Error>()
            .filter(|e| !e.is_io())
            .map(|_| 400),
        _ => None,
    }
}

/// Maps errors to http status codes with [`default_status_code`] (Go's
/// `httpsrv.StatusCodeMapper`). Installed by [`Feature`](crate::Feature).
///
/// With the `security` feature it also maps `Error::AccessDenied` to `401` when the
/// request's subject (an `Arc<Subject>` resolved from the request context) is missing
/// or not authenticated, and to `403` when it is authenticated, as Go does.
#[derive(Debug, Default)]
pub struct StatusCodeMapper;

#[cfg(not(feature = "security"))]
#[handler]
impl StatusCodeMapper {
    #[maps(to = "http:status-code")]
    fn status(error: &Error) -> Option<u16> {
        default_status_code(error)
    }
}

#[cfg(feature = "security")]
#[handler]
impl StatusCodeMapper {
    #[maps(to = "http:status-code")]
    fn status(
        error: &Error,
        subject: Option<std::sync::Arc<miruken::security::Subject>>,
    ) -> Option<u16> {
        match error {
            Error::AccessDenied { .. } if subject.is_some_and(|s| s.authenticated()) => Some(403),
            Error::AccessDenied { .. } => Some(401),
            error => default_status_code(error),
        }
    }
}
