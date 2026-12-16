//! Http authentication middleware (Go's `api/http/httpsrv/auth`): an axum layer that
//! logs a request in with a [login flow](miruken::security::login) and stores the
//! resulting [`Subject`] in the [request context](crate::scope).
//!
//! [`Authentication`] holds one or more flows, each bound to a [`Scheme`] that reads
//! the request's credentials:
//!
//! - [`Scheme::Basic`] reads `Authorization: Basic <base64(user:password)>` and answers
//!   the flow's [`NameCallback`](login::NameCallback) and
//!   [`PasswordCallback`](login::PasswordCallback) with them (a
//!   [`NameHandler`] and a [`PasswordHandler`]), for the `login.pwd` module;
//! - [`Scheme::Bearer`] reads `Authorization: Bearer <token>` and answers the
//!   `NameCallback` with the token, as Go does, which the `login.jwt` module reads.
//!
//! A flow is given as a [`Flow`], or by its [alias](Authentication::flow_alias) in the
//! application's configuration.
//!
//! For each request the flows are tried in order. The first whose scheme finds
//! credentials and whose login authenticates the subject wins: the subject (with the
//! scheme added as a credential) is [stored](miruken::Context::store_shared) as
//! `Arc<Subject>` in the request context, the request goes on, and the subject is
//! logged out after the response. A login that fails, or credentials the scheme
//! can't read, end the request with `401` and a `WWW-Authenticate` challenge whose
//! `error_description` says why. A login that succeeds but leaves the subject
//! unauthenticated (a wrong password, for `login.pwd`) moves on to the next flow.
//!
//! When no flow authenticates the request, a [required](Authentication::required)
//! authentication answers `401` with a challenge for every scheme; otherwise the
//! request goes on with an anonymous (unauthenticated) subject.
//!
//! The layer needs the [`request_scope`](crate::scope::request_scope) layer outside
//! it (added *after* it, since axum's last layer runs first); without one it answers
//! `500`.
//!
//! ```
//! use axum::routing::get;
//! use axum::Router;
//! use miruken::security::login::{Flow, ModuleEntry};
//! use miruken::security::{password, Subject, User};
//! use miruken_http::auth::Authentication;
//! use miruken_http::scope::{request_scope, RequestContext};
//! use serde_json::json;
//!
//! async fn hello(RequestContext(ctx): RequestContext) -> String {
//!     let subject = ctx.require::<Subject>().await.unwrap();
//!     match subject.first::<User>() {
//!         Some(user) => format!("Hello {}", user.name()),
//!         None => "Hello World".to_owned(),
//!     }
//! }
//!
//! let flow = Flow(vec![ModuleEntry::new(password::MODULE)
//!     .option("credentials", json!({ "user": "password" }))]);
//! let ctx = miruken::Setup::new().install(password::Feature).build();
//! let app: Router = Router::new()
//!     .route("/", get(hello))
//!     .layer(Authentication::flow(flow).basic())
//!     .layer(request_scope(ctx));
//! # use miruken::security::Principal;
//! ```

use std::convert::Infallible;
use std::fmt;
use std::future::Future;
use std::sync::Arc;
use std::task::{Context as TaskContext, Poll};

use axum::http::header::{AUTHORIZATION, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, HeaderValue, Request, StatusCode};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use futures::future::BoxFuture;
use miruken::security::login::{self, Flow, NameHandler, PasswordHandler};
use miruken::security::Subject;
use miruken::{handler, Composer, Context, Error, Setup};
use tower_layer::Layer;
use tower_service::Service;

use crate::handler::{HttpMiddleware, Next};
use crate::scope::RequestContext;

/// How a request carries its credentials (Go's `auth.Scheme`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Scheme {
    /// `Authorization: Basic ..`: a user name and password (Go's `auth.Basic`).
    Basic { realm: Option<String> },
    /// `Authorization: Bearer ..`: an opaque token (Go's `auth.Bearer`).
    Bearer { realm: Option<String> },
}

/// What a scheme read from a request.
enum Accepted {
    Basic { username: String, password: Vec<u8> },
    Bearer(String),
}

impl Scheme {
    /// The scheme's name in `Authorization` and `WWW-Authenticate` headers.
    pub fn name(&self) -> &'static str {
        match self {
            Scheme::Basic { .. } => "Basic",
            Scheme::Bearer { .. } => "Bearer",
        }
    }

    fn realm(&self) -> Option<&str> {
        match self {
            Scheme::Basic { realm } | Scheme::Bearer { realm } => realm.as_deref(),
        }
    }

    /// `None` when the request has no credentials for this scheme; an error when it
    /// has some that can't be read.
    fn accept(&self, headers: &HeaderMap) -> Option<Result<Accepted, String>> {
        let value = headers.get(AUTHORIZATION)?.to_str().ok()?;
        let (name, rest) = value.split_once(' ')?;
        if !name.eq_ignore_ascii_case(self.name()) {
            return None;
        }
        let rest = rest.trim();
        Some(match self {
            Scheme::Basic { .. } => decode_basic(rest),
            Scheme::Bearer { .. } if rest.is_empty() => Err("missing token".into()),
            Scheme::Bearer { .. } => Ok(Accepted::Bearer(rest.to_owned())),
        })
    }

    /// The `WWW-Authenticate` value challenging for this scheme (Go's
    /// `WriteWWWAuthenticateHeader`).
    fn challenge(&self, error: Option<&str>) -> Option<HeaderValue> {
        let mut params = Vec::new();
        if let Some(realm) = self.realm() {
            params.push(format!("realm=\"{}\"", quoted(realm)));
        }
        if let Some(error) = error.filter(|e| !e.is_empty()) {
            params.push(format!("error_description=\"{}\"", quoted(error)));
        }
        let mut value = self.name().to_owned();
        if !params.is_empty() {
            value.push(' ');
            value.push_str(&params.join(", "));
        }
        HeaderValue::from_str(&value).ok()
    }
}

/// `s` made safe for a quoted header parameter.
fn quoted(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '"' | '\\' => '\'',
            c if c.is_ascii_graphic() || c == ' ' => c,
            _ => '?',
        })
        .collect()
}

fn decode_basic(encoded: &str) -> Result<Accepted, String> {
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .map_err(|_| "invalid basic credentials".to_owned())?;
    let decoded = String::from_utf8(decoded).map_err(|_| "invalid basic credentials".to_owned())?;
    let (username, password) = decoded
        .split_once(':')
        .ok_or_else(|| "invalid basic credentials".to_owned())?;
    Ok(Accepted::Basic {
        username: username.to_owned(),
        password: password.as_bytes().to_vec(),
    })
}

impl Accepted {
    /// Answers the login flow's callbacks with the credentials.
    fn install(self, ctx: &Context) {
        match self {
            Accepted::Basic { username, password } => {
                ctx.add_handler(NameHandler::new(username));
                ctx.add_handler(PasswordHandler::new(password));
            }
            Accepted::Bearer(token) => ctx.add_handler(NameHandler::new(token)),
        }
    }
}

/// A login flow, or where the configuration has it.
#[derive(Clone, Debug)]
enum FlowSource {
    Flow(Flow),
    Alias(String),
}

impl FlowSource {
    fn context(&self) -> Result<login::Context, Error> {
        match self {
            FlowSource::Flow(flow) => login::Context::new(flow.clone()),
            FlowSource::Alias(alias) => Ok(login::Context::from_config(alias)),
        }
    }

    /// Whether a login failed because the configuration has no valid flow, or (not
    /// handled) there is no configuration.
    fn is_fault(&self, cause: &Error) -> bool {
        matches!(self, FlowSource::Alias(_))
            && matches!(cause, Error::Config(_) | Error::NotHandled { .. })
    }
}

#[derive(Clone, Debug)]
struct FlowSpec {
    flow: FlowSource,
    scheme: Scheme,
}

/// Authenticates requests with login flows (Go's `auth.Authentication`): an axum
/// layer. See the [module docs](self).
#[derive(Clone, Debug, Default)]
#[must_use]
pub struct Authentication {
    flows: Vec<FlowSpec>,
    required: bool,
}

impl Authentication {
    /// Starts an authentication with `flow` (Go's `auth.WithFlow`); pick its scheme on
    /// the returned builder.
    pub fn flow(flow: Flow) -> FlowBuilder {
        Authentication::default().with_flow(flow)
    }

    /// Adds another flow, tried after the ones already added.
    pub fn with_flow(self, flow: Flow) -> FlowBuilder {
        FlowBuilder {
            auth: self,
            flow: FlowSource::Flow(flow),
        }
    }

    /// Starts an authentication with the flow at `alias` in the application's
    /// configuration, such as `login.flow1` (Go's `auth.WithFlowAlias`).
    ///
    /// It is loaded through the [`config::Feature`](miruken::config::Feature) when a request
    /// has credentials for its scheme; one that is missing or invalid answers `500`.
    ///
    /// # Panics
    ///
    /// When `alias` is empty.
    pub fn flow_alias(alias: impl Into<String>) -> FlowBuilder {
        Authentication::default().with_flow_alias(alias)
    }

    /// Adds another flow from the configuration, like
    /// [`flow_alias`](Authentication::flow_alias).
    ///
    /// # Panics
    ///
    /// When `alias` is empty.
    pub fn with_flow_alias(self, alias: impl Into<String>) -> FlowBuilder {
        let alias = alias.into();
        assert!(!alias.is_empty(), "flow alias cannot be empty");
        FlowBuilder {
            auth: self,
            flow: FlowSource::Alias(alias),
        }
    }

    /// Answers `401` when no flow authenticates the request, instead of going on
    /// anonymously.
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    fn unauthorized(&self, scheme: Option<(&Scheme, &str)>) -> Response {
        let mut response = StatusCode::UNAUTHORIZED.into_response();
        let headers = response.headers_mut();
        match scheme {
            Some((scheme, error)) => {
                if let Some(value) = scheme.challenge(Some(error)) {
                    headers.append(WWW_AUTHENTICATE, value);
                }
            }
            None => {
                for spec in &self.flows {
                    if let Some(value) = spec.scheme.challenge(None) {
                        headers.append(WWW_AUTHENTICATE, value);
                    }
                }
            }
        }
        response
    }
}

impl Authentication {
    /// Logs `request` in and goes on with `next`, or answers it.
    async fn run<B, E, F>(
        &self,
        request: Request<B>,
        next: impl FnOnce(Request<B>) -> F,
    ) -> Result<Response, E>
    where
        F: Future<Output = Result<Response, E>>,
    {
        let Some(RequestContext(ctx)) = request.extensions().get::<RequestContext>().cloned()
        else {
            return Ok((
                StatusCode::INTERNAL_SERVER_ERROR,
                "authentication needs the `request_scope` layer",
            )
                .into_response());
        };
        for spec in &self.flows {
            let accepted = match spec.scheme.accept(request.headers()) {
                None => continue,
                Some(Err(error)) => return Ok(self.unauthorized(Some((&spec.scheme, &error)))),
                Some(Ok(accepted)) => accepted,
            };
            let login = match spec.flow.context() {
                Ok(login) => login,
                Err(error) => return Ok(misconfigured(&error)),
            };
            // The callbacks' answers live in a child, so they don't leak into
            // the request's context.
            let login_ctx = ctx.child();
            accepted.install(&login_ctx);
            match login.login(&login_ctx).await {
                Ok(subject) if subject.authenticated() => {
                    subject.add_credential(spec.scheme.clone());
                    ctx.store_shared(subject);
                    let response = next(request).await;
                    let _ = login.logout(&login_ctx).await;
                    login_ctx.end();
                    return response;
                }
                Ok(_) => login_ctx.end(),
                // The server's fault, and nothing to tell the client about.
                Err(Error::LoginFailed(cause)) if spec.flow.is_fault(&cause) => {
                    login_ctx.end();
                    return Ok(misconfigured(&cause));
                }
                Err(error) => {
                    login_ctx.end();
                    let error = describe(&error);
                    return Ok(self.unauthorized(Some((&spec.scheme, &error))));
                }
            }
        }
        if self.required {
            return Ok(self.unauthorized(None));
        }
        ctx.store_shared(Arc::new(Subject::new()));
        next(request).await
    }
}

/// Installed as a feature, it is the authentication of [`serve()`](crate::serve()) and
/// [`app`](crate::app), and can be resolved.
impl miruken::Feature for Authentication {
    fn install(self, setup: Setup) -> Setup {
        setup.instance(Installed(Arc::new(self)))
    }

    fn depends_on(&self) -> Vec<Box<dyn miruken::DynFeature>> {
        vec![Box::new(crate::Feature::new())]
    }
}

/// Provides the installed [`Authentication`].
struct Installed(Arc<Authentication>);

#[handler(no_constructor)]
impl Installed {
    #[provides]
    fn authentication(&self) -> Arc<Authentication> {
        self.0.clone()
    }
}

/// Picks the [`Scheme`] of a flow added to an [`Authentication`] (Go's
/// `auth.FlowBuilder`).
#[derive(Debug)]
#[must_use]
pub struct FlowBuilder {
    auth: Authentication,
    flow: FlowSource,
}

impl FlowBuilder {
    pub fn scheme(mut self, scheme: Scheme) -> Authentication {
        self.auth.flows.push(FlowSpec {
            flow: self.flow,
            scheme,
        });
        self.auth
    }

    pub fn basic(self) -> Authentication {
        self.scheme(Scheme::Basic { realm: None })
    }

    pub fn basic_in_realm(self, realm: impl Into<String>) -> Authentication {
        self.scheme(Scheme::Basic {
            realm: Some(realm.into()),
        })
    }

    pub fn bearer(self) -> Authentication {
        self.scheme(Scheme::Bearer { realm: None })
    }

    pub fn bearer_in_realm(self, realm: impl Into<String>) -> Authentication {
        self.scheme(Scheme::Bearer {
            realm: Some(realm.into()),
        })
    }
}

impl<S> Layer<S> for Authentication {
    type Service = AuthenticationService<S>;

    fn layer(&self, inner: S) -> AuthenticationService<S> {
        AuthenticationService {
            auth: Arc::new(self.clone()),
            inner,
        }
    }
}

/// The service [`Authentication`] wraps around an inner service.
#[derive(Clone)]
pub struct AuthenticationService<S> {
    auth: Arc<Authentication>,
    inner: S,
}

impl<S: fmt::Debug> fmt::Debug for AuthenticationService<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthenticationService")
            .field("auth", &self.auth)
            .field("inner", &self.inner)
            .finish()
    }
}

/// The answer when a flow itself is wrong.
fn misconfigured(error: &Error) -> Response {
    #[cfg(feature = "tracing")]
    tracing::error!(%error, "invalid login flow");
    let _ = error;
    StatusCode::INTERNAL_SERVER_ERROR.into_response()
}

/// The message of a login failure, without the "login failed" wrapping.
fn describe(error: &Error) -> String {
    match error {
        Error::LoginFailed(cause) => cause.to_string(),
        error => error.to_string(),
    }
}

impl<S, B> Service<Request<B>> for AuthenticationService<S>
where
    S: Service<Request<B>, Response = Response> + Clone + Send + 'static,
    S::Error: Send,
    S::Future: Send + 'static,
    B: Send + 'static,
{
    type Response = Response;
    type Error = S::Error;
    type Future = BoxFuture<'static, Result<Response, S::Error>>;

    fn poll_ready(&mut self, cx: &mut TaskContext<'_>) -> Poll<Result<(), S::Error>> {
        self.inner.poll_ready(cx)
    }

    fn call(&mut self, request: Request<B>) -> Self::Future {
        let auth = self.auth.clone();
        let clone = self.inner.clone();
        let mut inner = std::mem::replace(&mut self.inner, clone);
        Box::pin(async move { auth.run(request, |request| inner.call(request)).await })
    }
}

/// Authentication in a [`Pipeline`](crate::handler::Pipeline), as Go's
/// `httpsrv.Use(ctx, handler, auth)`.
impl HttpMiddleware for Authentication {
    async fn call(&self, request: axum::extract::Request, _: &Composer, next: Next) -> Response {
        let next = |request| async move { Ok::<_, Infallible>(next.run(request).await) };
        match self.run(request, next).await {
            Ok(response) => response,
            Err(never) => match never {},
        }
    }
}
