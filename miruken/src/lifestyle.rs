//! Custom lifestyles (Go's `LifestyleProvider` and `LifestyleInit`).

use std::fmt;
use std::future::Future;

use crate::{BoxFuture, Error, HandleContext, Outcome};

/// A custom lifestyle: decides, for each resolution of a provider binding, whether to
/// reuse an instance or [`create`](Create::create) a new one (Go's
/// `LifestyleProvider`, a filter around the binding).
///
/// Select one with `#[handler(lifestyle = L)]`, `#[provides(lifestyle = L)]` or
/// `#[constructor(lifestyle = L)]` (`L: Default`), or [`Binding::custom_lifestyle`]
/// by hand. Each binding gets its own `L`, so it may keep its cache in `self`. The
/// built-in `single`, `scoped` and `rooted` lifestyles are not written on it.
///
/// [`get`](LifestyleProvider::get) runs for [`Provides`](crate::Provides) callbacks
/// after cycle detection, with the binding's [`HandleContext`] (its key, the callback,
/// the composer). Return the outcome to use: a cached one, or the one `create`
/// produced (only handled outcomes are worth caching). Captive checks don't know how
/// long a custom lifestyle keeps its instances, so they treat it as transient.
///
/// ```
/// use std::collections::HashMap;
/// use std::sync::{Arc, Mutex};
/// use std::thread::{self, ThreadId};
/// use miruken::{block_on, handler, Create, Error, HandleContext, LifestyleProvider, Outcome, Setup};
///
/// /// One instance per thread.
/// #[derive(Default)]
/// struct PerThread(Mutex<HashMap<ThreadId, Outcome>>);
///
/// impl LifestyleProvider for PerThread {
///     async fn get(&self, _ctx: &HandleContext<'_>, create: Create<'_>) -> Result<Outcome, Error> {
///         let id = thread::current().id();
///         if let Some(outcome) = self.0.lock().unwrap().get(&id) {
///             return Ok(outcome.clone());
///         }
///         let outcome = create.create().await?;
///         if outcome.is_handled() {
///             self.0.lock().unwrap().insert(id, outcome.clone());
///         }
///         Ok(outcome)
///     }
/// }
///
/// #[derive(Default)]
/// struct Buffer;
///
/// #[handler(lifestyle = PerThread)]
/// impl Buffer {}
///
/// let ctx = Setup::new().handler::<Buffer>().build();
/// let a = block_on(ctx.require::<Buffer>())?;
/// let b = block_on(ctx.require::<Buffer>())?;
/// assert!(Arc::ptr_eq(&a, &b));
/// let other = ctx.clone();
/// let c = thread::spawn(move || block_on(other.require::<Buffer>())).join().unwrap()?;
/// assert!(!Arc::ptr_eq(&a, &c));
/// # Ok::<(), Error>(())
/// ```
///
/// [`Binding::custom_lifestyle`]: crate::Binding::custom_lifestyle
pub trait LifestyleProvider: Send + Sync + 'static {
    /// The outcome of one resolution through the binding: reuse an instance, or
    /// call [`create.create()`](Create::create) to build one (running the binding's
    /// filters and method).
    fn get(
        &self,
        ctx: &HandleContext<'_>,
        create: Create<'_>,
    ) -> impl Future<Output = Result<Outcome, Error>> + Send;
}

/// The object-safe form of [`LifestyleProvider`] a binding stores.
pub(crate) trait DynLifestyle: Send + Sync {
    fn dyn_get<'a>(
        &'a self,
        ctx: &'a HandleContext<'a>,
        create: Create<'a>,
    ) -> BoxFuture<'a, Result<Outcome, Error>>;

    fn type_name(&self) -> &'static str;
}

impl<L: LifestyleProvider> DynLifestyle for L {
    fn dyn_get<'a>(
        &'a self,
        ctx: &'a HandleContext<'a>,
        create: Create<'a>,
    ) -> BoxFuture<'a, Result<Outcome, Error>> {
        Box::pin(self.get(ctx, create))
    }

    fn type_name(&self) -> &'static str {
        std::any::type_name::<L>()
    }
}

/// Builds the instance for a [`LifestyleProvider`]: the rest of the binding's
/// pipeline (its filters and method). Nothing runs unless it is awaited.
#[must_use = "nothing is created unless `create()` is awaited"]
pub struct Create<'a> {
    run: BoxFuture<'a, Result<Outcome, Error>>,
}

impl<'a> Create<'a> {
    pub(crate) fn new(run: BoxFuture<'a, Result<Outcome, Error>>) -> Self {
        Create { run }
    }

    /// Creates the instance: runs the binding's filters and method once.
    pub async fn create(self) -> Result<Outcome, Error> {
        self.run.await
    }
}

impl fmt::Debug for Create<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Create").finish_non_exhaustive()
    }
}
