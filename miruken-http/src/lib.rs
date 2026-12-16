//! HTTP transport for [miruken] messages (a port of miruken-go's `api/http`
//! packages), on axum (server) and reqwest (client).
//!
//! - [`server::router`] serves `POST /process` and `POST /publish`: the body is the
//!   polymorphic envelope `{"payload": {"@type": .., ..}}` that
//!   [`Json::encode_message`](miruken::api::json::Json::encode_message) writes, the
//!   message is sent (or published) through the context, and the response comes back in
//!   the same envelope. Failures are answered with `{"payload": <error surrogate>}` and a
//!   status code from [`server::StatusCodeMapper`], which applications can override.
//! - [`client::HttpRouter`] routes [`Routed`](miruken::api::Routed) messages whose route
//!   is an `http://` or `https://` url to such a server.
//!   Its requests go through a pipeline of [`client::HttpPolicy`]s
//!   ([`client::BasicAuth`], [`client::WithClient`] or an application's own).
//! - [`scope::request_scope`] gives every request its own child context, available
//!   to axum handlers as the [`RequestContext`] extractor and used by the server.
//! - [`handler::<T>()`](handler()) and [`middleware::<M>()`](middleware()) resolve http
//!   handlers and middleware through miruken, per request.
//! - [`serve()`] serves the messages of a context, with Go's timeouts ([`ServerConfig`]),
//!   and [`Server`] any router.
//! - With the `security` feature, `auth::Authentication` logs requests in with Basic
//!   or Bearer credentials, and access denied is answered with 401 or 403.
//! - With the `openapi` feature, `openapi::ApiSchema` collects the json schemas of the
//!   messages, and `openapi::docs_router` serves an OpenAPI 3.1 document for them and
//!   Swagger UI.
//!
//! Both need the message types registered for polymorphic json, so [`Feature`] wraps a
//! [`json::Feature`]:
//!
//! ```no_run
//! use miruken::api::Routed;
//! use miruken::{handler, Setup};
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Serialize, Deserialize)]
//! struct GetQuote { symbol: String }
//! #[derive(Serialize, Deserialize)]
//! struct Quote { symbol: String, value: u32 }
//!
//! #[derive(Default)]
//! struct Quotes;
//!
//! #[handler]
//! impl Quotes {
//!     #[handles]
//!     fn quote(get: &GetQuote) -> Quote {
//!         Quote { symbol: get.symbol.clone(), value: 42 }
//!     }
//! }
//!
//! fn feature() -> miruken_http::Feature {
//!     miruken_http::Feature::new()
//!         .register::<GetQuote>("test.GetQuote")
//!         .register::<Quote>("test.Quote")
//! }
//!
//! # async fn run() -> Result<(), Box<dyn std::error::Error>> {
//! // Server
//! let server = Setup::new().install(feature()).handler::<Quotes>().build();
//! let config = miruken_http::ServerConfig::new().addr("127.0.0.1:8080");
//! tokio::spawn(miruken_http::serve(server, config));
//!
//! // Client
//! let client = Setup::new().install(feature()).build();
//! let routed = Routed::new(GetQuote { symbol: "MSFT".into() }, "http://127.0.0.1:8080");
//! let quote = client.send_routed(&routed).await?.await?;
//! assert_eq!(quote.get::<Quote>().ok_or("not a Quote")?.value, 42);
//! # Ok(())
//! # }
//! ```

#![warn(clippy::unwrap_used, clippy::expect_used)]
#![warn(clippy::mod_module_files)]
#![warn(missing_debug_implementations)]

#[cfg(feature = "security")]
pub mod auth;
pub mod client;
pub mod handler;
#[cfg(feature = "openapi")]
pub mod openapi;
pub mod scope;
pub mod serve;
pub mod server;

use std::any::Any;
use std::fmt;

use miruken::api::json;
use miruken::Setup;

pub use client::{BasicAuth, HttpOptions, HttpPolicy, HttpRouter, WithClient};
pub use handler::{handler, middleware, use_, HttpHandler, HttpMiddleware, Inject, Next, Pipeline};
pub use scope::{request_scope, RequestContext};
pub use serve::{app, serve, Server, ServerConfig};
pub use server::{router, StatusCodeMapper, STATUS_CODE};

/// Installs http support: polymorphic json (the wrapped
/// [`json::Feature`], which also installs `api::Feature`), the
/// [`StatusCodeMapper`] used by the [server](server::router) and the
/// [`HttpRouter`] client (Go's `http.Feature()` and `httpsrv.Feature()`).
///
/// Message types are registered here, or on a `json::Feature` given to
/// [`with_json`](Feature::with_json). A context has one json feature: each holds its
/// own type registry, so a `json::Feature` the application installs itself replaces
/// this one's, registered types included.
#[must_use]
pub struct Feature {
    json: json::Feature,
}

impl Feature {
    pub fn new() -> Self {
        Self::with_json(json::Feature::new())
    }

    /// Uses `json` (with its registered types) for the json support.
    pub fn with_json(json: json::Feature) -> Self {
        Feature { json }
    }

    /// Registers a message or response type for polymorphic json
    /// ([`json::Feature::register`]).
    pub fn register<T>(mut self, id: &str) -> Self
    where
        T: serde::Serialize + serde::de::DeserializeOwned + Any + Send + Sync,
    {
        self.json = self.json.register::<T>(id);
        self
    }
}

impl Default for Feature {
    fn default() -> Self {
        Self::new()
    }
}

impl miruken::Feature for Feature {
    fn install(self, setup: Setup) -> Setup {
        setup.handler::<StatusCodeMapper>().handler::<HttpRouter>()
    }

    fn depends_on(&self) -> Vec<Box<dyn miruken::DynFeature>> {
        vec![Box::new(self.json.clone())]
    }
}

impl fmt::Debug for Feature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Feature").field("json", &self.json).finish()
    }
}
