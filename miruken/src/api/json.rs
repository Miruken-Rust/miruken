//! JSON for the api package (Go's `api/json` + `api/json/stdjson`), on serde_json.
//! Enabled by the `json` feature.
//!
//! ```
//! use miruken::api::json::{self, Json};
//! use miruken::{block_on, Setup};
//! use serde::{Deserialize, Serialize};
//!
//! #[derive(Serialize, Deserialize, Debug, PartialEq)]
//! #[serde(rename_all = "PascalCase")]
//! struct Team { id: i32, name: String }
//!
//! let ctx = Setup::new()
//!     .install(json::Feature::new().register::<Team>("test.TeamData"))
//!     .build();
//! let team = Team { id: 9, name: "Breakaway".into() };
//!
//! let plain = block_on(json::to_string(&ctx, &team))?;
//! assert_eq!(plain, r#"{"Id":9,"Name":"Breakaway"}"#);
//!
//! let typed = block_on(Json::new(&ctx).polymorphic().to_string(&team))?;
//! assert_eq!(typed, r#"{"@type":"test.TeamData","Id":9,"Name":"Breakaway"}"#);
//!
//! // Untyped decoding finds the type from "@type" (Go's api.Late).
//! let late = block_on(Json::new(&ctx).polymorphic().decode_slice_any(typed.as_bytes()))?;
//! assert_eq!(*late.get::<Team>().ok_or("not a Team")?, team);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! **Miruken stays in the loop.** A `#[maps(key = "application/json")]` method for a
//! type overrides its serialization, and `#[maps(key = "type:info")]` (or the format
//! set with [`Json::type_info_format`]) methods returning [`TypeFieldInfo`] override
//! type ids, as in Go.
//!
//! **Wire compatibility with Go.** [`api::Message`](Message) encodes as
//! `{"payload": ..}`, batches and [`ScheduledResult`] use Go's
//! surrogates (`json.Concurrent`, `json.Sequential`, `stdjson.ScheduledResult`,
//! `json.Error`, `json.Outcome`), and primitives use Go's type ids (`int`, `[]string`, ..).

use std::any::{type_name, Any, TypeId};
use std::collections::HashMap;
use std::fmt;
use std::io::{Read, Write};
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::{Map, Value};

use super::{ConcurrentBatch, Message, Published, ScheduledResult, SequentialBatch};
use crate::validates::Outcome;
use crate::{handler, Composer, Error, Instance, Setup};

/// The media type json mappers answer for.
pub const APPLICATION_JSON: &str = "application/json";

/// The default format for [`TypeFieldInfo`] mappers (Go's `api.ToTypeInfo`).
pub const TYPE_INFO: &str = "type:info";

/// Property names recognized as type discriminators.
pub const KNOWN_TYPE_FIELDS: [&str; 2] = ["$type", "@type"];

/// Property names recognized as the values of a discriminated array.
pub const KNOWN_VALUES_FIELDS: [&str; 2] = ["$values", "@values"];

/// How a value's type is written (Go's `api.TypeFieldInfo`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeFieldInfo {
    pub type_field: String,
    pub type_value: String,
    pub values_field: String,
}

impl TypeFieldInfo {
    pub fn new(type_value: impl Into<String>) -> Self {
        TypeFieldInfo {
            type_field: "@type".into(),
            type_value: type_value.into(),
            values_field: "@values".into(),
        }
    }
}

/// The registered value as a `T` (entries are looked up by the value's `TypeId`).
fn downcast<T: Any>(value: &(dyn Any + Send + Sync)) -> Result<&T, Error> {
    (value as &dyn Any)
        .downcast_ref::<T>()
        .ok_or_else(|| Error::TypeMismatch {
            context: "registered json type".into(),
            expected: type_name::<T>().into(),
            found: "another type".into(),
        })
}

/// Why json encoding or decoding failed ([`Error::Json`]).
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum JsonError {
    /// A type discriminator names no registered type.
    UnknownTypeId(String),
    /// An untyped value's type has no registered id.
    Unregistered(String),
    /// The json does not have the expected shape.
    Malformed(String),
    /// Polymorphic json needs [`Feature`] installed.
    NotInstalled,
}

impl fmt::Display for JsonError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JsonError::UnknownTypeId(id) => write!(f, "json: unknown type id {id:?}"),
            JsonError::Unregistered(ty) => write!(f, "json: {ty} is not registered"),
            JsonError::Malformed(msg) => write!(f, "json: {msg}"),
            JsonError::NotInstalled => {
                f.write_str("json: install api::json::Feature for polymorphic json")
            }
        }
    }
}

impl std::error::Error for JsonError {}

impl From<JsonError> for Error {
    fn from(e: JsonError) -> Self {
        Error::Json(e)
    }
}

fn malformed(message: impl fmt::Display) -> Error {
    Error::Json(JsonError::Malformed(message.to_string()))
}

fn serde_err(e: serde_json::Error) -> Error {
    Error::failed(e)
}

// ===================================================================== registry

type SerializeFn =
    dyn Fn(&(dyn Any + Send + Sync), &Codec<'_>) -> Result<Value, Error> + Send + Sync;
type DeserializeFn = dyn Fn(Value, &Codec<'_>) -> Result<Instance, Error> + Send + Sync;

struct Entry {
    id: String,
    serialize: Box<SerializeFn>,
    deserialize: Box<DeserializeFn>,
}

/// Type ids for polymorphic json (Go uses `creates.It` keyed by type name). Built by
/// [`Feature`] and provided through the composer.
#[derive(Default)]
pub struct TypeRegistry {
    by_type: HashMap<TypeId, Arc<Entry>>,
    by_id: HashMap<String, Arc<Entry>>,
}

impl TypeRegistry {
    fn add(&mut self, type_id: TypeId, entry: Entry) {
        let entry = Arc::new(entry);
        self.by_type.entry(type_id).or_insert_with(|| entry.clone());
        self.by_id.insert(entry.id.clone(), entry);
    }

    fn add_serde<T: Serialize + DeserializeOwned + Any + Send + Sync>(&mut self, id: &str) {
        self.add(
            TypeId::of::<T>(),
            Entry {
                id: id.into(),
                serialize: Box::new(|value, _| {
                    serde_json::to_value(downcast::<T>(value)?).map_err(serde_err)
                }),
                deserialize: Box::new(|value, _| {
                    serde_json::from_value::<T>(value)
                        .map(Instance::new)
                        .map_err(serde_err)
                }),
            },
        );
    }

    fn add_custom<T: Any>(
        &mut self,
        id: &str,
        serialize: impl Fn(&T, &Codec<'_>) -> Result<Value, Error> + Send + Sync + 'static,
        deserialize: impl Fn(Value, &Codec<'_>) -> Result<Instance, Error> + Send + Sync + 'static,
    ) {
        self.add(
            TypeId::of::<T>(),
            Entry {
                id: id.into(),
                serialize: Box::new(move |value, codec| serialize(downcast::<T>(value)?, codec)),
                deserialize: Box::new(deserialize),
            },
        );
    }

    /// The id written for `T`, if registered.
    pub fn id_of<T: ?Sized + 'static>(&self) -> Option<&str> {
        self.by_type.get(&TypeId::of::<T>()).map(|e| e.id.as_str())
    }

    pub fn is_registered(&self, id: &str) -> bool {
        self.by_id.contains_key(id)
    }

    fn builtins() -> Self {
        let mut r = TypeRegistry::default();
        macro_rules! go_types {
            ($($ty:ty => $($id:literal),+;)*) => {$(
                $( r.add_serde::<$ty>($id); )+
            )*};
        }
        // Go's static type ids (api.GoPolymorphism); the first id is canonical.
        go_types! {
            bool => "bool";
            i64 => "int", "int64";
            i32 => "int32";
            i16 => "int16";
            i8 => "int8";
            u64 => "uint", "uint64";
            u32 => "uint32";
            u16 => "uint16";
            u8 => "uint8";
            f64 => "float64";
            f32 => "float32";
            String => "string";
            Value => "interface {}";
            Vec<bool> => "[]bool";
            Vec<i64> => "[]int", "[]int64";
            Vec<i32> => "[]int32";
            Vec<i16> => "[]int16";
            Vec<i8> => "[]int8";
            Vec<u64> => "[]uint", "[]uint64";
            Vec<u32> => "[]uint32";
            Vec<u16> => "[]uint16";
            Vec<u8> => "[]uint8";
            Vec<f64> => "[]float64";
            Vec<f32> => "[]float32";
            Vec<String> => "[]string";
            Vec<Value> => "[]interface {}";
        }
        // Go's api surrogates (api/json, api/json/stdjson).
        r.add_custom::<ConcurrentBatch>(
            "json.Concurrent",
            |b, c| c.encode_messages(&b.requests),
            |v, c| {
                Ok(Instance::new(ConcurrentBatch {
                    requests: c.decode_messages(v)?,
                }))
            },
        );
        r.add_custom::<SequentialBatch>(
            "json.Sequential",
            |b, c| c.encode_messages(&b.requests),
            |v, c| {
                Ok(Instance::new(SequentialBatch {
                    requests: c.decode_messages(v)?,
                }))
            },
        );
        r.add_custom::<Published>(
            "api.Published",
            |p, c| Ok(serde_json::json!({ "Message": c.encode_poly(&p.0 .0)? })),
            |v, c| {
                let message = v.get("Message").cloned().unwrap_or(Value::Null);
                Ok(Instance::new(Published(c.decode_message(message)?)))
            },
        );
        r.add_custom::<ScheduledResult>(
            "stdjson.ScheduledResult",
            |s, c| {
                s.responses
                    .iter()
                    .map(|response| {
                        Ok(match response {
                            Ok(value) => {
                                serde_json::json!({ "left": false, "value": c.encode_poly(value)? })
                            }
                            Err(e) => {
                                serde_json::json!({ "left": true, "value": c.encode_error(e)? })
                            }
                        })
                    })
                    .collect::<Result<Vec<_>, Error>>()
                    .map(Value::Array)
            },
            |v, c| {
                let Value::Array(items) = v else {
                    return Err(malformed("ScheduledResult must be an array"));
                };
                let responses = items
                    .into_iter()
                    .map(|item| {
                        let left = item.get("left").and_then(Value::as_bool).unwrap_or(false);
                        let value = item.get("value").cloned().unwrap_or(Value::Null);
                        Ok(if left {
                            Err(c.decode_error(value)?)
                        } else {
                            Ok(c.decode_poly(value)?)
                        })
                    })
                    .collect::<Result<Vec<_>, Error>>()?;
                Ok(Instance::new(ScheduledResult { responses }))
            },
        );
        r.add_custom::<RemoteError>(
            "json.Error",
            |e, _| Ok(serde_json::json!({ "Message": e.message })),
            |v, _| {
                let message = v.get("Message").and_then(Value::as_str).unwrap_or_default();
                Ok(Instance::new(RemoteError {
                    message: message.into(),
                }))
            },
        );
        r.add_custom::<Outcome>(
            "json.Outcome",
            |o, _| Ok(outcome_to_surrogate(o)),
            |v, _| Ok(Instance::new(surrogate_to_outcome(&v)?)),
        );
        r
    }
}

/// An error received over json (Go's `json.Error` surrogate).
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteError {
    pub message: String,
}

impl fmt::Display for RemoteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for RemoteError {}

/// Go's `json.Outcome` surrogate: `[{"PropertyName", "Errors", "Nested"}]`.
fn outcome_to_surrogate(outcome: &Outcome) -> Value {
    let fields = outcome
        .fields()
        .into_iter()
        .map(|field| {
            let errors: Vec<&str> = outcome.field_errors(field);
            let nested = outcome
                .path(field)
                .map_or(Value::Null, outcome_to_surrogate);
            serde_json::json!({
                "PropertyName": field,
                "Errors": if errors.is_empty() { Value::Null } else { serde_json::json!(errors) },
                "Nested": nested,
            })
        })
        .collect();
    Value::Array(fields)
}

fn surrogate_to_outcome(surrogate: &Value) -> Result<Outcome, Error> {
    let mut outcome = Outcome::default();
    let Value::Array(fields) = surrogate else {
        return Err(malformed("Outcome must be an array"));
    };
    for field in fields {
        let name = field
            .get("PropertyName")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if let Some(Value::Array(errors)) = field.get("Errors") {
            for e in errors {
                outcome.add_error(name, e.as_str().unwrap_or_default());
            }
        }
        if let Some(nested @ Value::Array(_)) = field.get("Nested") {
            outcome
                .require_path(name)
                .merge(surrogate_to_outcome(nested)?);
        }
    }
    Ok(outcome)
}

// ===================================================================== codec

/// Synchronous, registry-driven encoding of untyped values (nested polymorphism).
struct Codec<'r> {
    registry: &'r TypeRegistry,
}

impl Codec<'_> {
    fn entry_for(&self, instance: &Instance) -> Result<&Entry, Error> {
        let crate::Key::Type { id, .. } = instance.key() else {
            return Err(JsonError::Unregistered(instance.type_name().into()).into());
        };
        self.registry
            .by_type
            .get(&id)
            .map(|e| &**e)
            .ok_or_else(|| JsonError::Unregistered(instance.type_name().into()).into())
    }

    /// `{"@type": id, ..}` / `{"@type": id, "@values": [..]}`; `()` is `null`.
    fn encode_poly(&self, instance: &Instance) -> Result<Value, Error> {
        if instance.is::<()>() {
            return Ok(Value::Null);
        }
        let value = instance
            .value_any()
            .ok_or_else(|| JsonError::Unregistered(instance.type_name().into()))?;
        let entry = self.entry_for(instance)?;
        let json = (entry.serialize)(value, self)?;
        Ok(with_type_info(json, &TypeFieldInfo::new(&entry.id)))
    }

    fn decode_poly(&self, value: Value) -> Result<Instance, Error> {
        match split_type_info(value)? {
            (Some(id), value) => {
                let entry = self
                    .registry
                    .by_id
                    .get(&id)
                    .ok_or_else(|| JsonError::UnknownTypeId(id.clone()))?;
                (entry.deserialize)(value, self)
            }
            (None, Value::Null) => Ok(Instance::new(())),
            (None, value) => Ok(Instance::new(value)),
        }
    }

    /// An array of untyped values (Go's `[]any`): a plain array, or one wrapped as
    /// `{"@type": "[]id", "@values": [..]}`. Elements with their own discriminator
    /// decode as that type; the others as the wrapper's element type, if it names a
    /// registered type other than `interface {}`, else as `decode_poly` does.
    fn decode_many(&self, value: Value) -> Result<Vec<Instance>, Error> {
        let (element, values) = match split_type_info(value)? {
            (Some(id), values) => {
                let element = id
                    .strip_prefix("[]")
                    .ok_or_else(|| malformed(format!("{id:?} is not an array type")))?;
                let entry = match element {
                    "interface {}" => None,
                    _ => Some(
                        self.registry
                            .by_id
                            .get(element)
                            .ok_or_else(|| JsonError::UnknownTypeId(id.clone()))?,
                    ),
                };
                (entry, values)
            }
            (None, values) => (None, values),
        };
        let Value::Array(items) = values else {
            return Err(malformed(format!("expected an array, found {values}")));
        };
        items
            .into_iter()
            .map(|item| match element {
                Some(entry) if !has_type_info(&item) => (entry.deserialize)(item, self),
                _ => self.decode_poly(item),
            })
            .collect()
    }

    fn encode_messages(&self, messages: &[Message]) -> Result<Value, Error> {
        messages
            .iter()
            .map(|m| self.encode_poly(&m.0))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array)
    }

    fn decode_message(&self, value: Value) -> Result<Message, Error> {
        Message::from_instance(self.decode_poly(value)?)
            .ok_or_else(|| malformed("message payload cannot be used as a message"))
    }

    fn decode_messages(&self, value: Value) -> Result<Vec<Message>, Error> {
        let Value::Array(items) = value else {
            return Err(malformed("expected an array of messages"));
        };
        items.into_iter().map(|v| self.decode_message(v)).collect()
    }

    fn encode_error(&self, error: &Error) -> Result<Value, Error> {
        match error {
            Error::Validation(outcome) => self.encode_poly(&Instance::new((**outcome).clone())),
            other => self.encode_poly(&Instance::new(RemoteError {
                message: other.to_string(),
            })),
        }
    }

    fn decode_error(&self, value: Value) -> Result<Error, Error> {
        let decoded = self.decode_poly(value)?;
        if let Some(outcome) = decoded.get::<Outcome>() {
            return Ok(Error::Validation(Box::new((*outcome).clone())));
        }
        if let Some(e) = decoded.get::<RemoteError>() {
            return Ok(Error::failed((*e).clone()));
        }
        Ok(Error::failed(RemoteError {
            message: decoded.type_name().to_string(),
        }))
    }
}

fn with_type_info(json: Value, info: &TypeFieldInfo) -> Value {
    match json {
        Value::Object(fields) => {
            let mut typed = Map::with_capacity(fields.len() + 1);
            typed.insert(
                info.type_field.clone(),
                Value::String(info.type_value.clone()),
            );
            typed.extend(fields);
            Value::Object(typed)
        }
        array @ Value::Array(_) => {
            let mut typed = Map::with_capacity(2);
            typed.insert(
                info.type_field.clone(),
                Value::String(info.type_value.clone()),
            );
            typed.insert(info.values_field.clone(), array);
            Value::Object(typed)
        }
        other => other,
    }
}

/// Whether `value` is an object with a type discriminator.
fn has_type_info(value: &Value) -> bool {
    value
        .as_object()
        .is_some_and(|fields| KNOWN_TYPE_FIELDS.iter().any(|f| fields.contains_key(*f)))
}

/// Removes a type discriminator: the id and the remaining value (`@values` unwrapped).
fn split_type_info(value: Value) -> Result<(Option<String>, Value), Error> {
    let Value::Object(mut fields) = value else {
        return Ok((None, value));
    };
    let Some(type_field) = KNOWN_TYPE_FIELDS.iter().find(|f| fields.contains_key(**f)) else {
        return Ok((None, Value::Object(fields)));
    };
    let id = match fields.shift_remove(*type_field) {
        Some(Value::String(id)) if !id.is_empty() => id,
        _ => {
            return Err(malformed(format!(
                "empty or invalid type id in {type_field:?}"
            )))
        }
    };
    for values_field in KNOWN_VALUES_FIELDS {
        if let Some(values) = fields.shift_remove(values_field) {
            return Ok((Some(id), values));
        }
    }
    Ok((Some(id), Value::Object(fields)))
}

fn camel_case(value: Value) -> Value {
    match value {
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(key, value)| (camel_key(&key), camel_case(value)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.into_iter().map(camel_case).collect()),
        other => other,
    }
}

/// `PlayerName` / `player_name` → `playerName`.
fn camel_key(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    let mut upper_next = false;
    for (i, c) in key.chars().enumerate() {
        if c == '_' {
            upper_next = i > 0;
        } else if out.is_empty() {
            out.extend(c.to_lowercase());
        } else if upper_next {
            out.extend(c.to_uppercase());
            upper_next = false;
        } else {
            out.push(c);
        }
    }
    out
}

// ===================================================================== Json

/// Json options (Go's `stdjson.Options` + `api.Options`), applied per call.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct Options {
    /// Pretty-print with this indent.
    pub indent: Option<String>,
    /// Prefix every line after the first (Go's `MarshalIndent` prefix).
    pub prefix: Option<String>,
    /// Write object keys in camelCase (Go's `stdjson.CamelCase`).
    pub camel_case: bool,
    /// Write and read type discriminators (Go's `api.Polymorphic`).
    pub polymorphic: bool,
    /// The [`TypeFieldInfo`] mapping format (default [`TYPE_INFO`]).
    pub type_info_format: Option<String>,
}

/// Json encoding and decoding through a composer.
#[derive(Clone)]
#[must_use]
pub struct Json<'c> {
    composer: &'c Composer,
    options: Options,
}

impl<'c> Json<'c> {
    pub fn new(composer: &'c Composer) -> Self {
        Json {
            composer,
            options: Options::default(),
        }
    }

    pub fn with_options(mut self, options: Options) -> Self {
        self.options = options;
        self
    }

    pub fn polymorphic(mut self) -> Self {
        self.options.polymorphic = true;
        self
    }

    pub fn indent(mut self, indent: impl Into<String>) -> Self {
        self.options.indent = Some(indent.into());
        self
    }

    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
        self.options.prefix = Some(prefix.into());
        self
    }

    pub fn camel_case(mut self) -> Self {
        self.options.camel_case = true;
        self
    }

    pub fn type_info_format(mut self, format: impl Into<String>) -> Self {
        self.options.type_info_format = Some(format.into());
        self
    }

    async fn registry(&self) -> Result<Option<Arc<TypeRegistry>>, Error> {
        self.composer.resolve::<TypeRegistry>().await
    }

    async fn require_registry(&self) -> Result<Arc<TypeRegistry>, Error> {
        self.registry()
            .await?
            .ok_or(Error::Json(JsonError::NotInstalled))
    }

    /// Encodes `value`. A `#[maps(key = "application/json")]` method for `T` wins.
    pub async fn to_vec<T: Serialize + Any + Send + Sync>(
        &self,
        value: &T,
    ) -> Result<Vec<u8>, Error> {
        if !self.options.polymorphic {
            match self
                .composer
                .map_to::<Vec<u8>>(value, APPLICATION_JSON)
                .await
            {
                Err(Error::NotHandled { .. }) => {}
                other => return other,
            }
        }
        let mut json = serde_json::to_value(value).map_err(serde_err)?;
        if self.options.camel_case {
            json = camel_case(json);
        }
        if self.options.polymorphic {
            let info = self.type_info(value).await?;
            json = with_type_info(json, &info);
        }
        self.write(&json)
    }

    pub async fn to_string<T: Serialize + Any + Send + Sync>(
        &self,
        value: &T,
    ) -> Result<String, Error> {
        String::from_utf8(self.to_vec(value).await?).map_err(Error::failed)
    }

    /// Encodes `value` followed by a newline (like Go's `json.Encoder`).
    pub async fn to_writer<T: Serialize + Any + Send + Sync>(
        &self,
        value: &T,
        mut writer: impl Write,
    ) -> Result<(), Error> {
        let mut bytes = self.to_vec(value).await?;
        bytes.push(b'\n');
        writer.write_all(&bytes).map_err(Error::failed)
    }

    /// Decodes a `T`. With [`polymorphic`](Json::polymorphic), a type discriminator
    /// must name a registered type, and `@values` arrays are unwrapped.
    pub async fn decode_slice<T: DeserializeOwned + Any>(&self, bytes: &[u8]) -> Result<T, Error> {
        let mut json: Value = serde_json::from_slice(bytes).map_err(serde_err)?;
        if self.options.polymorphic {
            let registry = self.require_registry().await?;
            json = strip_types(json, &registry)?;
        }
        serde_json::from_value(json).map_err(serde_err)
    }

    pub async fn decode_reader<T: DeserializeOwned + Any>(
        &self,
        reader: impl Read,
    ) -> Result<T, Error> {
        self.decode_slice(&read_all(reader)?).await
    }

    /// Decodes a value whose type comes from its discriminator (Go's `api.Late`);
    /// without one, the result holds a `serde_json::Value`.
    pub async fn decode_slice_any(&self, bytes: &[u8]) -> Result<Instance, Error> {
        let json: Value = serde_json::from_slice(bytes).map_err(serde_err)?;
        let registry = self.require_registry().await?;
        Codec {
            registry: &registry,
        }
        .decode_poly(json)
    }

    pub async fn decode_reader_any(&self, reader: impl Read) -> Result<Instance, Error> {
        self.decode_slice_any(&read_all(reader)?).await
    }

    /// Decodes an array of untyped values (Go's `[]any`), each typed by its own
    /// discriminator like [`decode_slice_any`](Json::decode_slice_any). Accepts a plain
    /// array or a `{"@type": "[]id", "@values": [..]}` wrapper; elements without a
    /// discriminator take the wrapper's element type when it is a registered one.
    /// Anything other than an array fails with [`JsonError::Malformed`].
    pub async fn decode_slice_many_any(&self, bytes: &[u8]) -> Result<Vec<Instance>, Error> {
        let json: Value = serde_json::from_slice(bytes).map_err(serde_err)?;
        let registry = self.require_registry().await?;
        Codec {
            registry: &registry,
        }
        .decode_many(json)
    }

    pub async fn decode_reader_many_any(&self, reader: impl Read) -> Result<Vec<Instance>, Error> {
        self.decode_slice_many_any(&read_all(reader)?).await
    }

    /// Encodes an untyped value (registered types only), always with type info.
    pub async fn to_vec_any(&self, value: &Instance) -> Result<Vec<u8>, Error> {
        let registry = self.require_registry().await?;
        let mut json = Codec {
            registry: &registry,
        }
        .encode_poly(value)?;
        if self.options.camel_case {
            json = camel_case(json);
        }
        self.write(&json)
    }

    /// `{"payload": ..}` (Go's `stdjson.MessageSurrogate`), payload with type info.
    pub async fn encode_message(&self, message: &Message) -> Result<Vec<u8>, Error> {
        let registry = self.require_registry().await?;
        let payload = Codec {
            registry: &registry,
        }
        .encode_poly(&message.0)?;
        self.write(&serde_json::json!({ "payload": payload }))
    }

    pub async fn decode_message(&self, bytes: &[u8]) -> Result<Message, Error> {
        let json: Value = serde_json::from_slice(bytes).map_err(serde_err)?;
        let payload = json
            .get("payload")
            .cloned()
            .ok_or_else(|| malformed("message has no payload"))?;
        let registry = self.require_registry().await?;
        Codec {
            registry: &registry,
        }
        .decode_message(payload)
    }

    /// `{"payload": <error surrogate>}`: Go's `json.Outcome` for [`Error::Validation`],
    /// else `json.Error` with the error's message (as `ScheduledResult` writes errors).
    pub async fn encode_error_message(&self, error: &Error) -> Result<Vec<u8>, Error> {
        let registry = self.require_registry().await?;
        let payload = Codec {
            registry: &registry,
        }
        .encode_error(error)?;
        self.write(&serde_json::json!({ "payload": payload }))
    }

    /// Decodes an error written by [`encode_error_message`](Json::encode_error_message):
    /// `json.Outcome` becomes [`Error::Validation`], `json.Error` an [`Error::Failed`]
    /// holding a [`RemoteError`], and any other payload a `RemoteError` naming its type.
    pub async fn decode_error_message(&self, bytes: &[u8]) -> Result<Error, Error> {
        let json: Value = serde_json::from_slice(bytes).map_err(serde_err)?;
        let payload = json
            .get("payload")
            .cloned()
            .ok_or_else(|| malformed("error has no payload"))?;
        let registry = self.require_registry().await?;
        Codec {
            registry: &registry,
        }
        .decode_error(payload)
    }

    async fn type_info<T: Any + Send + Sync>(&self, value: &T) -> Result<TypeFieldInfo, Error> {
        let format = self
            .options
            .type_info_format
            .as_deref()
            .unwrap_or(TYPE_INFO)
            .to_string();
        match self.composer.map_to::<TypeFieldInfo>(value, format).await {
            Err(Error::NotHandled { .. }) => {}
            other => return other,
        }
        let registry = self.registry().await?;
        let id = registry
            .as_ref()
            .and_then(|r| r.id_of::<T>())
            .unwrap_or_else(|| type_name::<T>());
        Ok(TypeFieldInfo::new(id))
    }

    fn write(&self, json: &Value) -> Result<Vec<u8>, Error> {
        let Some(indent) = &self.options.indent else {
            if self.options.prefix.is_some() {
                return self.indented(json, "");
            }
            return serde_json::to_vec(json).map_err(serde_err);
        };
        self.indented(json, indent)
    }

    fn indented(&self, json: &Value, indent: &str) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        let formatter = serde_json::ser::PrettyFormatter::with_indent(indent.as_bytes());
        let mut ser = serde_json::Serializer::with_formatter(&mut out, formatter);
        json.serialize(&mut ser).map_err(serde_err)?;
        if let Some(prefix) = self.options.prefix.as_deref().filter(|p| !p.is_empty()) {
            let text = String::from_utf8(out).map_err(Error::failed)?;
            return Ok(text.replace('\n', &format!("\n{prefix}")).into_bytes());
        }
        Ok(out)
    }
}

fn read_all(mut reader: impl Read) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).map_err(Error::failed)?;
    Ok(bytes)
}

/// Validates and removes discriminators so serde sees plain data.
fn strip_types(json: Value, registry: &TypeRegistry) -> Result<Value, Error> {
    let json = match json {
        Value::Array(items) => {
            return items
                .into_iter()
                .map(|item| strip_types(item, registry))
                .collect::<Result<Vec<_>, _>>()
                .map(Value::Array)
        }
        other => other,
    };
    match split_type_info(json)? {
        (Some(id), value) if !registry.is_registered(&id) => {
            let _ = value;
            Err(JsonError::UnknownTypeId(id).into())
        }
        (Some(_), value @ Value::Array(_)) => strip_types(value, registry),
        (_, value) => Ok(value),
    }
}

/// Encodes with default options (Go's `maps.Out[[]byte](h, v, api.ToJson)`).
pub async fn to_vec<T: Serialize + Any + Send + Sync>(
    composer: &Composer,
    value: &T,
) -> Result<Vec<u8>, Error> {
    Json::new(composer).to_vec(value).await
}

pub async fn to_string<T: Serialize + Any + Send + Sync>(
    composer: &Composer,
    value: &T,
) -> Result<String, Error> {
    Json::new(composer).to_string(value).await
}

/// Decodes with default options (Go's `maps.Out[T](h, bytes, api.FromJson)`).
pub async fn from_slice<T: DeserializeOwned + Any>(
    composer: &Composer,
    bytes: &[u8],
) -> Result<T, Error> {
    Json::new(composer).decode_slice(bytes).await
}

// ===================================================================== feature

/// Provides the [`TypeRegistry`] to [`Json`].
struct JsonTypes(Arc<TypeRegistry>);

#[handler(no_constructor)]
impl JsonTypes {
    #[provides]
    fn types(&self) -> Arc<TypeRegistry> {
        self.0.clone()
    }
}

/// Installs json support and its type registry (Go's `stdjson.Feature()`, which
/// also installs `api.Feature()`).
///
/// [`register`](Feature::register) gives a type an id for polymorphic json, and also
/// registers `Vec<T>` as `"[]id"`.
pub struct Feature {
    registry: TypeRegistry,
}

impl Feature {
    pub fn new() -> Self {
        Feature {
            registry: TypeRegistry::builtins(),
        }
    }

    pub fn register<T: Serialize + DeserializeOwned + Any + Send + Sync>(
        mut self,
        id: &str,
    ) -> Self {
        self.registry.add_serde::<T>(id);
        self.registry.add_serde::<Vec<T>>(&format!("[]{id}"));
        self
    }
}

impl Default for Feature {
    fn default() -> Self {
        Self::new()
    }
}

impl crate::Feature for Feature {
    fn install(self, setup: Setup) -> Setup {
        setup
            .install(super::Feature)
            .instance(JsonTypes(Arc::new(self.registry)))
    }
}

impl fmt::Debug for TypeRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut ids: Vec<&str> = self.by_id.keys().map(String::as_str).collect();
        ids.sort_unstable();
        f.debug_struct("TypeRegistry").field("ids", &ids).finish()
    }
}

impl fmt::Debug for Json<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Json")
            .field("options", &self.options)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Feature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Feature")
            .field("registry", &self.registry)
            .finish()
    }
}
