//! OpenAPI for the [server](crate::server::router) (Go's `httpsrv/openapi` and
//! `httpsrv/openapi/ui`), behind the `openapi` feature.
//!
//! - [`ApiSchema`] collects the json schema of every message and response type, from
//!   [`schemars`]. Register each message with the same id it has for polymorphic json
//!   ([`Feature::register`](crate::Feature::register)), and install the `ApiSchema` in
//!   the context.
//! - [`ApiSchema::document`] (or [`ApiSchema::openapi`] from a composer) builds an
//!   OpenAPI 3.1 document for `POST /process` and `POST /publish`, as a
//!   [`serde_json::Value`].
//! - [`docs_router`] serves it at `GET /openapi.json`, and Swagger UI at `GET /docs`.
//!
//! ```
//! use miruken::Setup;
//! use miruken_http::openapi::{docs_router, ApiSchema};
//! use schemars::JsonSchema;
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Serialize, Deserialize, JsonSchema)]
//! struct GetQuote { symbol: String }
//! #[derive(Serialize, Deserialize, JsonSchema)]
//! struct Quote { symbol: String, value: u32 }
//!
//! let ctx = Setup::new()
//!     .install(
//!         miruken_http::Feature::new()
//!             .register::<GetQuote>("test.GetQuote")
//!             .register::<Quote>("test.Quote"),
//!     )
//!     .install(
//!         ApiSchema::new()
//!             .title("Quotes")
//!             .register::<GetQuote, Quote>("test.GetQuote")
//!             .register_example(GetQuote { symbol: "MSFT".into() }),
//!     )
//!     .build();
//! let app = miruken_http::router(ctx.clone()).merge(docs_router(ctx));
//! # let _ = app;
//! ```

use std::any::{Any, TypeId};
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use miruken::api::json::TypeRegistry;
use miruken::{handler, Composer, Context, Error, Setup};
use schemars::generate::SchemaSettings;
use schemars::{JsonSchema, SchemaGenerator};
use serde::Serialize;
use serde_json::{json, Map, Value};

pub use schemars;

/// Where the schemas of message types are written in the document.
const SCHEMAS: &str = "#/components/schemas/";
const ERROR_SCHEMA: &str = "json.Error";
const OUTCOME_SCHEMA: &str = "json.Outcome";
const OUTCOME_FIELD_SCHEMA: &str = "json.OutcomeField";

/// The json schemas of the messages served over http (the first part of Go's
/// `openapi.Installer`), and the information for the OpenAPI document built from them.
///
/// [`register`](ApiSchema::register) pairs with
/// [`Feature::register`](crate::Feature::register): give a message the id it has for
/// polymorphic json. Schemas of the types it uses go to the document's
/// `components/schemas`, named by `schemars` (the Rust type's name).
///
/// Install it as a [`miruken::Feature`]: it's then resolved as `Arc<ApiSchema>`, as the
/// json feature provides its `TypeRegistry`.
#[must_use]
pub struct ApiSchema {
    title: String,
    version: String,
    description: Option<String>,
    // `SchemaGenerator` is `Send` but not `Sync`; it is only touched through
    // `get_mut` while registering.
    generator: Mutex<SchemaGenerator>,
    definitions: Map<String, Value>,
    messages: Vec<MessageSchema>,
}

/// One registered message: its type id, the schemas of the request and its response,
/// and their examples.
pub struct MessageSchema {
    id: String,
    request_type: TypeId,
    request: Value,
    request_example: Option<Value>,
    response: Option<ResponseSchema>,
}

struct ResponseSchema {
    type_id: TypeId,
    schema: Value,
    /// The response's id for polymorphic json, from the json feature's registry.
    id: fn(&TypeRegistry) -> Option<String>,
    example: Option<Value>,
}

fn id_of<T: 'static>(types: &TypeRegistry) -> Option<String> {
    types.id_of::<T>().map(str::to_owned)
}

impl ApiSchema {
    /// An empty registry, documented as "miruken api" version "0.0.0" (Go's default).
    pub fn new() -> Self {
        let settings = SchemaSettings::draft2020_12().with(|s| {
            s.definitions_path = "/components/schemas".into();
            s.meta_schema = None;
        });
        ApiSchema {
            title: "miruken api".into(),
            version: "0.0.0".into(),
            description: None,
            generator: Mutex::new(settings.into_generator()),
            definitions: Map::new(),
            messages: Vec::new(),
        }
    }

    /// The document's `info.title`.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = title.into();
        self
    }

    /// The document's `info.version`.
    pub fn version(mut self, version: impl Into<String>) -> Self {
        self.version = version.into();
        self
    }

    /// The document's `info.description`.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Registers the message `Req`, with polymorphic json id `id`, answered with `Res`.
    /// Use `()` as `Res` for a message without a response (a command or a
    /// notification). The response's id is taken from the json feature's registry
    /// when the document is built.
    ///
    /// Registering the same id again replaces the earlier registration.
    pub fn register<Req, Res>(mut self, id: &str) -> Self
    where
        Req: JsonSchema + Any,
        Res: JsonSchema + Any,
    {
        let generator = self
            .generator
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner);
        let request = generator.subschema_for::<Req>().to_value();
        let response = (TypeId::of::<Res>() != TypeId::of::<()>()).then(|| ResponseSchema {
            type_id: TypeId::of::<Res>(),
            schema: generator.subschema_for::<Res>().to_value(),
            id: id_of::<Res>,
            example: None,
        });
        self.definitions = generator.definitions().clone();
        self.messages.retain(|m| m.id != id);
        self.messages.push(MessageSchema {
            id: id.into(),
            request_type: TypeId::of::<Req>(),
            request,
            request_example: None,
            response,
        });
        self
    }

    /// Adds `example` to the document, for every registered message, or response, of
    /// its type. The type id is added when the document is built.
    ///
    /// # Panics
    ///
    /// If no registered message or response is a `T` (register it first), or `example`
    /// fails to serialize: both are programming errors.
    pub fn register_example<T: Serialize + Any>(mut self, example: T) -> Self {
        let value = match serde_json::to_value(&example) {
            Ok(value) => value,
            Err(e) => panic!(
                "example of {} failed to serialize: {e}",
                std::any::type_name::<T>()
            ),
        };
        let type_id = TypeId::of::<T>();
        let mut found = false;
        for message in &mut self.messages {
            if message.request_type == type_id {
                message.request_example = Some(value.clone());
                found = true;
            }
            if let Some(response) = message.response.as_mut() {
                if response.type_id == type_id {
                    response.example = Some(value.clone());
                    found = true;
                }
            }
        }
        assert!(
            found,
            "example of {} given before registering it as a message or response",
            std::any::type_name::<T>()
        );
        self
    }

    /// The registered messages, in registration order.
    pub fn messages(&self) -> impl Iterator<Item = &MessageSchema> {
        self.messages.iter()
    }

    /// The registered message with type id `id`.
    pub fn message(&self, id: &str) -> Option<&MessageSchema> {
        self.messages.iter().find(|m| m.id == id)
    }

    /// The schemas of the types the messages use, by name: the document's
    /// `components/schemas` (besides the error surrogates). Message schemas refer to them
    /// as `#/components/schemas/<name>`.
    pub fn definitions(&self) -> &Map<String, Value> {
        &self.definitions
    }

    /// The schema named `name` in [`definitions`](ApiSchema::definitions), or, for a
    /// `$ref` to one, the schema it refers to.
    pub fn resolve_schema<'s>(&'s self, schema: &'s Value) -> Option<&'s Value> {
        match schema.get("$ref").and_then(Value::as_str) {
            Some(reference) => reference
                .strip_prefix(SCHEMAS)
                .and_then(|name| self.definitions.get(name)),
            None => Some(schema),
        }
    }
}

impl MessageSchema {
    /// The message's id for polymorphic json.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The message's schema: a `$ref` into the definitions, or an inline schema.
    pub fn request(&self) -> &Value {
        &self.request
    }

    /// The response's schema, or `None` when the message has no response.
    pub fn response(&self) -> Option<&Value> {
        self.response.as_ref().map(|r| &r.schema)
    }

    /// The message's example, without its type id.
    pub fn example(&self) -> Option<&Value> {
        self.request_example.as_ref()
    }

    /// The response's example, without its type id.
    pub fn response_example(&self) -> Option<&Value> {
        self.response.as_ref().and_then(|r| r.example.as_ref())
    }
}

// ==================================================================== document

impl ApiSchema {
    /// The OpenAPI 3.1 document for [`router`](crate::server::router)'s `POST /process`
    /// and `POST /publish` (Go's generated `openapi3.T`), with response type ids from
    /// `types` (the json feature's registry).
    ///
    /// - Both take `{"payload": <message>}`, the message being one of the registered
    ///   messages with its `@type` (a `oneOf`), with any examples.
    /// - `/process` answers `200 {"payload": <response>}`, one of the registered
    ///   responses, or `{}` for messages without one. `/publish` answers `200 {}`.
    /// - Failures are `{"payload": <error surrogate>}` with the status codes of
    ///   [`default_status_code`](crate::server::default_status_code): `json.Error` for
    ///   400, 404 (`/process` only) and 500, and `json.Outcome` for 422. 415 is plain
    ///   text. With the `security` feature, 401 and 403 are documented too.
    pub fn document(&self, types: &TypeRegistry) -> Value {
        let mut schemas = self.definitions.clone();
        schemas.extend(error_schemas());

        let mut requests = Vec::new();
        let mut examples = Map::new();
        let mut responses = Vec::new();
        let mut response_ids = Vec::new();
        for message in &self.messages {
            requests.push(self.payload_schema(&message.request, Some(&message.id)));
            if let Some(example) = &message.request_example {
                examples.insert(
                    message.id.clone(),
                    json!({ "value": { "payload": with_type(example, Some(&message.id)) } }),
                );
            }
            let Some(response) = &message.response else {
                continue;
            };
            let id = (response.id)(types);
            if id.is_some() && response_ids.contains(&id) {
                continue;
            }
            responses.push(self.payload_schema(&response.schema, id.as_deref()));
            response_ids.push(id);
        }

        let mut message_body = json!({
            "schema": {
                "type": "object",
                "required": ["payload"],
                "properties": { "payload": { "oneOf": requests } },
            },
        });
        if !examples.is_empty() {
            message_body["examples"] = Value::Object(examples);
        }

        let mut info = json!({ "title": self.title, "version": self.version });
        if let Some(description) = &self.description {
            info["description"] = json!(description);
        }

        let process_ok = if responses.is_empty() {
            "NoResponse"
        } else {
            "Response"
        };
        json!({
            "openapi": "3.1.0",
            "info": info,
            "paths": {
                "/process": {
                    "post": operation(
                        "process",
                        "Sends the message to its handler and answers its response.",
                        process_ok,
                        true,
                    ),
                },
                "/publish": {
                    "post": operation(
                        "publish",
                        "Publishes the message to every handler.",
                        "NoResponse",
                        false,
                    ),
                },
            },
            "components": {
                "schemas": schemas,
                "requestBodies": {
                    "Message": {
                        "description": "A message: one of the registered types, with its `@type`.",
                        "required": true,
                        "content": { "application/json": message_body },
                    },
                },
                "responses": response_components(responses),
            },
        })
    }

    /// [`document`](ApiSchema::document) for the `ApiSchema` and json registry
    /// `composer` provides.
    ///
    /// # Errors
    ///
    /// [`Error::NotHandled`] when either isn't installed.
    pub async fn openapi(composer: &Composer) -> Result<Value, Error> {
        let schema = composer.require::<ApiSchema>().await?;
        let types = composer.require::<TypeRegistry>().await?;
        Ok(schema.document(&types))
    }

    /// A payload: the type's schema with its `@type`; arrays as
    /// `{"@type", "@values"}`, as `Json::encode_message` writes them.
    fn payload_schema(&self, schema: &Value, id: Option<&str>) -> Value {
        let type_field = match id {
            Some(id) => json!({ "type": "string", "const": id }),
            None => json!({ "type": "string" }),
        };
        let is_array = self
            .resolve_schema(schema)
            .and_then(|s| s.get("type"))
            .is_some_and(|t| t == "array");
        let mut payload = if is_array {
            json!({
                "type": "object",
                "required": ["@type", "@values"],
                "properties": { "@type": type_field, "@values": schema },
            })
        } else {
            json!({
                "allOf": [
                    schema,
                    {
                        "type": "object",
                        "required": ["@type"],
                        "properties": { "@type": type_field },
                    },
                ],
            })
        };
        if let Some(id) = id {
            payload["title"] = json!(id);
        }
        payload
    }
}

/// `value` with `@type` first (`@values` for arrays).
fn with_type(value: &Value, id: Option<&str>) -> Value {
    let Some(id) = id else {
        return value.clone();
    };
    let mut typed = Map::new();
    typed.insert("@type".into(), json!(id));
    match value {
        Value::Object(fields) => typed.extend(fields.clone()),
        other => {
            typed.insert("@values".into(), other.clone());
        }
    }
    Value::Object(typed)
}

fn operation(id: &str, summary: &str, ok: &str, process: bool) -> Value {
    let mut responses = Map::new();
    let mut add = |status: &str, name: &str| {
        responses.insert(
            status.into(),
            json!({ "$ref": format!("#/components/responses/{name}") }),
        );
    };
    add("200", ok);
    add("400", "BadRequest");
    #[cfg(feature = "security")]
    {
        add("401", "Unauthorized");
        add("403", "Forbidden");
    }
    if process {
        add("404", "NotHandled");
    }
    add("415", "UnsupportedMediaType");
    add("422", "ValidationError");
    add("500", "GenericError");
    json!({
        "operationId": id,
        "summary": summary,
        "requestBody": { "$ref": "#/components/requestBodies/Message" },
        "responses": responses,
    })
}

fn error_response(description: &str, schema: &str) -> Value {
    json!({
        "description": description,
        "content": {
            "application/json": {
                "schema": {
                    "type": "object",
                    "required": ["payload"],
                    "properties": { "payload": { "$ref": format!("{SCHEMAS}{schema}") } },
                },
            },
        },
    })
}

fn response_components(responses: Vec<Value>) -> Value {
    let mut components = Map::new();
    let mut add = |name: &str, value: Value| {
        components.insert(name.into(), value);
    };
    if !responses.is_empty() {
        add(
            "Response",
            json!({
                "description": "The handler's response; `{}` when the message has none.",
                "content": {
                    "application/json": {
                        "schema": {
                            "type": "object",
                            "properties": { "payload": { "oneOf": responses } },
                        },
                    },
                },
            }),
        );
    }
    add(
        "NoResponse",
        json!({
            "description": "Empty response",
            "content": {
                "application/json": { "schema": { "type": "object", "maxProperties": 0 } },
            },
        }),
    );
    add(
        "BadRequest",
        error_response(
            "Malformed json, an unknown `@type` or no `Content-Type`",
            ERROR_SCHEMA,
        ),
    );
    #[cfg(feature = "security")]
    {
        add(
            "Unauthorized",
            error_response("Access denied, not authenticated", ERROR_SCHEMA),
        );
        add(
            "Forbidden",
            error_response("Access denied, authenticated", ERROR_SCHEMA),
        );
    }
    add(
        "NotHandled",
        error_response("No handler for the message", ERROR_SCHEMA),
    );
    add(
        "UnsupportedMediaType",
        json!({
            "description": "A `Content-Type` other than `application/json`",
            "content": { "text/plain": { "schema": { "type": "string" } } },
        }),
    );
    add(
        "ValidationError",
        error_response("Validation failed", OUTCOME_SCHEMA),
    );
    add(
        "GenericError",
        error_response("Oops ... something went wrong", ERROR_SCHEMA),
    );
    Value::Object(components)
}

/// The `json.Error` and `json.Outcome` surrogates the server writes errors with.
fn error_schemas() -> Map<String, Value> {
    let mut schemas = Map::new();
    schemas.insert(
        ERROR_SCHEMA.into(),
        json!({
            "type": "object",
            "required": ["@type", "Message"],
            "properties": {
                "@type": { "type": "string", "const": "json.Error" },
                "Message": { "type": "string" },
            },
            "example": { "@type": "json.Error", "Message": "Something bad happened." },
        }),
    );
    schemas.insert(
        OUTCOME_SCHEMA.into(),
        json!({
            "type": "object",
            "required": ["@type", "@values"],
            "properties": {
                "@type": { "type": "string", "const": "json.Outcome" },
                "@values": {
                    "type": "array",
                    "items": { "$ref": format!("{SCHEMAS}{OUTCOME_FIELD_SCHEMA}") },
                },
            },
        }),
    );
    schemas.insert(
        OUTCOME_FIELD_SCHEMA.into(),
        json!({
            "type": "object",
            "required": ["PropertyName"],
            "properties": {
                "PropertyName": { "type": "string" },
                "Errors": { "type": ["array", "null"], "items": { "type": "string" } },
                "Nested": {
                    "type": ["array", "null"],
                    "items": { "$ref": format!("{SCHEMAS}{OUTCOME_FIELD_SCHEMA}") },
                },
            },
        }),
    );
    schemas
}

// ===================================================================== feature

/// Provides the installed [`ApiSchema`].
struct ApiSchemas(Arc<ApiSchema>);

#[handler(no_constructor)]
impl ApiSchemas {
    #[provides]
    fn schema(&self) -> Arc<ApiSchema> {
        self.0.clone()
    }
}

impl miruken::Feature for ApiSchema {
    fn install(self, setup: Setup) -> Setup {
        setup.instance(ApiSchemas(Arc::new(self)))
    }
}

impl Default for ApiSchema {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Debug for ApiSchema {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiSchema")
            .field("title", &self.title)
            .field("version", &self.version)
            .field("messages", &self.messages)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for MessageSchema {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageSchema")
            .field("id", &self.id)
            .field("request", &self.request)
            .field("response", &self.response())
            .finish_non_exhaustive()
    }
}

// ======================================================================= serve

/// An axum router serving the OpenAPI document of `ctx`'s [`ApiSchema`] at
/// `GET /openapi.json`, and Swagger UI for it at `GET /docs` (Go's `openapi.Handler`
/// and `openapi/ui`). Merge it with [`router`](crate::server::router).
///
/// The document is built per request, so it sees the context's registrations as they
/// are. Without an installed `ApiSchema`, `/openapi.json` is 404. The Swagger UI page
/// loads Swagger UI from a CDN and points it at `openapi.json` relative to `/docs`, so
/// both keep working when the router is nested under a prefix.
pub fn docs_router(ctx: Context) -> Router {
    Router::new()
        .route("/openapi.json", get(openapi_json))
        .route("/docs", get(swagger_ui))
        .with_state(ctx)
}

async fn openapi_json(State(ctx): State<Context>) -> Response {
    match ApiSchema::openapi(&ctx).await {
        Ok(document) => axum::Json(document).into_response(),
        Err(error @ Error::NotHandled { .. }) => {
            (StatusCode::NOT_FOUND, error.to_string()).into_response()
        }
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
    }
}

/// The Swagger UI version loaded from the CDN.
const SWAGGER_UI: &str = "swagger-ui-dist@5.17.14";

async fn swagger_ui() -> Html<String> {
    Html(format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Swagger UI</title>
  <link rel="stylesheet" href="https://unpkg.com/{SWAGGER_UI}/swagger-ui.css">
</head>
<body>
  <div id="swagger-ui"></div>
  <script src="https://unpkg.com/{SWAGGER_UI}/swagger-ui-bundle.js" crossorigin></script>
  <script>
    window.onload = () => {{
      window.ui = SwaggerUIBundle({{
        url: new URL("openapi.json", window.location.href).href,
        dom_id: "#swagger-ui",
        deepLinking: true,
      }});
    }};
  </script>
</body>
</html>
"##
    ))
}
