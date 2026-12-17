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
//! **Miruken stays in the loop.** A `#[maps(to = "application/json")]` method for a
//! type overrides its serialization, and `#[maps(to = "type:info")]` (or the format
//! set with [`Json::type_info_format`]) methods returning [`TypeFieldInfo`] override
//! type ids, as in Go.
//!
//! **Wire compatibility with Go.** [`api::Message`](Message) encodes as
//! `{"payload": ..}`, batches and [`ScheduledResult`] use Go's
//! surrogates (`json.Concurrent`, `json.Sequential`, `stdjson.ScheduledResult`,
//! `json.Error`, `json.Outcome`), and primitives use Go's type ids (`int`, `[]string`, ..).
//!
//! **Nested polymorphism.** Fields typed [`Any`] (any registered type, like a Go `any`
//! field) and [`Poly<T>`] (a registered `T`, or a trait object `dyn Trait` whose
//! implementations are registered with [`Feature::implements`]) write and read their
//! own `@type` discriminators through the registry:
//!
//! ```
//! use std::sync::Arc;
//! use miruken::api::json::{self, AsAny, Json, Poly};
//! use miruken::{block_on, Setup};
//! use serde::{Deserialize, Serialize};
//!
//! trait Shape: AsAny { fn area(&self) -> f64; }
//!
//! #[derive(Serialize, Deserialize)]
//! struct Square { side: f64 }
//! impl Shape for Square { fn area(&self) -> f64 { self.side * self.side } }
//!
//! #[derive(Serialize, Deserialize)]
//! struct Drawing { title: String, note: json::Any, shapes: Vec<Poly<dyn Shape>> }
//!
//! let ctx = Setup::new()
//!     .install(
//!         json::Feature::new()
//!             .register::<Square>("geo.Square")
//!             .implements(|s: Arc<Square>| -> Arc<dyn Shape> { s }),
//!     )
//!     .build();
//! let drawing = Drawing {
//!     title: "plan".into(),
//!     note: json::Any::new(Square { side: 1.0 }),
//!     shapes: vec![Poly::from_arc(Arc::new(Square { side: 2.0 }) as Arc<dyn Shape>)],
//! };
//! let text = block_on(json::to_string(&ctx, &drawing))?;
//! assert_eq!(
//!     text,
//!     r#"{"title":"plan","note":{"@type":"geo.Square","side":1.0},"shapes":[{"@type":"geo.Square","side":2.0}]}"#
//! );
//! let back: Drawing = block_on(json::from_slice(&ctx, text.as_bytes()))?;
//! assert_eq!(back.shapes[0].area(), 4.0);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Go writes a nil slice or map as `null`: see [`null_default`] for fields that a Go
//! service fills.
//!
//! Serde gives `Serialize`/`Deserialize` impls no context, so [`Json`] (and the api
//! codec) make the registry current on the thread for the span of each synchronous
//! serde call. Outside that span these fields fail with [`JsonError::NoRegistry`].
//! Nested values use the registry's serde encoding and the default `@type`/`@values`
//! names: `#[maps]` overrides apply to the top-level value only.

use std::any::{type_name, Any as StdAny, TypeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::fmt;
use std::io::{self, Read, Write};
use std::ops::Deref;
use std::sync::Arc;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::ser::{CompactFormatter, Formatter, PrettyFormatter};
use serde_json::{Map, Value};

use super::{ConcurrentBatch, Message, Published, ScheduledResult, SequentialBatch};
use crate::validates::Outcome;
use crate::{handler, Composer, Error, HandleContext, Instance, Setup};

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
fn downcast<T: StdAny>(value: &(dyn StdAny + Send + Sync)) -> Result<&T, Error> {
    (value as &dyn StdAny)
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
    /// An [`Any`] or [`Poly`] field was encoded or decoded outside [`Json`], so no
    /// type registry was current.
    NoRegistry,
    /// A [`Poly<T>`] field's discriminator is missing (`found` is `None`) or names a
    /// type other than `expected`.
    WrongTypeId {
        expected: String,
        found: Option<String>,
    },
    /// A [`Poly<dyn Trait>`](Poly) field names a registered type that has no
    /// [`Feature::implements`] cast to the trait object.
    NotImplemented { id: String, target: String },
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
            JsonError::NoRegistry => f.write_str(
                "json: no type registry: encode and decode json::Any and json::Poly \
                 fields through api::json::Json",
            ),
            JsonError::WrongTypeId {
                expected,
                found: Some(found),
            } => write!(f, "json: expected type id {expected:?}, found {found:?}"),
            JsonError::WrongTypeId {
                expected,
                found: None,
            } => write!(f, "json: expected type id {expected:?}, found none"),
            JsonError::NotImplemented { id, target } => write!(
                f,
                "json: {id:?} is not registered as {target} (register it with Feature::implements)"
            ),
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
    dyn Fn(&(dyn StdAny + Send + Sync), &Codec<'_>) -> Result<Value, Error> + Send + Sync;
type DeserializeFn = dyn Fn(Value, &Codec<'_>) -> Result<Instance, Error> + Send + Sync;
/// Turns an `Instance` of a concrete type into one holding an `Arc<dyn Trait>`.
type CastFn = dyn Fn(&Instance) -> Option<Instance> + Send + Sync;

struct Entry {
    id: String,
    type_id: TypeId,
    serialize: Box<SerializeFn>,
    deserialize: Box<DeserializeFn>,
}

/// Type ids for polymorphic json (Go uses `creates.It` keyed by type name). Built by
/// [`Feature`] and provided through the composer.
#[derive(Clone, Default)]
pub struct TypeRegistry {
    by_type: HashMap<TypeId, Arc<Entry>>,
    by_id: HashMap<String, Arc<Entry>>,
    /// Keyed by (concrete type, trait object type).
    casts: HashMap<(TypeId, TypeId), Arc<CastFn>>,
}

impl TypeRegistry {
    fn add(&mut self, entry: Entry) {
        let entry = Arc::new(entry);
        self.by_type
            .entry(entry.type_id)
            .or_insert_with(|| entry.clone());
        self.by_id.insert(entry.id.clone(), entry);
    }

    fn add_cast<C, D>(&mut self, cast: impl Fn(Arc<C>) -> Arc<D> + Send + Sync + 'static)
    where
        C: Send + Sync + 'static,
        D: ?Sized + Send + Sync + 'static,
    {
        self.casts.insert(
            (TypeId::of::<C>(), TypeId::of::<D>()),
            Arc::new(move |instance| instance.get::<C>().map(|c| Instance::of(cast(c)))),
        );
    }

    fn add_serde<T: Serialize + DeserializeOwned + StdAny + Send + Sync>(&mut self, id: &str) {
        self.add(Entry {
            id: id.into(),
            type_id: TypeId::of::<T>(),
            serialize: Box::new(|value, codec| {
                let value = downcast::<T>(value)?;
                serde_scope(Some(codec.registry), || serde_json::to_value(value))
            }),
            deserialize: Box::new(|value, codec| {
                serde_scope(Some(codec.registry), || serde_json::from_value::<T>(value))
                    .map(Instance::new)
            }),
        });
    }

    fn add_custom<T: StdAny>(
        &mut self,
        id: &str,
        serialize: impl Fn(&T, &Codec<'_>) -> Result<Value, Error> + Send + Sync + 'static,
        deserialize: impl Fn(Value, &Codec<'_>) -> Result<Instance, Error> + Send + Sync + 'static,
    ) {
        self.add(Entry {
            id: id.into(),
            type_id: TypeId::of::<T>(),
            serialize: Box::new(move |value, codec| serialize(downcast::<T>(value)?, codec)),
            deserialize: Box::new(deserialize),
        });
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
            // Both write Go's `[]any`; the last one decodes it, so its elements are typed.
            Vec<Value> => "[]interface {}";
            Vec<Any> => "[]interface {}";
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

/// A type the json codec can use for a type id the [`Feature`] didn't
/// [`register`](Feature::register): what a `#[creates(key = "id")]` method returns so
/// handlers can supply `@type` names, as Go's `GoPolymorphism` resolves type names
/// through `creates.It`.
///
/// When a decoded payload names an id the registry lacks, [`Json`] asks
/// [`Composer::create_key`] for a `JsonType` under that id. An id `"[]x"` (an array)
/// or `"*x"` (Go's pointer names) asks for `"x"`. An id nothing creates (or a
/// `#[creates]` method answering with something other than a `JsonType`) still fails
/// with [`JsonError::UnknownTypeId`]. Encoding keeps using the registered ids, so a type
/// known only this way is written with its id only when the registry also has it.
///
/// ```
/// use miruken::api::json::{self, Json, JsonType};
/// use miruken::{block_on, creates, Instance, Setup};
/// use serde::{Deserialize, Serialize};
///
/// #[derive(Serialize, Deserialize)]
/// struct Player { name: String }
///
/// #[creates(key = "game.Player")]
/// fn player_type() -> JsonType {
///     JsonType::of::<Player>()
/// }
///
/// let ctx = Setup::new().install(json::Feature::new()).handler::<player_type>().build();
/// let value: Instance =
///     block_on(Json::new(&ctx).decode_slice_any(br#"{"@type":"game.Player","name":"Ann"}"#))?;
/// assert_eq!(value.get::<Player>().unwrap().name, "Ann");
/// # Ok::<(), miruken::Error>(())
/// ```
#[derive(Clone, Copy)]
pub struct JsonType {
    name: &'static str,
    add: fn(&mut TypeRegistry, &str),
    add_list: fn(&mut TypeRegistry, &str),
}

impl JsonType {
    /// `T` through serde; an array id gives a `Vec<T>`.
    pub fn of<T: Serialize + DeserializeOwned + StdAny + Send + Sync>() -> Self {
        JsonType {
            name: type_name::<T>(),
            add: TypeRegistry::add_serde::<T>,
            add_list: TypeRegistry::add_serde::<Vec<T>>,
        }
    }

    /// The Rust type's name.
    pub fn type_name(&self) -> &'static str {
        self.name
    }
}

impl fmt::Debug for JsonType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JsonType({})", self.name)
    }
}

/// Adds every discriminator in `json` that `registry` lacks to `out`, once.
fn unknown_type_ids(json: &Value, registry: &TypeRegistry, out: &mut Vec<String>) {
    match json {
        Value::Object(fields) => {
            for field in KNOWN_TYPE_FIELDS {
                if let Some(Value::String(id)) = fields.get(field) {
                    if !id.is_empty() && !registry.is_registered(id) && !out.contains(id) {
                        out.push(id.clone());
                    }
                }
            }
            for value in fields.values() {
                unknown_type_ids(value, registry, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                unknown_type_ids(item, registry, out);
            }
        }
        _ => {}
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
    registry: &'r Arc<TypeRegistry>,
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

// ===================================================================== Go's null

/// Decodes `null` as `T::default()`, for a field that a Go service writes: Go encodes a
/// nil slice or map as `null`, which a `Vec` or a map refuses. Serde's `default` covers
/// a missing field only, so use both:
///
/// ```
/// use miruken::api::json;
/// use serde::Deserialize;
///
/// #[derive(Deserialize)]
/// struct Team {
///     #[serde(default, deserialize_with = "json::null_default")]
///     players: Vec<String>,
/// }
///
/// let team: Team = serde_json::from_str(r#"{"players":null}"#)?;
/// assert!(team.players.is_empty());
/// # Ok::<(), serde_json::Error>(())
/// ```
///
/// It is chosen per field because `null` has a meaning of its own in others, such as
/// an `Option` or an [`Any`].
pub fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
}

// ===================================================================== nested fields

thread_local! {
    /// The registry for the serde call in progress on this thread (see [`serde_scope`]).
    static SCOPE: RefCell<Option<Scope>> = const { RefCell::new(None) };
}

/// What [`Any`] and [`Poly`] fields read during one synchronous serde call.
struct Scope {
    registry: Option<Arc<TypeRegistry>>,
    /// The library error behind the last serde error a field raised, so the codec can
    /// return it rather than its text.
    failure: Option<Error>,
}

/// Restores the enclosing scope on drop, so nested and panicking calls are safe.
struct ScopeGuard {
    previous: Option<Scope>,
}

impl ScopeGuard {
    fn enter(registry: Option<Arc<TypeRegistry>>) -> Self {
        let scope = Scope {
            registry,
            failure: None,
        };
        ScopeGuard {
            previous: SCOPE.with(|current| current.borrow_mut().replace(scope)),
        }
    }

    fn take_failure(&self) -> Option<Error> {
        SCOPE.with(|current| {
            current
                .borrow_mut()
                .as_mut()
                .and_then(|scope| scope.failure.take())
        })
    }
}

impl Drop for ScopeGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        SCOPE.with(|current| *current.borrow_mut() = previous);
    }
}

/// Runs a synchronous serde call with `registry` current, for the span of the call.
/// Nothing awaits inside, so this is sound under multi-threaded runtimes. A field's
/// failure comes back as its library error (e.g. [`Error::Json`]), not as text.
fn serde_scope<R>(
    registry: Option<&Arc<TypeRegistry>>,
    f: impl FnOnce() -> serde_json::Result<R>,
) -> Result<R, Error> {
    let guard = ScopeGuard::enter(registry.cloned());
    f().map_err(|e| match guard.take_failure() {
        // Only if serde passed the field's error through unchanged (an untagged enum,
        // for example, replaces it after trying other variants).
        Some(failure) if e.to_string().starts_with(&failure.to_string()) => failure,
        _ => serde_err(e),
    })
}

/// The registry made current by [`serde_scope`].
fn current_registry() -> Result<Arc<TypeRegistry>, Error> {
    SCOPE
        .with(|current| {
            current
                .borrow()
                .as_ref()
                .and_then(|scope| scope.registry.clone())
        })
        .ok_or(Error::Json(JsonError::NoRegistry))
}

/// Records `error` for the enclosing [`serde_scope`] and returns its text for serde.
fn fail(error: Error) -> String {
    let message = error.to_string();
    SCOPE.with(|current| {
        if let Some(scope) = current.borrow_mut().as_mut() {
            scope.failure = Some(error);
        }
    });
    message
}

/// A field holding a value of any registered type, written with its type
/// discriminator (Go's `any` field). `()` is `null`; json without a discriminator
/// decodes as a `serde_json::Value`.
///
/// Encode and decode it through [`Json`] (or the api codec): plain `serde_json` calls
/// fail with [`JsonError::NoRegistry`]. A value whose type is not registered fails to
/// encode with [`JsonError::Unregistered`].
#[derive(Clone, Debug)]
pub struct Any(pub Instance);

impl Any {
    pub fn new<T: Send + Sync + 'static>(value: T) -> Self {
        Any(Instance::new(value))
    }

    pub fn into_inner(self) -> Instance {
        self.0
    }
}

impl From<Instance> for Any {
    fn from(instance: Instance) -> Self {
        Any(instance)
    }
}

impl Deref for Any {
    type Target = Instance;

    fn deref(&self) -> &Instance {
        &self.0
    }
}

impl Serialize for Any {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        current_registry()
            .and_then(|registry| {
                Codec {
                    registry: &registry,
                }
                .encode_poly(&self.0)
            })
            .map_err(|e| serde::ser::Error::custom(fail(e)))?
            .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Any {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        current_registry()
            .and_then(|registry| {
                Codec {
                    registry: &registry,
                }
                .decode_poly(value)
            })
            .map(Any)
            .map_err(|e| serde::de::Error::custom(fail(e)))
    }
}

/// Reaches the concrete type behind a trait object, so [`Poly<dyn Trait>`](Poly) can
/// find its registered id. Make it a supertrait of the traits you use in `Poly`
/// (`trait Shape: AsAny { .. }`); every sized `Send + Sync + 'static` type implements
/// it.
pub trait AsAny: StdAny + Send + Sync {
    fn as_any(&self) -> &(dyn StdAny + Send + Sync);

    /// The concrete type's name, for errors.
    fn any_type_name(&self) -> &'static str;
}

impl<T: StdAny + Send + Sync> AsAny for T {
    fn as_any(&self) -> &(dyn StdAny + Send + Sync) {
        self
    }

    fn any_type_name(&self) -> &'static str {
        type_name::<T>()
    }
}

/// A field holding a registered `T`, written with its type discriminator.
///
/// - For a concrete `T`, decoding requires a discriminator naming `T`'s registered id
///   (or an alias of it) and fails with [`JsonError::WrongTypeId`] otherwise.
/// - For a trait object `T = dyn Trait` (where `Trait: AsAny`), decoding accepts any
///   registered type that has a [`Feature::implements`] cast to `dyn Trait`, and fails
///   with [`JsonError::NotImplemented`] for one that doesn't. Encoding finds the id of
///   the concrete type behind the trait object.
///
/// It holds an `Arc<T>`, because a trait object can't be held by value; it derefs to
/// `T`. As with [`Any`], encode and decode it through [`Json`].
pub struct Poly<T: ?Sized>(pub Arc<T>);

impl<T> Poly<T> {
    pub fn new(value: T) -> Self {
        Poly(Arc::new(value))
    }
}

impl<T: ?Sized> Poly<T> {
    pub fn from_arc(value: Arc<T>) -> Self {
        Poly(value)
    }

    pub fn into_arc(self) -> Arc<T> {
        self.0
    }
}

impl<T: ?Sized> From<Arc<T>> for Poly<T> {
    fn from(value: Arc<T>) -> Self {
        Poly(value)
    }
}

impl<T: ?Sized> Clone for Poly<T> {
    fn clone(&self) -> Self {
        Poly(self.0.clone())
    }
}

impl<T: ?Sized> Deref for Poly<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T: ?Sized + fmt::Debug> fmt::Debug for Poly<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Poly").field(&&*self.0).finish()
    }
}

impl<T: ?Sized + PartialEq> PartialEq for Poly<T> {
    fn eq(&self, other: &Self) -> bool {
        *self.0 == *other.0
    }
}

impl<T: ?Sized + AsAny> Serialize for Poly<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let value: &T = &self.0;
        encode_concrete(value.as_any(), value.any_type_name())
            .map_err(|e| serde::ser::Error::custom(fail(e)))?
            .serialize(serializer)
    }
}

impl<'de, T: ?Sized + Send + Sync + 'static> Deserialize<'de> for Poly<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        decode_as::<T>(value)
            .map(Poly)
            .map_err(|e| serde::de::Error::custom(fail(e)))
    }
}

/// Encodes a value by its concrete type's registered entry, with type info.
fn encode_concrete(value: &(dyn StdAny + Send + Sync), name: &str) -> Result<Value, Error> {
    let registry = current_registry()?;
    let entry = registry
        .by_type
        .get(&value.type_id())
        .ok_or_else(|| JsonError::Unregistered(name.into()))?;
    let json = (entry.serialize)(
        value,
        &Codec {
            registry: &registry,
        },
    )?;
    Ok(with_type_info(json, &TypeFieldInfo::new(&entry.id)))
}

/// Decodes a discriminated value as a `T`: the registered `T` itself, or a type with a
/// registered cast to `T`.
fn decode_as<T: ?Sized + Send + Sync + 'static>(value: Value) -> Result<Arc<T>, Error> {
    let registry = current_registry()?;
    let target = TypeId::of::<T>();
    let own = registry.by_type.get(&target);
    let expected = || own.map_or_else(|| type_name::<T>().to_string(), |e| e.id.clone());
    let (id, value) = split_type_info(value)?;
    let Some(id) = id else {
        return Err(JsonError::WrongTypeId {
            expected: expected(),
            found: None,
        }
        .into());
    };
    let wrong = |id: String| -> Error {
        JsonError::WrongTypeId {
            expected: expected(),
            found: Some(id),
        }
        .into()
    };
    let Some(entry) = registry.by_id.get(&id) else {
        return Err(match own {
            Some(_) => wrong(id),
            None => JsonError::UnknownTypeId(id).into(),
        });
    };
    let codec = Codec {
        registry: &registry,
    };
    let instance = if entry.type_id == target {
        (entry.deserialize)(value, &codec)?
    } else if let Some(cast) = registry.casts.get(&(entry.type_id, target)) {
        let concrete = (entry.deserialize)(value, &codec)?;
        cast(&concrete).ok_or_else(|| mismatch::<T>(&concrete))?
    } else if own.is_some() {
        return Err(wrong(id));
    } else {
        return Err(JsonError::NotImplemented {
            id,
            target: type_name::<T>().into(),
        }
        .into());
    };
    instance.get::<T>().ok_or_else(|| mismatch::<T>(&instance))
}

fn mismatch<T: ?Sized>(found: &Instance) -> Error {
    Error::TypeMismatch {
        context: "json::Poly".into(),
        expected: type_name::<T>().into(),
        found: found.type_name().into(),
    }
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
    /// Write `<`, `>`, `&`, U+2028 and U+2029 as `\u` escapes (Go's `EscapeHTML`, which
    /// is on by default there).
    pub escape_html: bool,
}

/// Json encoding and decoding through a composer.
#[derive(Clone)]
#[must_use]
pub struct Json<'c> {
    composer: &'c Composer,
    options: Options,
}

impl<'c> Json<'c> {
    /// The composer values are mapped through.
    #[cfg(feature = "content")]
    pub(crate) fn composer(&self) -> &'c Composer {
        self.composer
    }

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

    /// Writes `<`, `>`, `&`, U+2028 and U+2029 in strings and keys as `\u003c`,
    /// `\u003e`, `\u0026`, `\u2028` and `\u2029`, so the json can be put in an html page,
    /// as Go does unless told not to (`Options.EscapeHTML`). Off by default; both forms
    /// decode alike. What a `#[maps(to = "application/json")]` method writes, and the
    /// [`prefix`](Json::prefix), are left as they are.
    pub fn escape_html(mut self, escape: bool) -> Self {
        self.options.escape_html = escape;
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

    /// `registry`, extended with the types `#[creates]` methods supply (as
    /// [`JsonType`]s) for the discriminators in `json` it lacks.
    async fn extend_registry(
        &self,
        json: &Value,
        registry: Arc<TypeRegistry>,
    ) -> Result<Arc<TypeRegistry>, Error> {
        let mut unknown = Vec::new();
        unknown_type_ids(json, &registry, &mut unknown);
        let mut extended: Option<TypeRegistry> = None;
        for id in unknown {
            let (list, element) = match id.strip_prefix("[]") {
                Some(element) => (true, element),
                None => (false, id.as_str()),
            };
            let element = element.strip_prefix('*').unwrap_or(element);
            match self
                .composer
                .create_key::<JsonType>(element.to_string())
                .await
            {
                Ok(json_type) => {
                    let r = extended.get_or_insert_with(|| (*registry).clone());
                    if list {
                        (json_type.add_list)(r, &id);
                    } else {
                        (json_type.add)(r, &id);
                    }
                }
                Err(e) if e.is_soft() || matches!(e, Error::TypeMismatch { .. }) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(extended.map_or(registry, Arc::new))
    }

    /// The registry for decoding `json` (see [`extend_registry`](Self::extend_registry)).
    async fn decoding_registry(&self, json: &Value) -> Result<Arc<TypeRegistry>, Error> {
        let registry = self.require_registry().await?;
        self.extend_registry(json, registry).await
    }

    /// Encodes `value`. A `#[maps(to = "application/json")]` method for `T` wins.
    pub async fn to_vec<T: Serialize + StdAny + Send + Sync>(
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
        let registry = self.registry().await?;
        let mut json = serde_scope(registry.as_ref(), || serde_json::to_value(value))?;
        if self.options.camel_case {
            json = camel_case(json);
        }
        if self.options.polymorphic {
            let info = self.type_info(value).await?;
            json = with_type_info(json, &info);
        }
        self.write(&json)
    }

    pub async fn to_string<T: Serialize + StdAny + Send + Sync>(
        &self,
        value: &T,
    ) -> Result<String, Error> {
        String::from_utf8(self.to_vec(value).await?).map_err(Error::failed)
    }

    /// Encodes `value` followed by a newline (like Go's `json.Encoder`).
    pub async fn to_writer<T: Serialize + StdAny + Send + Sync>(
        &self,
        value: &T,
        mut writer: impl Write,
    ) -> Result<(), Error> {
        let mut bytes = self.to_vec(value).await?;
        bytes.push(b'\n');
        writer.write_all(&bytes).map_err(Error::failed)
    }

    /// Decodes a `T`. With [`polymorphic`](Json::polymorphic), a type discriminator
    /// must name a registered type, and `@values` arrays are unwrapped. That applies to
    /// the top-level value and the elements of a top-level array, so decode a top-level
    /// `Vec<json::Any>` without `polymorphic` (or with
    /// [`decode_slice_many_any`](Json::decode_slice_many_any)).
    pub async fn decode_slice<T: DeserializeOwned + StdAny>(
        &self,
        bytes: &[u8],
    ) -> Result<T, Error> {
        let mut json: Value = serde_json::from_slice(bytes).map_err(serde_err)?;
        let registry = match self.registry().await? {
            Some(registry) => Some(self.extend_registry(&json, registry).await?),
            None => None,
        };
        if self.options.polymorphic {
            let registry = registry
                .as_ref()
                .ok_or(Error::Json(JsonError::NotInstalled))?;
            json = strip_types(json, registry)?;
        }
        serde_scope(registry.as_ref(), || serde_json::from_value(json))
    }

    pub async fn decode_reader<T: DeserializeOwned + StdAny>(
        &self,
        reader: impl Read,
    ) -> Result<T, Error> {
        self.decode_slice(&read_all(reader)?).await
    }

    /// Decodes a value whose type comes from its discriminator (Go's `api.Late`);
    /// without one, the result holds a `serde_json::Value`. A wrapped `[]interface {}`
    /// (Go's `[]any`) is a `Vec<`[`Any`]`>`, whose elements have their own types.
    pub async fn decode_slice_any(&self, bytes: &[u8]) -> Result<Instance, Error> {
        let json: Value = serde_json::from_slice(bytes).map_err(serde_err)?;
        let registry = self.decoding_registry(&json).await?;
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
        let registry = self.decoding_registry(&json).await?;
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

    /// `{"payload": ..}` (Go's `stdjson.MessageSurrogate`), payload with type info. A
    /// `()` payload is `null`.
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
        let registry = self.decoding_registry(&payload).await?;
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
        let registry = self.decoding_registry(&payload).await?;
        Codec {
            registry: &registry,
        }
        .decode_error(payload)
    }

    async fn type_info<T: StdAny + Send + Sync>(&self, value: &T) -> Result<TypeFieldInfo, Error> {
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
        let Options { indent, prefix, .. } = &self.options;
        if indent.is_none() && prefix.is_none() {
            return self.write_with(json, CompactFormatter);
        }
        let indent = indent.as_deref().unwrap_or_default();
        let out = self.write_with(json, PrettyFormatter::with_indent(indent.as_bytes()))?;
        if let Some(prefix) = prefix.as_deref().filter(|p| !p.is_empty()) {
            let text = String::from_utf8(out).map_err(Error::failed)?;
            return Ok(text.replace('\n', &format!("\n{prefix}")).into_bytes());
        }
        Ok(out)
    }

    fn write_with(&self, json: &Value, formatter: impl Formatter) -> Result<Vec<u8>, Error> {
        let mut out = Vec::new();
        if self.options.escape_html {
            let formatter = EscapeHtml(formatter);
            json.serialize(&mut serde_json::Serializer::with_formatter(
                &mut out, formatter,
            ))
        } else {
            json.serialize(&mut serde_json::Serializer::with_formatter(
                &mut out, formatter,
            ))
        }
        .map_err(serde_err)?;
        Ok(out)
    }
}

/// Escapes what Go's `EscapeHTML` does in strings and keys; `F` lays out the rest.
struct EscapeHtml<F>(F);

impl<F: Formatter> Formatter for EscapeHtml<F> {
    fn write_string_fragment<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> io::Result<()> {
        let mut rest = fragment;
        while let Some((at, c)) = rest
            .char_indices()
            .find(|(_, c)| matches!(c, '<' | '>' | '&' | '\u{2028}' | '\u{2029}'))
        {
            self.0.write_string_fragment(writer, &rest[..at])?;
            write!(writer, "\\u{:04x}", u32::from(c))?;
            rest = &rest[at + c.len_utf8()..];
        }
        self.0.write_string_fragment(writer, rest)
    }

    // What `PrettyFormatter` overrides.

    fn begin_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.begin_array(writer)
    }

    fn end_array<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.end_array(writer)
    }

    fn begin_array_value<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.0.begin_array_value(writer, first)
    }

    fn end_array_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.end_array_value(writer)
    }

    fn begin_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.begin_object(writer)
    }

    fn end_object<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.end_object(writer)
    }

    fn begin_object_key<W: ?Sized + Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.0.begin_object_key(writer, first)
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.begin_object_value(writer)
    }

    fn end_object_value<W: ?Sized + Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.end_object_value(writer)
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
pub async fn to_vec<T: Serialize + StdAny + Send + Sync>(
    composer: &Composer,
    value: &T,
) -> Result<Vec<u8>, Error> {
    Json::new(composer).to_vec(value).await
}

pub async fn to_string<T: Serialize + StdAny + Send + Sync>(
    composer: &Composer,
    value: &T,
) -> Result<String, Error> {
    Json::new(composer).to_string(value).await
}

/// Decodes with default options (Go's `maps.Out[T](h, bytes, api.FromJson)`).
pub async fn from_slice<T: DeserializeOwned + StdAny>(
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

/// Maps a [`Message`] to and from an `application/json` body (Go's `MessageSurrogate`
/// mappings), with [`Json::encode_message`] and [`Json::decode_message`]. Installed by
/// [`Feature`]; http picks it by format, so a `#[maps(to = "x/y")] fn(&Message) ->
/// Vec<u8>` (and `from`, `fn(&Vec<u8>) -> Message`) of your own adds another one.
#[derive(Debug, Default)]
pub struct MessageMapper;

#[handler]
impl MessageMapper {
    #[allow(clippy::ptr_arg)]
    #[maps(from = "application/json")]
    #[skip_filters]
    async fn read(body: &Vec<u8>, ctx: &HandleContext<'_>) -> Result<Message, Error> {
        Json::new(ctx.composer()).decode_message(body).await
    }

    #[maps(to = "application/json")]
    #[skip_filters]
    async fn write(message: &Message, ctx: &HandleContext<'_>) -> Result<Vec<u8>, Error> {
        Json::new(ctx.composer()).encode_message(message).await
    }
}

/// Installs json support and its type registry (Go's `stdjson.Feature()`, which
/// also installs `api.Feature()`).
///
/// [`register`](Feature::register) gives a type an id for polymorphic json, and also
/// registers `Vec<T>` as `"[]id"`.
#[derive(Clone)]
pub struct Feature {
    registry: TypeRegistry,
}

impl Feature {
    pub fn new() -> Self {
        Feature {
            registry: TypeRegistry::builtins(),
        }
    }

    pub fn register<T: Serialize + DeserializeOwned + StdAny + Send + Sync>(
        mut self,
        id: &str,
    ) -> Self {
        self.registry.add_serde::<T>(id);
        self.registry.add_serde::<Vec<T>>(&format!("[]{id}"));
        self
    }

    /// Lets [`Poly<D>`](Poly) fields, where `D` is a trait object such as
    /// `dyn Shape`, decode values of the concrete type `C`. `C` must also be
    /// [`register`](Feature::register)ed. The cast is usually an unsizing coercion:
    ///
    /// ```ignore
    /// .register::<Circle>("geo.Circle")
    /// .implements(|c: Arc<Circle>| -> Arc<dyn Shape> { c })
    /// ```
    pub fn implements<C, D>(
        mut self,
        cast: impl Fn(Arc<C>) -> Arc<D> + Send + Sync + 'static,
    ) -> Self
    where
        C: Send + Sync + 'static,
        D: ?Sized + Send + Sync + 'static,
    {
        self.registry.add_cast(cast);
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
            .instance(JsonTypes(Arc::new(self.registry)))
            .handler::<MessageMapper>()
    }

    fn depends_on(&self) -> Vec<Box<dyn crate::DynFeature>> {
        vec![Box::new(super::Feature)]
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
