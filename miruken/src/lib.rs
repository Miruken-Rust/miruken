//! A Rust port of [miruken-go](https://github.com/miruken-go/miruken)'s core:
//! callback-driven handlers, dependency injection and filter pipelines.
//!
//! Go miruken discovers handlers by reflecting over method signatures whose first
//! parameter is a policy spec (`*handles.It`, `*struct{ provides.It; provides.Single }`)
//! and reads options from struct tags. Rust has no runtime reflection, so the same
//! information is written as attributes and the [`handler`] macro turns it into a
//! [`HandlerDescriptor`] at compile time:
//!
//! ```
//! use std::sync::Arc;
//! use miruken::{block_on, handler, Setup};
//!
//! struct Greet(String);
//!
//! #[derive(Default)]
//! struct Greeter;
//!
//! #[handler]
//! impl Greeter {
//!     #[handles]
//!     async fn greet(cmd: &Greet, prefix: Arc<Prefix>) -> String {
//!         format!("{} {}", prefix.0, cmd.0)
//!     }
//! }
//!
//! struct Prefix(&'static str);
//!
//! #[derive(Default)]
//! struct Config;
//!
//! #[handler]
//! impl Config {
//!     #[provides(single)]
//!     fn prefix() -> Prefix {
//!         Prefix("Hello")
//!     }
//! }
//!
//! let ctx = Setup::new().handler::<Greeter>().handler::<Config>().build();
//! let reply: String = block_on(ctx.request(&Greet("World".into())))?;
//! assert_eq!(reply, "Hello World");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Free functions
//!
//! The role attributes ([`handles`], [`provides`], [`macro@maps`], [`creates`], [`macro@validates`]
//! and [`policy`]) also work on a plain function. The function becomes a handler type of
//! the same name, so injection, filters, lifestyles and discovery behave as in an `impl`
//! block:
//!
//! ```
//! use std::sync::Arc;
//! use miruken::{block_on, handles, provides, Setup};
//!
//! struct Greet(&'static str);
//! struct Prefix(&'static str);
//!
//! #[handles]
//! fn greet(cmd: &Greet, prefix: Arc<Prefix>) -> String {
//!     format!("{} {}", prefix.0, cmd.0)
//! }
//!
//! #[provides(single)]
//! fn prefix() -> Prefix {
//!     Prefix("Hello")
//! }
//!
//! let ctx = Setup::new().handler::<greet>().handler::<prefix>().build();
//! let reply: String = block_on(ctx.request(&Greet("World")))?;
//! assert_eq!(reply, "Hello World");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Async
//!
//! The core is async and runtime-agnostic: every [`Composer`] operation returns a
//! future, and any handler, provider, constructor or `#[init]` method may be an
//! `async fn` (Go returns `*promise.Promise[T]` for the same purpose). Plain `fn`s
//! still work and are wrapped. Futures are `Send`, so messages and handler state must
//! be `Send + Sync`. Await from a runtime (tokio, async-std, smol, ...) or call
//! [`block_on`] from synchronous code. [`Filter`]s, [`Dependency`], [`Resolver`] and
//! raw [`Handler`]s return a [`BoxFuture`]. A [`Lazy<T>`] parameter defers a
//! dependency until `.get().await`.
//!
//! # Batching
//!
//! [`Composer::batch`] runs a closure with a batching composer. Handlers fetch the
//! batch's [`Batcher`] with [`Composer::batcher`], queue work on it and return
//! [`Deferred`] results; when the closure ends every batcher's
//! [`complete`](Batcher::complete) flushes the work and settles them. A batcher that is
//! also a `#[handler]` can be fetched with [`Composer::batch_handler`] instead: it then
//! handles callbacks sent through the batch before the registered handlers.
//!
//! # Validation
//!
//! The [`mod@validates`] module ports Go's `validates` package: `#[validates]` methods,
//! structured [`validates::Outcome`]s with field paths, validation groups, and
//! [`validates::filter`] to reject invalid commands with [`Error::Validation`]. Types
//! can validate themselves ([`validates::ValidateMe`]) and keep their outcome
//! ([`validates::ValidationAware`]).
//!
//! # Logging
//!
//! With the `logs` feature, installing `logs::Feature` wraps every handled callback in
//! a `tracing` span and logs when it starts, completes and fails (Go's `logs` package).
//! Handlers can take a `logs::Logger` named after their type.
//!
//! # Configuration
//!
//! With the `config` feature, installing `config::Feature` with a `config::Provider`
//! lets handlers take typed, validated configuration as `config::Load<T>` parameters
//! (Go's `config` package). The `config-rs` feature adds a provider over the `config`
//! crate (files, environment).
//!
//! # Security
//!
//! With the `security` feature, the `security` module ports Go's `security` packages:
//! `Subject`s with principals and credentials, the `Authorizes` policy answered by
//! `#[policy(Authorizes)]` methods (`Composer::authorize`), the `security::Required`
//! filter that rejects unauthorized commands with `Error::AccessDenied`, and login
//! modules (`security::login`).
//!
//! # Lifestyles and contexts
//!
//! Provided instances are transient by default. `single` keeps one for the whole
//! application; `scoped` keeps one per [`Context`]; `rooted` keeps one per context tree,
//! in its root. [`Setup::build`] returns the root
//! context and [`Context::child`] creates nested ones (for example per request), which
//! can also hold per-request values via [`Context::store`] and per-request handlers via
//! [`Context::add_handler`]. A `single` that depends,
//! directly or through transients (or a [`Lazy`]), on a scoped, rooted or stored value
//! fails with [`Error::Captive`] instead of silently capturing it; so does a `rooted`
//! instance that depends on a scoped one or on a value that isn't the root's. Ending or
//! dropping a context releases its instances; ending also ends its descendants. Custom
//! lifestyles implement [`LifestyleProvider`].
//!
//! # Setup
//!
//! A [`Feature`] bundles registrations for [`Setup::install`]; closures, tuples and
//! `Vec`s of features are features. Each is installed once, and may depend on others,
//! which the application can replace. [`Setup::try_build`] returns the errors features
//! report. [`Setup::start`] also runs the application's [`Bootstrap`]s, and
//! [`Context::shutdown`] stops them.
//!
//! # Attribute reference
//!
//! On the impl block — `#[handler(single | scoped | rooted, no_constructor, disposable, contextual, implements(dyn Trait, ..), filter(F, ..), filters_from = field)]`
//! (`disposable`: [`Disposable`] scoped instances are disposed when their context ends;
//! `contextual`: [`Contextual`] scoped instances are bound to their context;
//! `filters_from`: a [`FilterSet`] field whose filters can change at runtime)
//!
//! On methods:
//! Any of these methods may be `async fn`.
//!
//! - `#[handles]` — first parameter `&T` is the message (`&dyn Any` handles everything;
//!   `&dyn Trait` handles every type declared with an [`Upcast`])
//! - `#[provides(key = "..", named = "..", single | scoped | rooted | lifestyle = L, strict)]`
//! - `#[provides(any, ..)]` — an open provider: first parameter `key: &Key`, returns
//!   [`Instance`] or `Vec<Instance>` (optionally in `Option` / `Result`) and is offered
//!   every key. `single` / `scoped` / `rooted` cache per requested key. Returning an instance of
//!   another type than requested fails with [`Error::TypeMismatch`].
//! - `#[maps]`, `#[maps(to = "format")]`, `#[maps(from = "format")]` — first parameter `&Src` is
//!   the source, the return value the target, or a `&mut Target` parameter is filled in place
//!   ([`Composer::map`], [`Composer::map_to`], [`Composer::map_from`], [`Composer::map_into`];
//!   formats: [`mod@maps`])
//! - `#[creates]`, `#[creates(key = "..", key = "..")]` — returns a new instance
//!   ([`Composer::create`], [`Composer::create_key`]); `key` may repeat on `#[provides]`,
//!   `#[creates]` and `#[policy]` (one binding per key)
//! - `#[validates(group = "..")]` — first parameter `&Src` is validated; take
//!   `it: &Validation` to record errors ([`mod@validates`], [`Composer::validate`])
//! - `#[policy(P, key = "..", group = "..")]` — a method for your own [`Policy`]; its shape must fit
//!   the policy's [`Variance`] (checked at compile time). Send with
//!   [`Composer::policy`].
//! - `#[constructor(single | scoped | rooted | lifestyle = L)]` — replaces the implicit `Default`
//!   constructor; `#[handler(..)]` takes the same lifestyles
//! - `#[init]` — run after construction; may take `&mut self` and dependencies
//! - `#[filter(F, required, order = N)]`, `#[skip_filters]`
//!
//! Binding constraints ([`mod@constraint`]) on any of these: `named = ".."`,
//! `meta(k = "v")`, `qualifier = Q`, `constraint = expr`; on `#[provides]` and
//! `#[constructor]` also `for_type = P` and `for_graph = P`.
//!
//! On parameters: `#[key("..")]`, `#[named("..")]`, `#[constraint(expr)]`, `#[strict]`,
//! `#[resolver(R)]`, `#[meta(expr)]`.
//! A `&T` parameter after the input receives the callback's attachment
//! ([`Callback::attach`]), such as `&Validation`.
//! Parameter types are any [`Dependency`]: `Arc<T>`, `Option<Arc<T>>`, `Vec<Arc<T>>`,
//! [`Lazy<T>`], [`Composer`].
//!
//! Return types: `()`, `T`, `Arc<T>`, `Vec<Arc<T>>` (many), `Option<_>` (`None` = not
//! handled), `Result<_, E>`, [`HandleResult`], and [`Effects<_>`](Effects): a result
//! plus [`Effect`]s (such as a [`Cascade`] of follow-up commands) applied after the
//! method succeeds. These nest, e.g. `Result<Option<Effects<Arc<T>>>, E>`.
//!
//! Return shapes are recognized from how the type is written, so a type alias such
//! as `type Response = Result<..>` is treated as a plain value: spell the wrapper out.

// Library code reports failures with `?` / pattern matching; `unwrap`/`expect` are for tests.
#![warn(clippy::unwrap_used, clippy::expect_used)]
#![warn(clippy::mod_module_files)]
#![warn(missing_debug_implementations)]

// Lets the crate use its own `#[handler]` macro (which emits `::miruken::..` paths).
extern crate self as miruken;

pub mod api;
mod batch;
mod binding;
mod bootstrap;
mod call;
mod callback;
mod composer;
#[cfg(feature = "config")]
pub mod config;
pub mod constraint;
mod context;
mod contextual;
mod dependency;
pub mod effect;
mod error;
mod feature;
pub mod filter;
mod graph;
mod instance;
mod key;
mod layer;
mod lifestyle;
#[cfg(feature = "logs")]
pub mod logs;
pub mod maps;
mod options;
mod policy;
pub mod rt;
#[cfg(feature = "security")]
pub mod security;
mod setup;
mod timespan;
mod upcast;
pub mod validates;
mod waits;

pub use batch::{Batcher, Deferred, Fulfill, Settled};
pub use binding::{Binding, BindingKind, Describe, HandlerDescriptor, Invocation, Lifestyle};
pub use bootstrap::{Bootstrap, BootstrapOptions, DynBootstrap};
pub use call::Callable;
pub use callback::{Callback, CallbackBuilder, Outcome};
pub use composer::{Composer, Handler, PolicyCall};
pub use constraint::Constraint;
pub use context::{Context, ContextObserver, ContextState, Disposable, EndReason, Subscription};
pub use contextual::{Contextual, ContextualBase, ContextualObserver};
pub use dependency::{DepSpec, Dependency, Lazy, Resolver};
pub use effect::{Cascade, Effect, EffectList, Effects};
pub use error::{Error, HandleResult};
pub use feature::{DynFeature, Feature};
pub use filter::{Filter, FilterOptions, FilterSet, FilterSpec, HandleContext, Next};
pub use graph::{Traversing, TraversingAxis};
pub use instance::Instance;
pub use key::Key;
pub use layer::{HandlerInstance, HandlerList, Interceptor, Proceed, Semantics};
pub use lifestyle::{Create, LifestyleProvider};
pub use options::{FromOptions, Options};
pub use policy::{Creates, Handles, Maps, Policy, PolicyRef, Provides, Variance};
pub use rt::{block_on, BoxFuture};
pub use setup::Setup;
pub use timespan::Timespan;
pub use upcast::{Implements, Upcast};

pub use miruken_macros::{
    creates, handler, handles, maps, policy, provides, validates, Implements, Options,
};

// Compile-time guarantees: these travel across `.await` points and threads.
const _: () = {
    const fn assert_send_sync<T: Send + Sync>() {}
    const fn assert_send<T: Send>() {}
    assert_send::<Setup>();
    assert_send_sync::<Composer>();
    assert_send_sync::<Context>();
    assert_send_sync::<Instance>();
    assert_send_sync::<Error>();
    assert_send_sync::<HandleResult>();
    assert_send_sync::<Key>();
    assert_send_sync::<Binding>();
    assert_send_sync::<HandlerDescriptor>();
    assert_send_sync::<FilterSet>();
    assert_send_sync::<FilterSpec>();
    assert_send_sync::<api::Message>();
};

#[doc(hidden)]
pub mod __private {
    #[cfg(feature = "discover")]
    pub use inventory;

    #[derive(Debug)]
    pub struct Registration {
        pub type_id: fn() -> std::any::TypeId,
        pub describe: fn() -> crate::HandlerDescriptor,
    }

    impl Registration {
        pub const fn new<T: crate::Describe>() -> Self {
            Registration {
                type_id: type_id_of::<T>,
                describe: T::describe,
            }
        }
    }

    /// The upcasts of a `#[derive(Implements)]` type, for `Setup::discover`.
    #[derive(Debug)]
    pub struct UpcastRegistration {
        pub upcasts: fn() -> Vec<crate::Upcast>,
    }

    impl UpcastRegistration {
        pub const fn new<T: crate::Implements>() -> Self {
            UpcastRegistration {
                upcasts: T::upcasts,
            }
        }
    }

    fn type_id_of<T: 'static>() -> std::any::TypeId {
        std::any::TypeId::of::<T>()
    }

    pub use crate::policy::check_shape;

    /// The binding key for a `#[policy(P)]` method. `check_shape` guarantees at compile
    /// time that the parts `P`'s variance uses are real; the others are ignored.
    pub fn policy_key<P: crate::Policy>(input: crate::Key, output: crate::Key) -> crate::Key {
        match P::VARIANCE {
            crate::Variance::Contravariant => input,
            crate::Variance::Covariant => output,
            crate::Variance::Bivariant => crate::Key::pair(input, output),
        }
    }

    /// Applies a handler's returned effects (generated code, after a handled result).
    pub async fn apply_effects(
        inv: crate::Invocation<'_>,
        effects: crate::effect::EffectList,
    ) -> Result<(), crate::Error> {
        crate::effect::apply(&inv.context(), &effects).await
    }

    /// Resolves two dependencies of a method together, or the first and, nested, the rest.
    pub async fn both<A, B>(
        first: impl std::future::Future<Output = Result<A, crate::Error>> + Unpin,
        second: impl std::future::Future<Output = Result<B, crate::Error>> + Unpin,
    ) -> Result<(A, B), crate::Error> {
        crate::rt::both(first, second).await
    }

    /// Boxes a generated binding body, fixing its output type.
    pub fn boxed<'a, F>(future: F) -> crate::BoxFuture<'a, Result<crate::Outcome, crate::Error>>
    where
        F: std::future::Future<Output = Result<crate::Outcome, crate::Error>> + Send + 'a,
    {
        Box::pin(future)
    }

    #[cfg(feature = "discover")]
    inventory::collect!(Registration);
    #[cfg(feature = "discover")]
    inventory::collect!(UpcastRegistration);
}

#[cfg(feature = "discover")]
#[doc(hidden)]
#[macro_export]
macro_rules! __register {
    ($ty:ty) => {
        $crate::__private::inventory::submit! {
            $crate::__private::Registration::new::<$ty>()
        }
    };
}

#[cfg(not(feature = "discover"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __register {
    ($ty:ty) => {};
}

#[cfg(feature = "discover")]
#[doc(hidden)]
#[macro_export]
macro_rules! __register_upcasts {
    ($ty:ty) => {
        $crate::__private::inventory::submit! {
            $crate::__private::UpcastRegistration::new::<$ty>()
        }
    };
}

#[cfg(not(feature = "discover"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __register_upcasts {
    ($ty:ty) => {};
}

#[cfg(not(feature = "openapi"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __message_schema {
    ($binding:expr, $request:ty $(, $response:ty)?) => {
        $binding
    };
}
