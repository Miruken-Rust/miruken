//! Messaging on top of the core (Go's `api` package): [`post`], [`send`] and
//! [`publish`] with a per-call [stash](stash_put), [scheduling](sequential) of
//! batches of messages, and [routing](route_to) to named destinations.
//!
//! ```
//! use miruken::{api, block_on, handler, Setup};
//!
//! struct GetQuote(&'static str);
//! #[derive(Debug, PartialEq)]
//! struct Quote(&'static str, u32);
//!
//! #[derive(Default)]
//! struct Quotes;
//!
//! #[handler]
//! impl Quotes {
//!     #[handles]
//!     fn quote(&self, get: &GetQuote) -> Quote {
//!         Quote(get.0, get.0.len() as u32)
//!     }
//! }
//!
//! let ctx = Setup::new().install(api::Feature).handler::<Quotes>().build();
//! let quote: Quote = block_on(api::send(&ctx, &GetQuote("MSFT")))?;
//! assert_eq!(quote, Quote("MSFT", 4));
//!
//! // Untyped messages, run concurrently; each response is a `Result`.
//! let responses = block_on(api::concurrent(&ctx, [
//!     api::Message::new(GetQuote("APPL")),
//!     api::Message::new(GetQuote("GOOGL")),
//! ]))?;
//! assert_eq!(responses[1].as_ref().map_err(|e| e.to_string())?.get::<Quote>().ok_or("not a Quote")?.0, "GOOGL");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! The Go package's serialization pieces (polymorphism, mime parts, multipart) belong
//! with the `json` / `http` ports and are not here.

#[cfg(feature = "json")]
pub mod json;
mod route;
mod schedule;
pub(crate) mod stash;

use std::any::Any;
use std::fmt;
use std::future::Future;

use crate::rt::catch_unwind;
use crate::{Callback, Composer, Error, Handles, Instance, Key, PolicyRef, Setup};

pub use route::{route_to, send_routed, PassThroughRouter, Routed, Routes, MISSING_RESPONSE};
pub use schedule::{
    concurrent, sequential, ConcurrentBatch, Published, ScheduledResult, Scheduler, SequentialBatch,
};
pub use stash::{
    stash_drop, stash_get, stash_get_or_put, stash_get_or_put_with, stash_hide, stash_put,
    stash_put_shared,
};

/// The outcome of one untyped request: its response, or why it failed. A command
/// without a result responds with `()`.
pub type Response = Result<Instance, Error>;

/// A message whose type is known only at runtime, for batches and routes (Go's
/// `any` messages and `api.Message` envelope).
#[derive(Clone)]
pub struct Message(Instance);

impl Message {
    pub fn new<T: Any + Send + Sync>(message: T) -> Self {
        Message(Instance::new(message))
    }

    /// The message if it is a `T`.
    pub fn get<T: Any>(&self) -> Option<&T> {
        (self.value()? as &dyn Any).downcast_ref()
    }

    pub fn is<T: Any>(&self) -> bool {
        self.get::<T>().is_some()
    }

    pub fn key(&self) -> Key {
        self.0.key()
    }

    pub fn type_name(&self) -> &'static str {
        self.0.type_name()
    }

    /// A message from an untyped value created from an owned value.
    pub fn from_instance(instance: Instance) -> Option<Message> {
        instance.value_any()?;
        Some(Message(instance))
    }

    /// The message as an untyped [`Instance`].
    pub fn instance(&self) -> &Instance {
        &self.0
    }

    /// The message value. Always present: messages are only built from owned values
    /// ([`Message::new`], or [`Message::from_instance`], which checks).
    pub(crate) fn value(&self) -> Option<&(dyn Any + Send + Sync)> {
        self.0.value_any()
    }
}

impl fmt::Debug for Message {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Message<{}>", self.type_name())
    }
}

/// A handler panicked while processing a message (Go recovers these too).
#[derive(Debug)]
pub struct Panicked {
    pub operation: &'static str,
    pub message: String,
}

impl fmt::Display for Panicked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: panic: {}", self.operation, self.message)
    }
}

impl std::error::Error for Panicked {}

async fn guarded<T>(
    operation: &'static str,
    future: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    catch_unwind(future)
        .await
        .unwrap_or_else(|message| Err(Error::failed(Panicked { operation, message })))
}

/// Sends a command to the first handler that accepts it, with a fresh stash
/// (Go's `api.Post`). Panics in handlers become [`Panicked`] errors.
pub async fn post<M: Any + Send + Sync>(composer: &Composer, message: &M) -> Result<(), Error> {
    guarded("post", composer.with_stash().command(message)).await
}

/// Sends a request and returns the response, with a fresh stash (Go's `api.Send`).
pub async fn send<R: Send + Sync + 'static>(
    composer: &Composer,
    request: &(impl Any + Send + Sync),
) -> Result<R, Error> {
    guarded("send", composer.with_stash().request(request)).await
}

/// Sends a message to every handler that accepts it; none is fine (Go's
/// `api.Publish`).
pub async fn publish<M: Any + Send + Sync>(composer: &Composer, message: &M) -> Result<(), Error> {
    match guarded("publish", composer.with_stash().command_all(message)).await {
        Err(Error::NotHandled { .. }) => Ok(()),
        other => other,
    }
}

/// Untyped [`post`].
pub async fn post_message(composer: &Composer, message: &Message) -> Result<(), Error> {
    guarded("post", dispatch(composer, message, false))
        .await
        .map(|_| ())
}

/// Untyped [`send`]: the response as an [`Instance`] (`()` for commands).
pub async fn send_message(composer: &Composer, message: &Message) -> Response {
    guarded("send", dispatch(composer, message, false)).await
}

/// Untyped [`publish`].
pub async fn publish_message(composer: &Composer, message: &Message) -> Result<(), Error> {
    match guarded("publish", dispatch(composer, message, true)).await {
        Err(Error::NotHandled { .. }) => Ok(()),
        other => other.map(|_| ()),
    }
}

async fn dispatch(composer: &Composer, message: &Message, greedy: bool) -> Response {
    let composer = composer.with_stash();
    let Some(value) = message.value() else {
        return Err(Error::Invalid(format!(
            "{} cannot be sent: it was not created from an owned value",
            message.type_name()
        )));
    };
    let cb = Callback::with_input_any(PolicyRef::of::<Handles>(), message.key(), value);
    let results = composer.send(cb, greedy).await?;
    Ok(results
        .into_iter()
        .next()
        .map_or_else(|| Instance::new(()), flatten))
}

/// Handlers that answer with an untyped [`Instance`] get it wrapped once more by the
/// `#[handles]` conversion; unwrap it.
pub(crate) fn flatten(instance: Instance) -> Instance {
    match instance.get::<Instance>() {
        Some(inner) => (*inner).clone(),
        None => instance,
    }
}

/// Registers the api handlers: the [`Scheduler`] and the [`PassThroughRouter`]
/// (Go's `api.Feature()`).
pub struct Feature;

impl crate::Feature for Feature {
    fn install(self, setup: Setup) -> Setup {
        setup.handler::<Scheduler>().handler::<PassThroughRouter>()
    }
}
