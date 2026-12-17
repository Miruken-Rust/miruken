//! Messaging on top of the core (Go's `api` package), as methods on [`Composer`]:
//! [`post`](Composer::post), [`send`](Composer::send) and
//! [`publish`](Composer::publish) with a per-call [stash](Composer::stash),
//! [scheduling](Composer::concurrent) of batches of messages, and
//! [routing](Routed::new) to named destinations.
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
//!     fn quote(get: &GetQuote) -> Quote {
//!         Quote(get.0, get.0.len() as u32)
//!     }
//! }
//!
//! let ctx = Setup::new().install(api::Feature).handler::<Quotes>().build();
//! let quote: Quote = block_on(ctx.send(&GetQuote("MSFT")))?;
//! assert_eq!(quote, Quote("MSFT", 4));
//!
//! // Untyped messages, run concurrently; each response is a `Result`.
//! let responses = block_on(ctx.concurrent([
//!     api::Message::new(GetQuote("APPL")),
//!     api::Message::new(GetQuote("GOOGL")),
//! ]))?;
//! assert_eq!(responses[1].as_ref().map_err(|e| e.to_string())?.get::<Quote>().ok_or("not a Quote")?.0, "GOOGL");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Polymorphic json is in [`json`] (`json` feature); media types, message parts and
//! multipart bodies are in `content` (`content` feature).

#[cfg(feature = "content")]
pub mod content;
#[cfg(feature = "json")]
pub mod json;
mod route;
mod schedule;
#[cfg(feature = "openapi")]
pub mod schema;
pub(crate) mod stash;

use std::any::Any;
use std::fmt;
use std::future::Future;

use crate::{Callback, Composer, Error, Handles, Instance, Key, PolicyRef, Setup};

pub use route::{PassThroughRouter, RouteReply, Routed, Routes};
pub use schedule::{ConcurrentBatch, Published, ScheduledResult, Scheduler, SequentialBatch};
pub use stash::Stash;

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

/// A handler panicked while processing a message (Go recovers these too), or an
/// [`effect::Async`](crate::effect::Async) effect panicked.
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

/// `future`, with a panic as a [`Panicked`] error naming `operation`.
pub(crate) async fn guarded<T>(
    operation: &'static str,
    future: impl Future<Output = Result<T, Error>>,
) -> Result<T, Error> {
    use futures::FutureExt;
    std::panic::AssertUnwindSafe(future)
        .catch_unwind()
        .await
        .unwrap_or_else(|payload| {
            let message = panic_message(payload.as_ref());
            Err(Error::failed(Panicked { operation, message }))
        })
}

/// The text a panic was raised with (`panic!("..")` carries a `&str` or a `String`).
fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "unknown panic".into()
    }
}

/// Messaging with a fresh, per-call stash (Go's `api.Post` / `api.Send` /
/// `api.Publish`). Unlike [`Composer::command`] and [`Composer::request`], these give
/// each call its own [stash](Composer::stash) and turn handler panics into
/// [`Panicked`] errors.
impl Composer {
    /// Sends a command to the first handler that accepts it (Go's `api.Post`).
    pub async fn post<M: Any + Send + Sync>(&self, message: &M) -> Result<(), Error> {
        guarded("post", self.with_stash().command(message)).await
    }

    /// Sends a request and returns the response (Go's `api.Send`).
    pub async fn send<R: Send + Sync + 'static>(
        &self,
        request: &(impl Any + Send + Sync),
    ) -> Result<R, Error> {
        guarded("send", self.with_stash().request(request)).await
    }

    /// Sends a request that may go without an answer: `None` when nothing handles it, or
    /// when a handler accepts it without a value. Other failures are errors, as in
    /// [`request_optional`](Composer::request_optional).
    pub async fn send_optional<R: Send + Sync + 'static>(
        &self,
        request: &(impl Any + Send + Sync),
    ) -> Result<Option<R>, Error> {
        guarded("send", self.with_stash().request_optional(request)).await
    }

    /// Sends a message to every handler that accepts it; none is fine (Go's
    /// `api.Publish`, which sends with [`notify`](Composer::notify) semantics).
    pub async fn publish<M: Any + Send + Sync>(&self, message: &M) -> Result<(), Error> {
        guarded("publish", self.with_stash().notify().command(message)).await
    }

    /// Untyped [`post`](Composer::post).
    pub async fn post_message(&self, message: &Message) -> Result<(), Error> {
        guarded("post", dispatch(self, message, false))
            .await
            .map(|_| ())
    }

    /// Untyped [`send`](Composer::send): the response as an [`Instance`] (`()` for
    /// commands).
    pub async fn send_message(&self, message: &Message) -> Response {
        guarded("send", dispatch(self, message, false)).await
    }

    /// Untyped [`publish`](Composer::publish).
    pub async fn publish_message(&self, message: &Message) -> Result<(), Error> {
        guarded("publish", dispatch(&self.notify(), message, false))
            .await
            .map(|_| ())
    }
}

async fn dispatch(composer: &Composer, message: &Message, greedy: bool) -> Response {
    let composer = composer.with_stash();
    let Some(value) = message.value() else {
        return Err(Error::NoInput);
    };
    let cb = Callback::with_input_any(PolicyRef::of::<Handles>(), message.key(), value);
    let results = composer.dispatch_callback(cb, greedy).await?;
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
#[derive(Debug)]
pub struct Feature;

impl crate::Feature for Feature {
    fn install(self, setup: Setup) -> Setup {
        let setup = setup.handler::<Scheduler>().handler::<PassThroughRouter>();
        #[cfg(feature = "content")]
        let setup = setup.handler::<content::MultipartMapper>();
        setup
    }
}
