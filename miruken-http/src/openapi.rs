//! OpenAPI for the [server](crate::server::router) (Go's `httpsrv/openapi` and
//! `httpsrv/openapi/ui`), behind the `openapi` feature.
//!
//! - [`ApiSchema`], installed as a feature, collects the json schema of every message
//!   handled with a `#[handles]` method, and of its response, from [`schemars`]: those that
//!   implement [`JsonSchema`] and are registered for polymorphic json
//!   ([`Feature::register`](crate::Feature::register)). Others can be
//!   [registered](ApiSchema::register) by hand.
//! - [`ApiSchema::document`] (or [`ApiSchema::openapi`] from a composer) builds an
//!   OpenAPI 3.1 document for `POST /process` and `POST /publish`, and one operation per
//!   message at `POST /process/<name>`, as a [`serde_json::Value`].
//! - [`docs_router`] serves it at `GET /openapi.json`, and Swagger UI at `GET /docs`: from
//!   a CDN, or with the `swagger-ui` feature from the binary.
//! - [`Config`] describes how to sign in with OAuth or OpenID Connect, for both.
//!
//! ```
//! use miruken::{handles, Setup};
//! use miruken_http::openapi::{docs_router, ApiSchema};
//! use schemars::JsonSchema;
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Serialize, Deserialize, JsonSchema)]
//! struct GetQuote { symbol: String }
//! #[derive(Serialize, Deserialize, JsonSchema)]
//! struct Quote { symbol: String, value: u32 }
//!
//! #[handles]
//! fn quote(get: &GetQuote) -> Quote {
//!     Quote { symbol: get.symbol.clone(), value: 42 }
//! }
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
//!             .register_example(GetQuote { symbol: "MSFT".into() }),
//!     )
//!     .handler::<quote>()
//!     .build();
//! let app = miruken_http::router(ctx.clone()).merge(docs_router(ctx));
//! # let _ = app;
//! ```

use std::any::{type_name, Any, TypeId};
use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use axum::extract::{OriginalUri, State};
use axum::http::header::HOST;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use futures::FutureExt;
use miruken::api::json::TypeRegistry;
use miruken::api::schema::{self as bound, TypeSchema};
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
/// Install it as a [`miruken::Feature`]: the messages of the context's `#[handles]` methods
/// are added when the context is built, and it's then resolved as `Arc<ApiSchema>`. Types
/// they use go to the document's `components/schemas`, named by `schemars` (the Rust type's
/// name).
///
/// [`register`](ApiSchema::register) adds a message the macro can't see: one handled
/// elsewhere, by a [`raw`](Setup::raw) handler or through a trait object, or whose handler
/// returns an `Instance`.
#[must_use]
pub struct ApiSchema {
    title: String,
    version: String,
    description: Option<String>,
    base: Value,
    config: Option<Config>,
    // `SchemaGenerator` is `Send` but not `Sync`; it is only touched through
    // `get_mut` while registering.
    generator: Mutex<SchemaGenerator>,
    definitions: Map<String, Value>,
    messages: Vec<MessageSchema>,
    /// Examples of types no message has yet: those of handlers come when installed.
    examples: Vec<Example>,
}

struct Example {
    type_id: TypeId,
    type_name: &'static str,
    value: Value,
}

/// One documented message: its type id, the schemas of the request and its response,
/// and their examples.
pub struct MessageSchema {
    id: String,
    request_type: TypeSchema,
    /// The handler it was found on.
    handler: Option<&'static str>,
    request: Value,
    request_example: Option<Value>,
    response: Option<ResponseSchema>,
}

struct ResponseSchema {
    /// `None` when the type has no schema, so any value is documented.
    type_schema: Option<TypeSchema>,
    schema: Value,
    example: Option<Value>,
}

/// How Swagger UI and other clients sign in (Go's `openapi.Config`): given to
/// [`ApiSchema::config`], it is documented as a security scheme, and Swagger UI is set up
/// for the client.
///
/// ```
/// use miruken_http::openapi::{ApiSchema, Config};
///
/// let schema = ApiSchema::new().config(
///     Config::new()
///         .authorization_url("https://login.example/authorize")
///         .token_url("https://login.example/token")
///         .client_id("docs")
///         .scope("orders:read", "Read orders"),
/// );
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
#[must_use]
pub struct Config {
    /// With [`token_url`](Config::token_url), an `oauth2` security scheme with the
    /// authorization code flow.
    pub authorization_url: Option<String>,
    pub token_url: Option<String>,
    /// The client Swagger UI signs in as. It can't keep a secret, so it uses PKCE.
    pub client_id: Option<String>,
    /// Names and descriptions, in order.
    pub scopes: Vec<(String, String)>,
    /// An `openIdConnect` security scheme.
    pub open_id_connect_url: Option<String>,
}

impl Config {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn authorization_url(mut self, url: impl Into<String>) -> Self {
        self.authorization_url = Some(url.into());
        self
    }

    pub fn token_url(mut self, url: impl Into<String>) -> Self {
        self.token_url = Some(url.into());
        self
    }

    pub fn client_id(mut self, id: impl Into<String>) -> Self {
        self.client_id = Some(id.into());
        self
    }

    pub fn scope(mut self, name: impl Into<String>, description: impl Into<String>) -> Self {
        self.scopes.push((name.into(), description.into()));
        self
    }

    pub fn open_id_connect_url(mut self, url: impl Into<String>) -> Self {
        self.open_id_connect_url = Some(url.into());
        self
    }

    /// The scopes' names, in order (Go's `ScopeNames`).
    pub fn scope_names(&self) -> Vec<&str> {
        self.scopes.iter().map(|(name, _)| name.as_str()).collect()
    }

    /// The scopes' descriptions by name (Go's `ScopeMap`).
    pub fn scope_map(&self) -> BTreeMap<&str, &str> {
        self.scopes
            .iter()
            .map(|(name, description)| (name.as_str(), description.as_str()))
            .collect()
    }

    /// Adds its security schemes to `document`, required by every operation: any one of
    /// them will do.
    fn secure(&self, document: &mut Value) {
        let mut schemes = Map::new();
        if let (Some(authorization), Some(token)) = (&self.authorization_url, &self.token_url) {
            schemes.insert(
                "oauth2".into(),
                json!({
                    "type": "oauth2",
                    "flows": {
                        "authorizationCode": {
                            "authorizationUrl": authorization,
                            "tokenUrl": token,
                            "scopes": self.scope_map(),
                        },
                    },
                }),
            );
        }
        if let Some(url) = &self.open_id_connect_url {
            schemes.insert(
                "openId".into(),
                json!({ "type": "openIdConnect", "openIdConnectUrl": url }),
            );
        }
        if schemes.is_empty() {
            return;
        }
        let scopes = self.scope_names();
        document["security"] = schemes
            .keys()
            .map(|name| json!({ name.as_str(): scopes }))
            .collect();
        document["components"]["securitySchemes"] = Value::Object(schemes);
    }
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
            base: Value::Null,
            config: None,
            generator: Mutex::new(settings.into_generator()),
            definitions: Map::new(),
            messages: Vec::new(),
            examples: Vec::new(),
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

    /// Parts of the OpenAPI document to start from (Go's `openapi.Feature(base)`), such as
    /// the license, the contact, tags or more security schemes. Objects are merged with the
    /// generated ones; anything else replaces what would be generated.
    ///
    /// ```
    /// # use miruken_http::openapi::ApiSchema;
    /// let schema = ApiSchema::new().base(serde_json::json!({
    ///     "info": { "license": { "name": "MIT" } },
    ///     "servers": [{ "url": "http://127.0.0.1:9234", "description": "Local" }],
    /// }));
    /// ```
    pub fn base(mut self, base: Value) -> Self {
        self.base = base;
        self
    }

    /// How to sign in: see [`Config`].
    pub fn config(mut self, config: Config) -> Self {
        self.config = Some(config);
        self
    }

    /// Adds the schema of `T` to the [`definitions`](ApiSchema::definitions) though no
    /// message uses it (Go's `openapi.ExtraComponents`).
    pub fn component<T: JsonSchema>(mut self) -> Self {
        let generator = self.generator();
        generator.subschema_for::<T>();
        self.definitions = generator.definitions().clone();
        self
    }

    fn generator(&mut self) -> &mut SchemaGenerator {
        self.generator
            .get_mut()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Registers the message `Req`, with polymorphic json id `id`, answered with `Res`.
    /// Use `()` as `Res` for a message without a response (a command or a
    /// notification). The response's id is taken from the json feature's registry
    /// when the document is built.
    ///
    /// Registering the same id again replaces the earlier registration, and a registered
    /// id is documented as registered, not as its handler has it.
    pub fn register<Req, Res>(self, id: &str) -> Self
    where
        Req: JsonSchema + Any,
        Res: JsonSchema + Any,
    {
        let response = match TypeId::of::<Res>() == TypeId::of::<()>() {
            true => bound::ResponseSchema::None,
            false => bound::ResponseSchema::Type(TypeSchema::of::<Res>()),
        };
        self.add(id, TypeSchema::of::<Req>(), &response, None)
    }

    fn add(
        mut self,
        id: &str,
        request_type: TypeSchema,
        response: &bound::ResponseSchema,
        handler: Option<&'static str>,
    ) -> Self {
        let generator = self.generator();
        let request = request_type.schema(generator).to_value();
        let response = match response {
            bound::ResponseSchema::None => None,
            bound::ResponseSchema::Type(type_schema) => Some(ResponseSchema {
                type_schema: Some(*type_schema),
                schema: type_schema.schema(generator).to_value(),
                example: None,
            }),
            _ => Some(ResponseSchema {
                type_schema: None,
                schema: json!({}),
                example: None,
            }),
        };
        self.definitions = generator.definitions().clone();
        self.messages.retain(|m| m.id != id);
        self.messages.push(MessageSchema {
            id: id.into(),
            request_type,
            handler,
            request,
            request_example: None,
            response,
        });
        self
    }

    /// Adds `example` to the document, for every message, or response, of its type. The
    /// type id is added when the document is built. Building the context fails if it has no
    /// message or response of that type.
    ///
    /// # Panics
    ///
    /// If `example` fails to serialize, which is a programming error.
    pub fn register_example<T: Serialize + Any>(mut self, example: T) -> Self {
        let value = match serde_json::to_value(&example) {
            Ok(value) => value,
            Err(e) => panic!("example of {} failed to serialize: {e}", type_name::<T>()),
        };
        let example = Example {
            type_id: TypeId::of::<T>(),
            type_name: type_name::<T>(),
            value,
        };
        self.apply(&example);
        self.examples.push(example);
        self
    }

    /// Gives `example` to the messages and responses of its type, if any.
    fn apply(&mut self, example: &Example) -> bool {
        let mut found = false;
        for message in &mut self.messages {
            if message.request_type.type_id() == example.type_id {
                message.request_example = Some(example.value.clone());
                found = true;
            }
            if let Some(response) = message.response.as_mut() {
                if response
                    .type_schema
                    .is_some_and(|t| t.type_id() == example.type_id)
                {
                    response.example = Some(example.value.clone());
                    found = true;
                }
            }
        }
        found
    }

    /// Adds the messages of the context's handlers, with their ids in `types`, and the
    /// examples given for them. The first handler of a message documents it.
    fn complete(mut self, handled: Vec<Handled>, types: &TypeRegistry) -> Result<Self, Error> {
        for Handled { handler, schema } in handled {
            // Without an id it can't be sent.
            let Some(id) = schema.request().id(types) else {
                continue;
            };
            if self.message(id).is_none() {
                self = self.add(id, *schema.request(), schema.response(), Some(handler));
            }
        }
        for example in std::mem::take(&mut self.examples) {
            if !self.apply(&example) {
                return Err(Error::Invalid(format!(
                    "openapi: no message or response is a {}, which has an example",
                    example.type_name
                )));
            }
        }
        Ok(self)
    }

    /// The documented messages: the registered ones in order, then, once installed, those of
    /// the handlers.
    pub fn messages(&self) -> impl Iterator<Item = &MessageSchema> {
        self.messages.iter()
    }

    /// The documented message with type id `id`.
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

    /// The type name of the handler it was found on; `None` when it was
    /// [registered](ApiSchema::register).
    pub fn handler(&self) -> Option<&'static str> {
        self.handler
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
    /// - Both take `{"payload": <message>}`, the message being one of the
    ///   [messages](ApiSchema::messages) with its `@type` (a `oneOf`), with any examples.
    /// - Each message also has its own operation, `/process/<name>`, with the last part of
    ///   its id in lower case as the name (numbered if taken).
    /// - `/process` answers `200 {"payload": <response>}`, one of the registered
    ///   responses, or `null` for messages without one. `/publish` answers
    ///   `200 {"payload": null}`.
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
        let mut operations = Operations::default();
        for message in &self.messages {
            operations.add(self, message, types);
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
            let id = response.id(types);
            if id.is_some() && response_ids.contains(&id) {
                continue;
            }
            responses.push(self.payload_schema(&response.schema, id));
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
        let mut paths = Map::new();
        paths.insert(
            "/process".into(),
            json!({
                "post": operation(
                    "process",
                    "Sends the message to its handler and answers its response.",
                    "Message",
                    process_ok,
                    true,
                ),
            }),
        );
        paths.insert(
            "/publish".into(),
            json!({
                "post": operation(
                    "publish",
                    "Publishes the message to every handler.",
                    "Message",
                    "NoResponse",
                    false,
                ),
            }),
        );
        paths.extend(operations.paths);
        let mut request_bodies = Map::new();
        request_bodies.insert(
            "Message".into(),
            json!({
                "description": "A message: one of these types, with its `@type`.",
                "required": true,
                "content": { "application/json": message_body },
            }),
        );
        request_bodies.extend(operations.request_bodies);
        if self.messages.iter().any(|m| m.response.is_none()) && !responses.is_empty() {
            responses.push(json!({ "type": "null" }));
        }
        let mut responses = response_components(responses);
        responses.extend(operations.responses);
        let mut document = json!({
            "openapi": "3.1.0",
            "info": info,
            "paths": paths,
            "components": {
                "schemas": schemas,
                "requestBodies": request_bodies,
                "responses": responses,
            },
        });
        if let Some(config) = &self.config {
            config.secure(&mut document);
        }
        merge(&mut document, &self.base);
        document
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

impl ResponseSchema {
    fn id<'r>(&self, types: &'r TypeRegistry) -> Option<&'r str> {
        self.type_schema.and_then(|t| t.id(types))
    }
}

/// The operations of the messages, and the components they refer to.
#[derive(Default)]
struct Operations {
    names: HashSet<String>,
    paths: Map<String, Value>,
    request_bodies: Map<String, Value>,
    responses: Map<String, Value>,
}

impl Operations {
    fn add(&mut self, schema: &ApiSchema, message: &MessageSchema, types: &TypeRegistry) {
        let name = self.name(&message.id);
        let body = |description: &str, payload: Value, example: Option<Value>| {
            let mut content = json!({
                "schema": {
                    "type": "object",
                    "required": ["payload"],
                    "properties": { "payload": payload },
                },
            });
            if let Some(example) = example {
                content["example"] = json!({ "payload": example });
            }
            json!({
                "description": description,
                "content": { "application/json": content },
            })
        };
        let id = Some(message.id.as_str());
        let mut request = body(
            "The message to process.",
            schema.payload_schema(&message.request, id),
            message.example().map(|example| with_type(example, id)),
        );
        request["required"] = json!(true);
        let request_name = format!("{name}Request");
        let response_name = match &message.response {
            None => "NoResponse".to_owned(),
            Some(response) => {
                let id = response.id(types);
                let example = response.example.as_ref();
                let response = body(
                    "The handler's response.",
                    schema.payload_schema(&response.schema, id),
                    example.map(|example| with_type(example, id)),
                );
                let name = format!("{name}Response");
                self.responses.insert(name.clone(), response);
                name
            }
        };
        let summary = format!("Processes a `{}` message.", message.id);
        let mut operation = operation(&name, &summary, &request_name, &response_name, true);
        if let Some(handler) = message.handler {
            operation["description"] = json!(format!("Handled by `{handler}`."));
        }
        if let Some((module, _)) = message.request_type.type_name().rsplit_once("::") {
            operation["tags"] = json!([module]);
        }
        self.paths.insert(
            format!("/process/{}", name.to_lowercase()),
            json!({ "post": operation }),
        );
        self.request_bodies.insert(request_name, request);
    }

    /// The last part of `id`, with the characters components may be named with, and a
    /// number if an earlier message has the name (Go's `uniqueName`). `process` and
    /// `publish` are operations already.
    fn name(&mut self, id: &str) -> String {
        let last = id.rsplit(['.', '/', ':']).next().unwrap_or(id);
        let base: String = last
            .chars()
            .map(|c| match c {
                'a'..='z' | 'A'..='Z' | '0'..='9' | '-' | '_' => c,
                _ => '_',
            })
            .collect();
        let mut name = base.clone();
        let mut number = 0;
        while ["process", "publish"].contains(&name.as_str())
            || !self.names.insert(name.to_lowercase())
        {
            number += 1;
            name = format!("{base}{number}");
        }
        name
    }
}

/// Merges `from` into `into`: objects by key, anything else replaced.
fn merge(into: &mut Value, from: &Value) {
    match (into, from) {
        (_, Value::Null) => {}
        (Value::Object(into), Value::Object(from)) => {
            for (key, value) in from {
                match into.get_mut(key) {
                    Some(existing) => merge(existing, value),
                    None => {
                        into.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (into, from) => *into = from.clone(),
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

fn operation(id: &str, summary: &str, request: &str, ok: &str, process: bool) -> Value {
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
        "requestBody": { "$ref": format!("#/components/requestBodies/{request}") },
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

fn response_components(responses: Vec<Value>) -> Map<String, Value> {
    let mut components = Map::new();
    let mut add = |name: &str, value: Value| {
        components.insert(name.into(), value);
    };
    if !responses.is_empty() {
        add(
            "Response",
            json!({
                "description": "The handler's response; `null` when the message has none.",
                "content": {
                    "application/json": {
                        "schema": {
                            "type": "object",
                            "required": ["payload"],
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
                "application/json": {
                    "schema": {
                        "type": "object",
                        "required": ["payload"],
                        "properties": { "payload": { "type": "null" } },
                    },
                },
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
            "description": "A `Content-Type` nothing reads messages from",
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
    components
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

/// A message a handler of the context takes.
struct Handled {
    handler: &'static str,
    schema: bound::MessageSchema,
}

/// Provides the installed [`ApiSchema`], once the context is built.
struct ApiSchemas(Arc<OnceLock<Arc<ApiSchema>>>);

#[handler(no_constructor)]
impl ApiSchemas {
    #[provides]
    fn schema(&self) -> Option<Arc<ApiSchema>> {
        self.0.get().cloned()
    }
}

impl miruken::Feature for ApiSchema {
    fn install(self, setup: Setup) -> Setup {
        let completed = Arc::new(OnceLock::new());
        let handled = Arc::new(Mutex::new(Vec::new()));
        let observed = handled.clone();
        setup
            .instance(ApiSchemas(completed.clone()))
            .observe(move |handler| {
                let schemas = handler.bindings().iter().filter_map(|binding| {
                    binding.metadata::<bound::MessageSchema>().map(|s| Handled {
                        handler: handler.type_name(),
                        schema: *s,
                    })
                });
                observed
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend(schemas);
            })
            .after_install(move |ctx| {
                // The json feature's provider is ready at once, and blocking here could
                // be inside an executor.
                let types = ctx
                    .require::<TypeRegistry>()
                    .now_or_never()
                    .unwrap_or_else(|| Err(Error::Invalid("openapi: no json types yet".into())))?;
                let handled =
                    std::mem::take(&mut *handled.lock().unwrap_or_else(PoisonError::into_inner));
                let schema = self.complete(handled, &types)?;
                let _ = completed.set(Arc::new(schema));
                Ok(())
            })
    }

    fn depends_on(&self) -> Vec<Box<dyn miruken::DynFeature>> {
        vec![Box::new(crate::Feature::new())]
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
            .field("config", &self.config)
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
/// and `openapi/ui`). Merge it with [`router`](crate::server::router) or
/// [`app`](crate::app).
///
/// The document's first server is the one the request was sent to, by its `Host` and
/// `X-Forwarded-Proto` headers and the prefix the router is nested under; those of
/// [`ApiSchema::base`] follow. Without an installed `ApiSchema`, `/openapi.json` is 404.
///
/// The Swagger UI page finds everything relative to `/docs`, so it keeps working when the
/// router is nested under a prefix. It loads Swagger UI from a CDN, or with the
/// `swagger-ui` feature from below `/docs`. With a [`Config`], register
/// `<url>/docs/oauth2-redirect.html` as a redirect url of the client.
pub fn docs_router(ctx: Context) -> Router {
    let router = Router::new()
        .route("/openapi.json", get(openapi_json))
        .route("/docs", get(swagger_ui))
        .route(
            "/docs/oauth2-redirect.html",
            get(|| async { Html(include_str!("../assets/swagger-ui/oauth2-redirect.html")) }),
        );
    #[cfg(feature = "swagger-ui")]
    let router = bundled::routes(router);
    router.with_state(ctx)
}

async fn openapi_json(
    State(ctx): State<Context>,
    OriginalUri(uri): OriginalUri,
    headers: HeaderMap,
) -> Response {
    match ApiSchema::openapi(&ctx).await {
        Ok(mut document) => {
            if let Some(url) = server_url(&uri, &headers) {
                let mut servers = vec![json!({ "url": url })];
                if let Some(Value::Array(others)) = document.get("servers") {
                    servers.extend(others.iter().filter(|s| s["url"] != url).cloned());
                }
                document["servers"] = Value::Array(servers);
            }
            axum::Json(document).into_response()
        }
        Err(error @ Error::NotHandled { .. }) => {
            (StatusCode::NOT_FOUND, error.to_string()).into_response()
        }
        Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
    }
}

/// Where the request for `/openapi.json` was sent, up to that path.
fn server_url(uri: &Uri, headers: &HeaderMap) -> Option<String> {
    let header = |name| headers.get(name).and_then(|value| value.to_str().ok());
    let host = match uri.authority() {
        Some(authority) => authority.as_str(),
        None => header(HOST.as_str())?,
    };
    let scheme = header("x-forwarded-proto")
        // The first proxy's, which the client spoke to.
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|scheme| ["http", "https"].contains(scheme))
        .or(uri.scheme_str())
        .unwrap_or("http");
    let prefix = uri.path().strip_suffix("/openapi.json").unwrap_or("");
    Some(format!("{scheme}://{host}{prefix}"))
}

/// Where the page finds Swagger UI's files.
#[cfg(not(feature = "swagger-ui"))]
const SWAGGER_UI: &str = "https://unpkg.com/swagger-ui-dist@5.17.14";
#[cfg(feature = "swagger-ui")]
const SWAGGER_UI: &str = "docs";

/// Swagger UI's files, from the binary.
#[cfg(feature = "swagger-ui")]
mod bundled {
    use axum::http::header::{CACHE_CONTROL, CONTENT_TYPE};
    use axum::routing::get;
    use axum::Router;

    macro_rules! file {
        ($name:literal, $content_type:literal) => {
            (
                concat!("/docs/", $name),
                $content_type,
                include_bytes!(concat!("../assets/swagger-ui/", $name)),
            )
        };
    }

    const FILES: [(&str, &str, &[u8]); 6] = [
        file!("swagger-ui-bundle.js", "text/javascript; charset=utf-8"),
        file!(
            "swagger-ui-standalone-preset.js",
            "text/javascript; charset=utf-8"
        ),
        file!("swagger-ui.css", "text/css; charset=utf-8"),
        file!("index.css", "text/css; charset=utf-8"),
        file!("favicon-16x16.png", "image/png"),
        file!("favicon-32x32.png", "image/png"),
    ];

    pub(super) fn routes<S: Clone + Send + Sync + 'static>(router: Router<S>) -> Router<S> {
        FILES
            .into_iter()
            .fold(router, |router, (path, content_type, bytes)| {
                let headers = [
                    (CONTENT_TYPE, content_type),
                    (CACHE_CONTROL, "public, max-age=3600"),
                ];
                router.route(path, get(move || async move { (headers, bytes) }))
            })
    }
}

/// `value` as javascript inside a `<script>`.
fn script_json(value: &Value) -> String {
    value.to_string().replace('<', "\\u003c")
}

async fn swagger_ui(State(ctx): State<Context>) -> Html<String> {
    let schema = ctx.resolve::<ApiSchema>().await.ok().flatten();
    let config = schema.as_ref().and_then(|schema| schema.config.as_ref());
    let oauth = match config.and_then(|config| Some((config, config.client_id.as_ref()?))) {
        Some((config, client_id)) => {
            let options = json!({
                "clientId": client_id,
                "scopes": config.scope_names(),
                "usePkceWithAuthorizationCodeGrant": true,
            });
            format!("\n      window.ui.initOAuth({});", script_json(&options))
        }
        None => String::new(),
    };
    Html(format!(
        r##"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Swagger UI</title>
  <link rel="stylesheet" href="{SWAGGER_UI}/swagger-ui.css">
  <link rel="stylesheet" href="{SWAGGER_UI}/index.css">
  <link rel="icon" type="image/png" href="{SWAGGER_UI}/favicon-32x32.png" sizes="32x32">
</head>
<body>
  <div id="swagger-ui"></div>
  <script src="{SWAGGER_UI}/swagger-ui-bundle.js" charset="utf-8" crossorigin></script>
  <script src="{SWAGGER_UI}/swagger-ui-standalone-preset.js" charset="utf-8" crossorigin></script>
  <script>
    window.onload = () => {{
      window.ui = SwaggerUIBundle({{
        url: new URL("openapi.json", window.location.href).href,
        oauth2RedirectUrl: new URL("docs/oauth2-redirect.html", window.location.href).href,
        dom_id: "#swagger-ui",
        deepLinking: true,
        presets: [SwaggerUIBundle.presets.apis, SwaggerUIStandalonePreset],
        plugins: [SwaggerUIBundle.plugins.DownloadUrl],
        layout: "StandaloneLayout",
      }});{oauth}
    }};
  </script>
</body>
</html>
"##
    ))
}
