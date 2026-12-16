//! Http handlers and middleware resolved through miruken (Go's `httpsrv.H`, `M`, `Use`
//! and `Pipe`), so they get dependency injection and lifestyles like any other handler.
//!
//! - An [`HttpHandler`] answers a request, with a [`Composer`] for the request's own
//!   context. [`handler::<T>()`](handler()) is an axum handler that resolves a `T` for
//!   each request.
//! - An [`HttpMiddleware`] runs around what comes after it, and may go on with another
//!   composer. [`middleware::<M>()`](middleware()) resolves an `M` for each request; it and
//!   [`Pipeline`], a list of middleware, are tower layers.
//! - Plain functions work as both, and an ordinary axum handler takes dependencies with the
//!   [`Inject`] extractor.
//!
//! All of them need the [`request_scope`] layer outside them (added after them), which
//! gives each request its context; without it they answer 500. They also answer 500 when
//! their type can't be resolved and, for [`HttpHandler`]s and [`Pipeline`]s, after a
//! panic.
//!
//! ```
//! use axum::extract::Request;
//! use axum::response::{IntoResponse, Response};
//! use axum::routing::get;
//! use axum::Router;
//! use miruken::{handler, Composer, Setup};
//! use miruken_http::handler::{HttpHandler, HttpMiddleware, Next};
//! use miruken_http::request_scope;
//!
//! struct Greeting(&'static str);
//!
//! struct Hello(&'static str);
//!
//! #[handler]
//! impl Hello {
//!     #[constructor]
//!     fn new(greeting: std::sync::Arc<Greeting>) -> Self {
//!         Hello(greeting.0)
//!     }
//! }
//!
//! impl HttpHandler for Hello {
//!     async fn serve(&self, request: Request, _composer: &Composer) -> Response {
//!         format!("{} {}", self.0, request.uri().path()).into_response()
//!     }
//! }
//!
//! #[derive(Default)]
//! struct Timing;
//!
//! #[handler(single)]
//! impl Timing {}
//!
//! impl HttpMiddleware for Timing {
//!     async fn call(&self, request: Request, _composer: &Composer, next: Next) -> Response {
//!         let start = std::time::Instant::now();
//!         let response = next.run(request).await;
//!         println!("took {:?}", start.elapsed());
//!         response
//!     }
//! }
//!
//! let ctx = Setup::new()
//!     .with(Greeting("Hello"))
//!     .handler::<Hello>()
//!     .handler::<Timing>()
//!     .build();
//! let app: Router = Router::new()
//!     .route("/hello", get(miruken_http::handler::<Hello>()))
//!     .layer(miruken_http::middleware::<Timing>())
//!     .layer(request_scope(ctx));
//! ```
//!
//! [`use_`] puts one handler behind a pipeline without a router, as Go's `Use` does.

use std::convert::Infallible;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;
use std::task::{Context as TaskContext, Poll};

use axum::extract::{FromRequestParts, Request};
use axum::http::request::Parts;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::Router;
use futures::future::BoxFuture;
use futures::FutureExt;
use miruken::{Composer, Context, DepSpec, Dependency, Error};
use tower_layer::Layer;
use tower_service::Service;

use crate::scope::{
    request_composer, request_scope, MissingRequestContext, RequestComposer, RequestScope,
};
use crate::server::internal_error;

/// Answers http requests (Go's `httpsrv.Handler`).
///
/// Also implemented by `async fn(Request, Composer) -> impl IntoResponse` functions (Go's
/// `HandlerFunc`) and by an axum [`Router`].
pub trait HttpHandler: Send + Sync + 'static {
    /// `composer` resolves from, and sends through, the request's context.
    fn serve(&self, request: Request, composer: &Composer)
        -> impl Future<Output = Response> + Send;
}

impl<F, Fut, R> HttpHandler for F
where
    F: Fn(Request, Composer) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = R> + Send,
    R: IntoResponse,
{
    async fn serve(&self, request: Request, composer: &Composer) -> Response {
        self(request, composer.clone()).await.into_response()
    }
}

impl HttpHandler for Router {
    async fn serve(&self, request: Request, _composer: &Composer) -> Response {
        // A `Router` is always ready.
        match self.clone().call(request).await {
            Ok(response) => response,
            Err(never) => match never {},
        }
    }
}

/// Runs around the handling of http requests (Go's `httpsrv.Middleware`).
///
/// Also implemented by `async fn(Request, Composer, Next) -> impl IntoResponse` functions
/// (Go's `MiddlewareFunc`) and by [`Pipeline`].
pub trait HttpMiddleware: Send + Sync + 'static {
    /// Go on with [`next.run(request)`](Next::run), or answer without it.
    fn call(
        &self,
        request: Request,
        composer: &Composer,
        next: Next,
    ) -> impl Future<Output = Response> + Send;
}

impl<F, Fut, R> HttpMiddleware for F
where
    F: Fn(Request, Composer, Next) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = R> + Send,
    R: IntoResponse,
{
    async fn call(&self, request: Request, composer: &Composer, next: Next) -> Response {
        self(request, composer.clone(), next).await.into_response()
    }
}

/// The object-safe form of [`HttpMiddleware`].
trait DynHttpMiddleware: Send + Sync {
    fn dyn_call<'a>(
        &'a self,
        request: Request,
        composer: &'a Composer,
        next: Next,
    ) -> BoxFuture<'a, Response>;
}

impl<M: HttpMiddleware> DynHttpMiddleware for M {
    fn dyn_call<'a>(
        &'a self,
        request: Request,
        composer: &'a Composer,
        next: Next,
    ) -> BoxFuture<'a, Response> {
        Box::pin(self.call(request, composer, next))
    }
}

type Endpoint = Box<dyn FnOnce(Request, Composer) -> BoxFuture<'static, Response> + Send>;

/// What comes after an [`HttpMiddleware`] (Go's `func(miruken.Handler)`).
pub struct Next {
    pipeline: Pipeline,
    /// The next middleware's position.
    index: usize,
    composer: Composer,
    endpoint: Endpoint,
}

impl Next {
    /// Goes on with the composer this middleware was given.
    pub fn run(self, request: Request) -> BoxFuture<'static, Response> {
        let composer = self.composer.clone();
        self.run_with(request, composer)
    }

    /// Goes on with `composer`, for every middleware and handler that follows: one with
    /// more values or handlers, say (`composer.with(tenant)`).
    pub fn run_with(
        mut self,
        mut request: Request,
        composer: Composer,
    ) -> BoxFuture<'static, Response> {
        request
            .extensions_mut()
            .insert(RequestComposer(composer.clone()));
        match self.pipeline.middleware.get(self.index).cloned() {
            Some(middleware) => {
                self.index += 1;
                self.composer = composer.clone();
                Box::pin(async move { middleware.dyn_call(request, &composer, self).await })
            }
            None => (self.endpoint)(request, composer),
        }
    }
}

impl fmt::Debug for Next {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let rest = self.pipeline.middleware.len().saturating_sub(self.index);
        f.debug_struct("Next")
            .field("middleware", &rest)
            .finish_non_exhaustive()
    }
}

/// A list of middleware, the first one outermost (Go's `httpsrv.Pipe`): a tower layer,
/// and itself an [`HttpMiddleware`].
///
/// ```
/// use axum::extract::Request;
/// use axum::response::Response;
/// use miruken::Composer;
/// use miruken_http::handler::{Next, Pipeline};
///
/// async fn no_store(request: Request, _: Composer, next: Next) -> Response {
///     let mut response = next.run(request).await;
///     let value = axum::http::HeaderValue::from_static("no-store");
///     response.headers_mut().insert("cache-control", value);
///     response
/// }
///
/// let pipeline = Pipeline::new().with(no_store);
/// ```
#[derive(Clone, Default)]
#[must_use]
pub struct Pipeline {
    middleware: Vec<Arc<dyn DynHttpMiddleware>>,
}

impl Pipeline {
    pub fn new() -> Self {
        Self::default()
    }

    /// Appends `middleware`: an instance, a function or a resolved
    /// [`middleware::<M>()`](middleware()).
    pub fn with(mut self, middleware: impl HttpMiddleware) -> Self {
        self.middleware.push(Arc::new(middleware));
        self
    }

    fn start(
        &self,
        request: Request,
        composer: Composer,
        endpoint: Endpoint,
    ) -> BoxFuture<'static, Response> {
        Next {
            pipeline: self.clone(),
            index: 0,
            composer,
            endpoint,
        }
        .run(request)
    }
}

impl HttpMiddleware for Pipeline {
    async fn call(&self, request: Request, composer: &Composer, next: Next) -> Response {
        let endpoint = Box::new(|request, composer| next.run_with(request, composer));
        self.start(request, composer.clone(), endpoint).await
    }
}

impl fmt::Debug for Pipeline {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Pipeline")
            .field("middleware", &self.middleware.len())
            .finish()
    }
}

impl<S> Layer<S> for Pipeline {
    type Service = PipelineService<S>;

    fn layer(&self, inner: S) -> PipelineService<S> {
        PipelineService {
            pipeline: self.clone(),
            inner,
        }
    }
}

/// The service a [`Pipeline`] or [`middleware::<M>()`](middleware()) layer wraps around
/// an inner service.
#[derive(Clone, Debug)]
pub struct PipelineService<S> {
    pipeline: Pipeline,
    inner: S,
}

impl<S> Service<Request> for PipelineService<S>
where
    S: Service<Request, Response = Response, Error = Infallible> + Clone + Send + 'static,
    S::Future: Send + 'static,
{
    type Response = Response;
    type Error = Infallible;
    type Future = BoxFuture<'static, Result<Response, Infallible>>;

    fn poll_ready(&mut self, cx: &mut TaskContext<'_>) -> Poll<Result<(), Infallible>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let Some(composer) = request_composer(request.extensions()) else {
            return Box::pin(async { Ok(MissingRequestContext.into_response()) });
        };
        // The clone that was polled ready serves this call (tower's usual dance).
        let clone = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, clone);
        let endpoint: Endpoint = Box::new(move |request, _| {
            Box::pin(async move {
                match inner.call(request).await {
                    Ok(response) => response,
                    Err(never) => match never {},
                }
            })
        });
        let pipeline = self.pipeline.clone();
        Box::pin(guarded(async move {
            pipeline.start(request, composer, endpoint).await
        }))
    }
}

/// `response`, or a 500 if it panics (Go's `handlePanic`).
async fn guarded(response: impl Future<Output = Response>) -> Result<Response, Infallible> {
    Ok(AssertUnwindSafe(response)
        .catch_unwind()
        .await
        .unwrap_or_else(|_| internal_error()))
}

// ==================================================================== resolved

/// How to resolve a `T`: with the values given to `with` (Go's `H[T](opts...)`).
struct Resolve<T> {
    values: Vec<AddValue>,
    resolves: PhantomData<fn() -> T>,
}

type AddValue = Arc<dyn Fn(&Composer) -> Composer + Send + Sync>;

impl<T: Send + Sync + 'static> Resolve<T> {
    fn new() -> Self {
        Resolve {
            values: Vec::new(),
            resolves: PhantomData,
        }
    }

    fn with<V: Send + Sync + 'static>(&mut self, value: V) {
        let value = Arc::new(value);
        self.values.push(Arc::new(move |composer| {
            composer.with_shared(value.clone())
        }));
    }

    async fn resolve(&self, composer: &Composer) -> Result<Arc<T>, Response> {
        let composer = self
            .values
            .iter()
            .fold(composer.clone(), |composer, add| add(&composer));
        composer.require::<T>().await.map_err(unresolved)
    }
}

impl<T> Clone for Resolve<T> {
    fn clone(&self) -> Self {
        Resolve {
            values: self.values.clone(),
            resolves: PhantomData,
        }
    }
}

fn unresolved(error: Error) -> Response {
    #[cfg(feature = "tracing")]
    tracing::error!(%error, "unable to resolve an http dependency");
    let _ = error;
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

/// An axum handler that resolves a `T` from the request's context for every request and
/// lets it answer (Go's `httpsrv.H[T]()`). `T` is registered like any handler, and its
/// lifestyle says whether requests share it.
pub fn handler<T: HttpHandler>() -> ResolvedHandler<T> {
    ResolvedHandler(Resolve::new())
}

/// Resolves an [`HttpHandler`] per request: see [`handler()`].
#[must_use]
pub struct ResolvedHandler<T>(Resolve<T>);

impl<T: HttpHandler> ResolvedHandler<T> {
    /// Makes `value` resolvable while `T` is (Go's `H[T](opts...)`), for a constructor
    /// that takes options. A `single` `T` can't take it, since it would keep the first
    /// one.
    pub fn with<V: Send + Sync + 'static>(mut self, value: V) -> Self {
        self.0.with(value);
        self
    }
}

impl<T: HttpHandler> HttpHandler for ResolvedHandler<T> {
    async fn serve(&self, request: Request, composer: &Composer) -> Response {
        match self.0.resolve(composer).await {
            Ok(handler) => handler.serve(request, composer).await,
            Err(response) => response,
        }
    }
}

/// Tells axum's `Handler` impl for [`ResolvedHandler`] from its others.
#[derive(Debug)]
pub struct ViaMiruken(());

impl<T: HttpHandler, S: Send + Sync + 'static> axum::handler::Handler<ViaMiruken, S>
    for ResolvedHandler<T>
{
    type Future = BoxFuture<'static, Response>;

    fn call(self, request: Request, _: S) -> Self::Future {
        Box::pin(async move {
            match HandlerService(Arc::new(self)).call(request).await {
                Ok(response) => response,
                Err(never) => match never {},
            }
        })
    }
}

impl<T> Clone for ResolvedHandler<T> {
    fn clone(&self) -> Self {
        ResolvedHandler(self.0.clone())
    }
}

impl<T> fmt::Debug for ResolvedHandler<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ResolvedHandler<{}>", std::any::type_name::<T>())
    }
}

/// Middleware that resolves an `M` from the request's context for every request (Go's
/// `httpsrv.M[M]()`): a tower layer, and an [`HttpMiddleware`] for a [`Pipeline`].
pub fn middleware<M: HttpMiddleware>() -> ResolvedMiddleware<M> {
    ResolvedMiddleware(Resolve::new())
}

/// Resolves an [`HttpMiddleware`] per request: see [`middleware()`].
#[must_use]
pub struct ResolvedMiddleware<M>(Resolve<M>);

impl<M: HttpMiddleware> ResolvedMiddleware<M> {
    /// Makes `value` resolvable while `M` is, like [`ResolvedHandler::with`].
    pub fn with<V: Send + Sync + 'static>(mut self, value: V) -> Self {
        self.0.with(value);
        self
    }
}

impl<M: HttpMiddleware> HttpMiddleware for ResolvedMiddleware<M> {
    async fn call(&self, request: Request, composer: &Composer, next: Next) -> Response {
        match self.0.resolve(composer).await {
            Ok(middleware) => middleware.call(request, composer, next).await,
            Err(response) => response,
        }
    }
}

impl<M: HttpMiddleware, S> Layer<S> for ResolvedMiddleware<M> {
    type Service = PipelineService<S>;

    fn layer(&self, inner: S) -> PipelineService<S> {
        Pipeline::new().with(self.clone()).layer(inner)
    }
}

impl<M> Clone for ResolvedMiddleware<M> {
    fn clone(&self) -> Self {
        ResolvedMiddleware(self.0.clone())
    }
}

impl<M> fmt::Debug for ResolvedMiddleware<M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ResolvedMiddleware<{}>", std::any::type_name::<M>())
    }
}

/// An axum extractor for a miruken [`Dependency`] of the request's context, for plain
/// axum handlers (Go's handler functions with dependencies): `Inject<Arc<T>>`,
/// `Inject<Option<Arc<T>>>`, .. A failed resolution is a 500.
///
/// ```
/// use std::sync::Arc;
/// use axum::{routing::get, Router};
/// use miruken_http::{request_scope, Inject};
///
/// struct Motd(&'static str);
///
/// async fn motd(Inject(motd): Inject<Arc<Motd>>) -> &'static str {
///     motd.0
/// }
///
/// let ctx = miruken::Setup::new().with(Motd("be kind")).build();
/// let app: Router = Router::new()
///     .route("/motd", get(motd))
///     .layer(request_scope(ctx));
/// ```
#[derive(Clone, Copy, Debug)]
pub struct Inject<D>(pub D);

impl<D: Dependency, S: Send + Sync> FromRequestParts<S> for Inject<D> {
    type Rejection = Response;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Response> {
        let Some(composer) = request_composer(&parts.extensions) else {
            return Err(MissingRequestContext.into_response());
        };
        let spec = DepSpec::new("http request");
        D::resolve(&composer, &spec)
            .await
            .map(Inject)
            .map_err(unresolved)
    }
}

// ========================================================================= use

/// The service of an [`HttpHandler`].
#[derive(Debug)]
pub struct HandlerService<H>(Arc<H>);

impl<H> Clone for HandlerService<H> {
    fn clone(&self) -> Self {
        HandlerService(self.0.clone())
    }
}

impl<H: HttpHandler> Service<Request> for HandlerService<H> {
    type Response = Response;
    type Error = Infallible;
    type Future = BoxFuture<'static, Result<Response, Infallible>>;

    fn poll_ready(&mut self, _: &mut TaskContext<'_>) -> Poll<Result<(), Infallible>> {
        Poll::Ready(Ok(()))
    }

    fn call(&mut self, request: Request) -> Self::Future {
        let handler = self.0.clone();
        Box::pin(guarded(async move {
            match request_composer(request.extensions()) {
                Some(composer) => handler.serve(request, &composer).await,
                None => MissingRequestContext.into_response(),
            }
        }))
    }
}

/// What [`use_`] returns.
pub type Use<H> = RequestScope<PipelineService<HandlerService<H>>>;

/// A service that gives each request a [child](Context::child) of `ctx` and runs it
/// through `pipeline` to `handler` (Go's `httpsrv.Use`). Mount it with axum's
/// `route_service`, or serve it as it is with
/// [`Server::bind`](crate::serve::Server::bind).
///
/// ```
/// use axum::extract::Request;
/// use miruken::{Composer, Setup};
/// use miruken_http::handler::{use_, Pipeline};
///
/// async fn hello(_: Request, _: Composer) -> &'static str {
///     "Hello"
/// }
///
/// let service = use_(Setup::new().build(), hello, Pipeline::new());
/// let app: axum::Router = axum::Router::new().route_service("/hello", service);
/// ```
pub fn use_<H: HttpHandler>(ctx: Context, handler: H, pipeline: Pipeline) -> Use<H> {
    request_scope(ctx).layer(pipeline.layer(HandlerService(Arc::new(handler))))
}
