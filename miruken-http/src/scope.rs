//! A miruken [`Context`] per http request, which Go's `httpsrv.Use` creates. Http handlers
//! and middleware resolved from it are in [`handler`](mod@crate::handler).
//!
//! The [`request_scope`] layer creates a [child](Context::child) of the application's
//! context for every request, [stores](Context::store) the request's
//! [`Parts`] (method, uri, headers, extensions) in it, hands it to handlers as the
//! [`RequestContext`] extractor and [ends](Context::end) it once the response is
//! produced. Services resolved from it with a `scoped` lifestyle are therefore one per
//! request, and released with it.
//!
//! The [server](crate::server::router) sends messages through the request context
//! when there is one, so message handlers can resolve the request's `Parts` and
//! whatever middleware stored, such as the authenticated
//! `Subject` that the `security` feature's `auth::Authentication` layer stores.
//!
//! ```
//! use std::sync::Arc;
//! use axum::http::request::Parts;
//! use axum::routing::get;
//! use axum::Router;
//! use miruken_http::scope::{request_scope, RequestContext};
//!
//! async fn hello(RequestContext(ctx): RequestContext) -> String {
//!     let parts: Option<Arc<Parts>> = ctx.resolve::<Parts>().await.ok().flatten();
//!     format!("hello from {}", parts.map(|p| p.uri.path().to_owned()).unwrap_or_default())
//! }
//!
//! let ctx = miruken::Setup::new().build();
//! let app: Router = Router::new()
//!     .route("/hello", get(hello))
//!     .layer(request_scope(ctx));
//! ```

use std::convert::Infallible;
use std::fmt;
use std::task::{Context as TaskContext, Poll};

use axum::extract::{FromRequestParts, OptionalFromRequestParts};
use axum::http::request::Parts;
use axum::http::{Extensions, Request, StatusCode};
use futures::future::BoxFuture;
use miruken::{Composer, Context};
use tower_layer::Layer;
use tower_service::Service;

/// A layer giving every request its own child [`Context`]. See the
/// [module docs](self).
pub fn request_scope(ctx: Context) -> RequestScopeLayer {
    RequestScopeLayer { ctx }
}

/// The [`request_scope`] layer.
#[derive(Clone, Debug)]
pub struct RequestScopeLayer {
    ctx: Context,
}

impl<S> Layer<S> for RequestScopeLayer {
    type Service = RequestScope<S>;

    fn layer(&self, inner: S) -> RequestScope<S> {
        RequestScope {
            ctx: self.ctx.clone(),
            inner,
        }
    }
}

/// The service [`RequestScopeLayer`] wraps around an inner service.
#[derive(Clone, Debug)]
pub struct RequestScope<S> {
    ctx: Context,
    inner: S,
}

impl<S, B> Service<Request<B>> for RequestScope<S>
where
    S: Service<Request<B>> + Clone + Send + 'static,
    S::Future: Send + 'static,
    B: Send + 'static,
{
    type Response = S::Response;
    type Error = S::Error;
    type Future = BoxFuture<'static, Result<S::Response, S::Error>>;

    fn poll_ready(&mut self, cx: &mut TaskContext<'_>) -> Poll<Result<(), S::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request<B>) -> Self::Future {
        let child = self.ctx.child();
        let (mut parts, body) = request.into_parts();
        // One of an outer scope.
        parts.extensions.remove::<RequestComposer>();
        child.store(parts.clone());
        let mut request = Request::from_parts(parts, body);
        request
            .extensions_mut()
            .insert(RequestContext(child.clone()));
        // The clone that was polled ready serves this call (tower's usual dance).
        let clone = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, clone);
        Box::pin(async move {
            let response = inner.call(request).await;
            child.end();
            response
        })
    }
}

/// The request's own [`Context`], created by the [`request_scope`] layer: an axum
/// extractor. Without the layer it is rejected with a 500; extract
/// `Option<RequestContext>` to make it optional.
#[derive(Clone, Debug)]
pub struct RequestContext(pub Context);

impl RequestContext {
    /// The request context [`request_scope`] put in `parts`, if any.
    pub fn from_parts(parts: &Parts) -> Option<Self> {
        parts.extensions.get::<RequestContext>().cloned()
    }
}

/// The composer middleware went on with ([`Next::run_with`](crate::handler::Next::run_with)),
/// for what comes after it.
#[derive(Clone, Debug)]
pub(crate) struct RequestComposer(pub(crate) Composer);

/// The composer of a request: the one middleware went on with, else the request
/// context's, if any.
pub(crate) fn request_composer(extensions: &Extensions) -> Option<Composer> {
    match extensions.get::<RequestComposer>() {
        Some(RequestComposer(composer)) => Some(composer.clone()),
        None => extensions
            .get::<RequestContext>()
            .map(|RequestContext(ctx)| ctx.composer().clone()),
    }
}

/// Rejects a [`RequestContext`] extraction when no [`request_scope`] layer ran.
#[derive(Clone, Copy, Debug)]
pub struct MissingRequestContext;

impl fmt::Display for MissingRequestContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("no request context: add the `request_scope` layer")
    }
}

impl axum::response::IntoResponse for MissingRequestContext {
    fn into_response(self) -> axum::response::Response {
        (StatusCode::INTERNAL_SERVER_ERROR, self.to_string()).into_response()
    }
}

impl<S: Send + Sync> FromRequestParts<S> for RequestContext {
    type Rejection = MissingRequestContext;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        RequestContext::from_parts(parts).ok_or(MissingRequestContext)
    }
}

impl<S: Send + Sync> OptionalFromRequestParts<S> for RequestContext {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Option<Self>, Infallible> {
        Ok(RequestContext::from_parts(parts))
    }
}
