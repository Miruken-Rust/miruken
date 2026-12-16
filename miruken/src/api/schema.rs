//! The json schemas of handled messages (`openapi` feature), for documenting an api.
//!
//! `#[handler]` attaches a [`MessageSchema`] to every `#[handles]` binding whose message
//! implements [`schemars::JsonSchema`], as [binding metadata](crate::Binding::metadata). A
//! message that doesn't implement it simply has none. The `miruken-http` crate collects
//! them with [`Setup::observe`](crate::Setup::observe) into an OpenAPI document.
//!
//! ```
//! use miruken::api::schema::{MessageSchema, ResponseSchema};
//! use miruken::{handles, Describe};
//! use schemars::JsonSchema;
//!
//! #[derive(JsonSchema)]
//! struct GetQuote { symbol: String }
//! #[derive(JsonSchema)]
//! struct Quote { value: u32 }
//!
//! #[handles]
//! fn quote(get: &GetQuote) -> Quote {
//!     Quote { value: get.symbol.len() as u32 }
//! }
//!
//! let handler = quote::describe();
//! let schema = handler.bindings()[0].metadata::<MessageSchema>().unwrap();
//! assert!(schema.request().is::<GetQuote>());
//! assert!(matches!(schema.response(), ResponseSchema::Type(t) if t.is::<Quote>()));
//! ```

use std::any::{type_name, TypeId};
use std::marker::PhantomData;

use schemars::{JsonSchema, Schema, SchemaGenerator};

use crate::api::json::TypeRegistry;
use crate::Binding;

/// A type with a json schema, and its id for polymorphic json, both looked up when asked.
#[derive(Clone, Copy, Debug)]
pub struct TypeSchema {
    type_id: TypeId,
    type_name: &'static str,
    id: fn(&TypeRegistry) -> Option<&str>,
    schema: fn(&mut SchemaGenerator) -> Schema,
}

impl TypeSchema {
    pub fn of<T: JsonSchema + 'static>() -> Self {
        TypeSchema {
            type_id: TypeId::of::<T>(),
            type_name: type_name::<T>(),
            id: TypeRegistry::id_of::<T>,
            schema: SchemaGenerator::subschema_for::<T>,
        }
    }

    pub fn type_id(&self) -> TypeId {
        self.type_id
    }

    pub fn type_name(&self) -> &'static str {
        self.type_name
    }

    pub fn is<T: 'static>(&self) -> bool {
        self.type_id == TypeId::of::<T>()
    }

    /// The type's id in `types`, if it is registered there.
    pub fn id<'r>(&self, types: &'r TypeRegistry) -> Option<&'r str> {
        (self.id)(types)
    }

    /// The type's schema, or a `$ref` to it among `generator`'s definitions.
    pub fn schema(&self, generator: &mut SchemaGenerator) -> Schema {
        (self.schema)(generator)
    }
}

/// What a binding answers a message with.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub enum ResponseSchema {
    /// Nothing: a command.
    None,
    /// A value whose type has a schema.
    Type(TypeSchema),
    /// A value of the named type, which has no schema.
    Unknown(&'static str),
}

/// The schemas of a `#[handles]` binding's message and response. See the
/// [module docs](self).
#[derive(Clone, Copy, Debug)]
pub struct MessageSchema {
    request: TypeSchema,
    response: ResponseSchema,
}

impl MessageSchema {
    pub fn new(request: TypeSchema, response: ResponseSchema) -> Self {
        MessageSchema { request, response }
    }

    pub fn request(&self) -> &TypeSchema {
        &self.request
    }

    pub fn response(&self) -> &ResponseSchema {
        &self.response
    }
}

// Generated code asks `(&Probe::<T>::new()).type_schema()`. Method lookup prefers
// `HasSchema`, for `Probe<T>`, and only when `T` has no `JsonSchema` takes another
// reference to reach `NoSchema`, for `&Probe<T>` (autoref specialization).

#[doc(hidden)]
#[derive(Debug)]
pub struct Probe<T: ?Sized>(PhantomData<fn(&T)>);

impl<T: ?Sized> Probe<T> {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Probe(PhantomData)
    }
}

#[doc(hidden)]
pub trait HasSchema {
    fn type_schema(&self) -> Option<TypeSchema>;
}

impl<T: JsonSchema + 'static> HasSchema for Probe<T> {
    fn type_schema(&self) -> Option<TypeSchema> {
        Some(TypeSchema::of::<T>())
    }
}

#[doc(hidden)]
pub trait NoSchema {
    fn type_schema(&self) -> Option<TypeSchema>;
}

impl<T: ?Sized> NoSchema for &Probe<T> {
    fn type_schema(&self) -> Option<TypeSchema> {
        None
    }
}

/// Attaches the schema of `binding`'s message, if it has one (generated code).
#[doc(hidden)]
pub fn attach(binding: Binding, request: Option<TypeSchema>, response: ResponseSchema) -> Binding {
    match request {
        Some(request) => binding.meta(MessageSchema::new(request, response)),
        None => binding,
    }
}

/// Wraps the binding of a `#[handles]` method (generated code).
#[doc(hidden)]
#[macro_export]
macro_rules! __message_schema {
    ($binding:expr, $request:ty) => {
        $crate::api::schema::attach(
            $binding,
            $crate::__type_schema!($request),
            $crate::api::schema::ResponseSchema::None,
        )
    };
    ($binding:expr, $request:ty, $response:ty) => {
        $crate::api::schema::attach(
            $binding,
            $crate::__type_schema!($request),
            match $crate::__type_schema!($response) {
                ::core::option::Option::Some(response) => {
                    $crate::api::schema::ResponseSchema::Type(response)
                }
                ::core::option::Option::None => $crate::api::schema::ResponseSchema::Unknown(
                    ::core::any::type_name::<$response>(),
                ),
            },
        )
    };
}

#[doc(hidden)]
#[macro_export]
macro_rules! __type_schema {
    ($type:ty) => {{
        #[allow(unused_imports)]
        use $crate::api::schema::{HasSchema as _, NoSchema as _};
        (&$crate::api::schema::Probe::<$type>::new()).type_schema()
    }};
}
