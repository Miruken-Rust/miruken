//! The http server (Go's `api/http/httpsrv`): [`router`] serves `POST /process` and
//! `POST /publish` for polymorphic json messages.
//!
//! | Request | Response |
//! |---|---|
//! | `POST /process` `{"payload": {"@type": "x.Get", ..}}` | `200 {"payload": {"@type": "x.Got", ..}}`, or `200 {}` when the handler returns `()` |
//! | `POST /publish` (same body) | `200 {}` once every handler ran; no handler is fine |
//! | no `Content-Type` | `400` |
//! | a `Content-Type` other than `application/json` | `415` |
//! | the message fails | `{"payload": <error>}` with a status code from [`StatusCodeMapper`] |
//!
//! Errors are written with the surrogates the json feature uses for batches: Go's
//! `json.Outcome` for [`Error::Validation`] and `json.Error` (`{"Message": ..}`) for
//! everything else ([`Json::encode_error_message`]).
//!
//! # Status codes
//!
//! The status code of a failure is mapped through miruken: the server calls
//! `ctx.map_to::<u16>(&error, STATUS_CODE)`, answered by `#[maps(key =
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
//!     #[maps(key = "http:status-code")]
//!     fn status(error: &Error) -> Option<u16> {
//!         // `None` means not handled: the next mapper (or 500) decides.
//!         matches!(error, Error::Invalid(m) if m.starts_with("conflict")).then_some(409)
//!     }
//! }
//! ```
//!
//! Handlers are asked in registration order, so to *change* a code the
//! `StatusCodeMapper` already gives, register the application's mapper before installing
//! the feature, or add it to the context with
//! [`Context::add_handler`](miruken::Context::add_handler).

use std::panic::AssertUnwindSafe;

use axum::body::Bytes;
use axum::extract::State;
use axum::http::header::CONTENT_TYPE;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::Router;
use futures::FutureExt;
use miruken::api::json::{Json, JsonError};
use miruken::api::Message;
use miruken::{handler, Context, Error, Instance};

use crate::scope::RequestContext;

/// The [`Maps`](miruken::Maps) format that turns an error into an http status code
/// (Go's `maps.To("http:status-code")`).
pub const STATUS_CODE: &str = "http:status-code";

const APPLICATION_JSON: &str = "application/json";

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

async fn process(
    State(ctx): State<Context>,
    scope: Option<RequestContext>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let ctx = scope.map_or(ctx, |RequestContext(scoped)| scoped);
    serve(&ctx, &headers, &body, false).await
}

async fn publish(
    State(ctx): State<Context>,
    scope: Option<RequestContext>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    let ctx = scope.map_or(ctx, |RequestContext(scoped)| scoped);
    serve(&ctx, &headers, &body, true).await
}

async fn serve(ctx: &Context, headers: &HeaderMap, body: &[u8], publish: bool) -> Response {
    if let Err(rejected) = accept(headers) {
        return rejected;
    }
    // `send_message` already turns handler panics into errors; this covers the rest
    // (a panicking serializer or status mapper), like Go's `handlePanic`.
    AssertUnwindSafe(dispatch(ctx, body, publish))
        .catch_unwind()
        .await
        .unwrap_or_else(|_| {
            #[cfg(feature = "tracing")]
            tracing::error!("panic while serving an http message");
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "500 internal server error",
            )
                .into_response()
        })
}

/// Checks the `Content-Type`: missing is 400, anything but json is 415.
fn accept(headers: &HeaderMap) -> Result<(), Response> {
    let Some(content_type) = headers.get(CONTENT_TYPE) else {
        return Err((StatusCode::BAD_REQUEST, "400 missing 'Content-Type' header").into_response());
    };
    let essence = content_type
        .to_str()
        .ok()
        .and_then(|value| value.split(';').next())
        .map(str::trim);
    match essence {
        Some(essence) if essence.eq_ignore_ascii_case(APPLICATION_JSON) => Ok(()),
        _ => Err((
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "415 unsupported 'Content-Type' header",
        )
            .into_response()),
    }
}

async fn dispatch(ctx: &Context, body: &[u8], publish: bool) -> Response {
    let json = Json::new(ctx);
    let message = match json.decode_message(body).await {
        Ok(message) => message,
        Err(error) => return error_response(ctx, &error).await,
    };
    let result = if publish {
        ctx.publish_message(&message)
            .await
            .map(|()| Instance::new(()))
    } else {
        ctx.send_message(&message).await
    };
    let encoded = match result {
        Ok(response) => encode_result(&json, response).await,
        Err(error) => Err(error),
    };
    match encoded {
        Ok(body) => json_response(StatusCode::OK, body),
        Err(error) => error_response(ctx, &error).await,
    }
}

/// `{"payload": ..}`, or `{}` for a unit result.
async fn encode_result(json: &Json<'_>, response: Instance) -> Result<Vec<u8>, Error> {
    if response.is::<()>() {
        return Ok(b"{}".to_vec());
    }
    let message = Message::from_instance(response).ok_or(Error::NoResponse)?;
    json.encode_message(&message).await
}

fn json_response(status: StatusCode, body: Vec<u8>) -> Response {
    (status, [(CONTENT_TYPE, APPLICATION_JSON)], body).into_response()
}

/// `{"payload": <error>}` with the mapped status code (Go's `encodeError`).
async fn error_response(ctx: &Context, error: &Error) -> Response {
    let status = ctx
        .map_to::<u16>(error, STATUS_CODE)
        .await
        .ok()
        .and_then(|code| StatusCode::from_u16(code).ok())
        .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    #[cfg(feature = "tracing")]
    if status.is_server_error() {
        tracing::error!(%error, "http message failed");
    }
    match Json::new(ctx).encode_error_message(error).await {
        Ok(body) => json_response(status, body),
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
    #[maps(key = "http:status-code")]
    fn status(error: &Error) -> Option<u16> {
        default_status_code(error)
    }
}

#[cfg(feature = "security")]
#[handler]
impl StatusCodeMapper {
    #[maps(key = "http:status-code")]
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
