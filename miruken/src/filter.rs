//! Filters: middleware around the bindings a callback reaches (Go's `filter.go`).
//!
//! [`stage`] has the orders of the built-in filters, and a [`FilterSet`] lets a handler
//! add and remove its own filters at runtime.

use std::any::TypeId;
use std::fmt;
use std::future::Future;
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use crate::binding::Source;
use crate::{Binding, BoxFuture, Callback, Composer, Error, Invocation, Key, Outcome, PolicyRef};

/// The [orders](Filter::order) of the built-in filters (Go's `FilterStage` constants).
/// Lower runs first (outermost), so order your own filters relative to these:
/// `stage::VALIDATION + 1` runs just inside validation.
pub mod stage {
    /// The first stage.
    pub const FILTER: i32 = 0;
    /// `logs::Emit`. Routing (`api::Routes`) runs just before it.
    pub const LOGGING: i32 = 10;
    /// `security::Required`.
    pub const AUTHORIZATION: i32 = 30;
    /// [`validates::filter`](crate::validates::filter).
    pub const VALIDATION: i32 = 50;
}

/// Middleware wrapped around a binding invocation (Go's `miruken.Filter`).
///
/// Filters are themselves resolved through the composer, so they get constructor
/// injection like any other handler.
///
/// ```
/// use miruken::{block_on, handler, handles, Error, Filter, HandleContext, Next, Outcome, Setup};
///
/// #[derive(Default)]
/// struct LogFilter;
///
/// impl Filter for LogFilter {
///     async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
///         println!("before {}", ctx.binding().name());
///         let out = next.pipe().await;
///         println!("after");
///         out
///     }
/// }
///
/// #[handler]
/// impl LogFilter {}
///
/// struct Ping;
///
/// #[handles]
/// #[filter(LogFilter)]
/// fn ping(_ping: &Ping) -> &'static str {
///     "pong"
/// }
///
/// let ctx = Setup::new().handler::<ping>().handler::<LogFilter>().build();
/// let reply: &str = block_on(ctx.request(&Ping))?;
/// assert_eq!(reply, "pong");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub trait Filter: Send + Sync + 'static {
    /// Lower runs first (outermost); see [`stage`] for the built-in filters' orders.
    /// Overridden by `order = N` on the attribute.
    fn order(&self) -> i32 {
        i32::MAX / 2
    }

    /// Required filters run even on `skip_filters` bindings. Honored for
    /// [`FilterSpec::instance`]; use `.required()` / `required` otherwise.
    fn required(&self) -> bool {
        false
    }

    /// Runs around the rest of the pipeline: call [`next.pipe()`](Next::pipe) to
    /// continue, or return without calling it to short-circuit.
    fn next(
        &self,
        ctx: &HandleContext<'_>,
        next: Next<'_>,
    ) -> impl Future<Output = Result<Outcome, Error>> + Send;
}

/// The object-safe form of [`Filter`] the pipeline stores.
pub(crate) trait DynFilter: Send + Sync {
    fn dyn_order(&self) -> i32;

    fn dyn_next<'a>(
        &'a self,
        ctx: &'a HandleContext<'a>,
        next: Next<'a>,
    ) -> BoxFuture<'a, Result<Outcome, Error>>;
}

impl<F: Filter> DynFilter for F {
    fn dyn_order(&self) -> i32 {
        self.order()
    }

    fn dyn_next<'a>(
        &'a self,
        ctx: &'a HandleContext<'a>,
        next: Next<'a>,
    ) -> BoxFuture<'a, Result<Outcome, Error>> {
        Box::pin(self.next(ctx, next))
    }
}

/// What a filter, an effect or a handler method can see about the invocation it
/// belongs to (Go's `HandleContext`): the callback, the binding, the handler type,
/// the composer and whether the call is greedy.
///
/// Filters receive it in [`Filter::next`]. A `#[handler]` method or a constructor
/// receives it by declaring a `ctx: &HandleContext<'_>` parameter (anywhere after the
/// input, like a [`Composer`]):
///
/// ```
/// use miruken::{block_on, handles, HandleContext, Setup};
///
/// struct Ping;
///
/// #[handles]
/// fn ping(_ping: &Ping, ctx: &HandleContext<'_>) -> String {
///     format!("{} greedy={}", ctx.binding().name(), ctx.greedy())
/// }
///
/// let ctx = Setup::new().handler::<ping>().build();
/// let reply: String = block_on(ctx.request(&Ping))?;
/// assert_eq!(reply, "ping greedy=false");
/// # Ok::<(), miruken::Error>(())
/// ```
pub struct HandleContext<'a> {
    callback: &'a Callback<'a>,
    binding: &'a Binding,
    handler: &'static str,
    composer: &'a Composer,
    greedy: bool,
}

impl<'a> HandleContext<'a> {
    pub(crate) fn new(
        callback: &'a Callback<'a>,
        binding: &'a Binding,
        handler: &'static str,
        composer: &'a Composer,
        greedy: bool,
    ) -> Self {
        HandleContext {
            callback,
            binding,
            handler,
            composer,
            greedy,
        }
    }

    /// The callback being handled, read-only: its input, key, policy, `many`,
    /// `named` and groups.
    pub fn callback(&self) -> &'a Callback<'a> {
        self.callback
    }

    /// The key the callback asks for: the requested type for a provider (also for an
    /// open provider), the input's type for a command.
    pub fn key(&self) -> &'a Key {
        self.callback.key()
    }

    /// The callback's policy.
    pub fn policy(&self) -> PolicyRef {
        self.callback.policy()
    }

    /// The binding being invoked: its key, kind, lifestyle and
    /// [metadata](Binding::metadata).
    pub fn binding(&self) -> &'a Binding {
        self.binding
    }

    /// Type name of the handler owning the binding.
    pub fn handler(&self) -> &'static str {
        self.handler
    }

    /// The composer for further calls (the same one a `Composer` parameter gets).
    pub fn composer(&self) -> &'a Composer {
        self.composer
    }

    /// Whether the callback is offered to every handler (`command_all`, publish,
    /// `broadcast`).
    pub fn greedy(&self) -> bool {
        self.greedy
    }
}

/// The rest of the pipeline. Every method consumes it, so the handler runs at most once.
pub struct Next<'a> {
    pub(crate) filters: &'a [Arc<dyn DynFilter>],
    pub(crate) ctx: &'a HandleContext<'a>,
    pub(crate) source: &'a Source,
}

impl<'a> Next<'a> {
    /// Continue to the next filter, and eventually the handler method.
    pub fn pipe(self) -> BoxFuture<'a, Result<Outcome, Error>> {
        match self.filters.split_first() {
            Some((filter, rest)) => filter.dyn_next(
                self.ctx,
                Next {
                    filters: rest,
                    ctx: self.ctx,
                    source: self.source,
                },
            ),
            None => self
                .ctx
                .binding
                .call(Invocation::new(self.source, self.ctx)),
        }
    }

    /// Continue with `composer` in place of the current one (Go's `PipeComposer`): the
    /// remaining filters see it as [`HandleContext::composer`], and the handler method's
    /// dependencies and effects resolve through it. Filters already chosen for the call
    /// don't change.
    ///
    /// Derive it from [`ctx.composer()`](HandleContext::composer) to keep the call's
    /// context. Go's `Pipe(values...)` is `pipe_with(ctx.composer().with(value))`:
    ///
    /// ```
    /// use std::sync::Arc;
    /// use miruken::{block_on, handles, Error, Filter, FilterSpec, HandleContext, Next, Outcome, Setup};
    ///
    /// struct Tenant(&'static str);
    ///
    /// struct WithTenant;
    ///
    /// impl Filter for WithTenant {
    ///     async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
    ///         next.pipe_with(ctx.composer().with(Tenant("acme"))).await
    ///     }
    /// }
    ///
    /// struct WhoAmI;
    ///
    /// #[handles]
    /// #[filter(instance = WithTenant)]
    /// fn who_am_i(_cmd: &WhoAmI, tenant: Arc<Tenant>) -> &'static str {
    ///     tenant.0
    /// }
    ///
    /// let ctx = Setup::new().handler::<who_am_i>().build();
    /// let reply: &str = block_on(ctx.request(&WhoAmI))?;
    /// assert_eq!(reply, "acme");
    /// # Ok::<(), Error>(())
    /// ```
    pub fn pipe_with(self, composer: Composer) -> BoxFuture<'a, Result<Outcome, Error>> {
        Box::pin(async move {
            let ctx = HandleContext {
                callback: self.ctx.callback,
                binding: self.ctx.binding,
                handler: self.ctx.handler,
                composer: &composer,
                greedy: self.ctx.greedy,
            };
            Next {
                filters: self.filters,
                ctx: &ctx,
                source: self.source,
            }
            .pipe()
            .await
        })
    }

    /// Short-circuit: the binding is treated as not handled.
    #[allow(clippy::unnecessary_wraps)]
    pub fn abort(self) -> Result<Outcome, Error> {
        Ok(Outcome::NotHandled)
    }

    /// Short-circuit: the call fails with `error`. Wrap a foreign error with
    /// [`Error::failed`].
    pub fn fail(self, error: Error) -> Result<Outcome, Error> {
        Err(error)
    }
}

type ResolveFilter =
    for<'c> fn(&'c Composer) -> BoxFuture<'c, Result<Option<Arc<dyn DynFilter>>, Error>>;

fn resolve_filter<F: Filter>(
    composer: &Composer,
) -> BoxFuture<'_, Result<Option<Arc<dyn DynFilter>>, Error>> {
    Box::pin(async move {
        let filter = composer.resolve::<F>().await?;
        Ok(filter.map(|f| f as Arc<dyn DynFilter>))
    })
}

#[derive(Clone)]
enum FilterSource {
    /// A filter type and how to resolve it.
    Resolve(TypeId, ResolveFilter),
    Instance(Arc<dyn DynFilter>),
}

/// Declares a filter on a binding, a handler or globally.
#[derive(Clone)]
#[must_use]
pub struct FilterSpec {
    name: &'static str,
    source: FilterSource,
    required: bool,
    order: Option<i32>,
}

impl FilterSpec {
    /// A filter of type `F` resolved through the composer on each invocation.
    pub fn of<F: Filter>() -> Self {
        FilterSpec {
            name: std::any::type_name::<F>(),
            source: FilterSource::Resolve(TypeId::of::<F>(), resolve_filter::<F>),
            required: false,
            order: None,
        }
    }

    /// A fixed filter instance.
    pub fn instance<F: Filter>(filter: F) -> Self {
        FilterSpec {
            name: std::any::type_name::<F>(),
            required: filter.required(),
            source: FilterSource::Instance(Arc::new(filter)),
            order: None,
        }
    }

    /// Required filters still run when a binding has `skip_filters`.
    pub fn required(mut self) -> Self {
        self.required = true;
        self
    }

    pub fn order(mut self, order: i32) -> Self {
        self.order = Some(order);
        self
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn is_required(&self) -> bool {
        self.required
    }

    /// Whether both specs declare the same filter: the same type resolved through the
    /// composer, or the same instance (clones of one [`FilterSpec::instance`] share
    /// it). `required` and `order` don't count.
    pub fn is_same(&self, other: &FilterSpec) -> bool {
        match (&self.source, &other.source) {
            (FilterSource::Resolve(a, _), FilterSource::Resolve(b, _)) => a == b,
            // Compares addresses only: vtables of one type may differ.
            (FilterSource::Instance(a), FilterSource::Instance(b)) => {
                std::ptr::addr_eq(Arc::as_ptr(a), Arc::as_ptr(b))
            }
            _ => false,
        }
    }

    pub(crate) async fn create(
        &self,
        composer: &Composer,
    ) -> Result<(i32, Arc<dyn DynFilter>), Error> {
        let filter = match &self.source {
            FilterSource::Instance(f) => f.clone(),
            FilterSource::Resolve(_, resolve) => resolve(composer)
                .await?
                .ok_or_else(|| Error::unresolved(self.name, "filter is not provided"))?,
        };
        Ok((self.order.unwrap_or_else(|| filter.dyn_order()), filter))
    }
}

/// Filters a handler adds and removes at runtime (Go's `FilteredScope`).
///
/// A handler keeps one in a field and names it with `#[handler(filters_from = field)]`.
/// Each call then runs the filters the set holds when the call reaches the handler, on
/// every binding of that instance except its providers, as handler-level filters do.
/// Cloning shares the set, so a clone kept elsewhere controls the handler's filters.
///
/// The set belongs to the handler instance: make the handler `single` (or register it
/// with [`Setup::instance`](crate::Setup::instance)) for changes to last beyond one
/// resolution.
///
/// ```
/// use miruken::{block_on, handler, Error, Filter, FilterSet, FilterSpec, HandleContext, Next, Outcome, Setup};
///
/// struct Closed;
///
/// impl Filter for Closed {
///     async fn next(&self, _ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
///         next.fail(Error::Invalid("closed".into()))
///     }
/// }
///
/// struct Visit;
///
/// struct Shop {
///     filters: FilterSet,
/// }
///
/// #[handler(no_constructor, filters_from = filters)]
/// impl Shop {
///     #[handles]
///     fn visit(&self, _visit: &Visit) {}
/// }
///
/// let filters = FilterSet::new();
/// let ctx = Setup::new().instance(Shop { filters: filters.clone() }).build();
/// assert!(block_on(ctx.command(&Visit)).is_ok());
///
/// let closed = FilterSpec::instance(Closed);
/// filters.add(closed.clone());
/// assert!(block_on(ctx.command(&Visit)).is_err());
///
/// filters.remove(&closed);
/// assert!(block_on(ctx.command(&Visit)).is_ok());
/// ```
#[derive(Clone, Default)]
pub struct FilterSet(Arc<RwLock<Vec<FilterSpec>>>);

impl FilterSet {
    pub fn new() -> Self {
        Self::default()
    }

    fn read(&self) -> RwLockReadGuard<'_, Vec<FilterSpec>> {
        self.0.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, Vec<FilterSpec>> {
        self.0.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Adds a filter. Returns `false`, changing nothing, if the set already has
    /// [the same one](FilterSpec::is_same).
    pub fn add(&self, spec: FilterSpec) -> bool {
        let mut specs = self.write();
        if specs.iter().any(|s| s.is_same(&spec)) {
            return false;
        }
        specs.push(spec);
        true
    }

    /// Removes [the same filter](FilterSpec::is_same) as `spec`. Returns whether the
    /// set had it. Keep a clone of an instance's spec to remove it.
    pub fn remove(&self, spec: &FilterSpec) -> bool {
        let mut specs = self.write();
        let before = specs.len();
        specs.retain(|s| !s.is_same(spec));
        specs.len() < before
    }

    /// Removes every filter.
    pub fn clear(&self) {
        self.write().clear();
    }

    /// The filters now in the set, in the order they were added.
    pub fn specs(&self) -> Vec<FilterSpec> {
        self.read().clone()
    }
}

impl FromIterator<FilterSpec> for FilterSet {
    /// Collects the filters, skipping repeated ones like [`FilterSet::add`].
    fn from_iter<I: IntoIterator<Item = FilterSpec>>(specs: I) -> Self {
        let set = FilterSet::new();
        for spec in specs {
            set.add(spec);
        }
        set
    }
}

impl fmt::Debug for FilterSet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("FilterSet").field(&*self.read()).finish()
    }
}

/// Filter settings for the calls through a composer (Go's `FilterOptions`):
/// [`Composer::use_filters`], [`skip_filters`](Composer::skip_filters) and
/// [`enable_filters`](Composer::enable_filters) add them as [`Options`](crate::Options).
#[derive(Clone, Debug, Default, crate::Options)]
#[non_exhaustive]
pub struct FilterOptions {
    /// Filters added to every binding a call reaches, except for
    /// [`Provides`](crate::Provides), which never runs filters (Go's `Providers`).
    pub providers: Vec<FilterSpec>,
    /// `Some(true)` skips every filter that isn't required; `Some(false)` runs them
    /// even on `skip_filters` bindings; `None` leaves it to the binding (Go's
    /// `SkipFilters`).
    pub skip_filters: Option<bool>,
}

impl FilterOptions {
    /// Options adding `filters` (Go's `ProvideFilters`).
    pub fn providers(filters: impl IntoIterator<Item = FilterSpec>) -> Self {
        FilterOptions {
            providers: filters.into_iter().collect(),
            skip_filters: None,
        }
    }

    /// Options skipping (`true`) or running (`false`) filters that aren't required.
    pub fn skip(skip: bool) -> Self {
        FilterOptions {
            providers: Vec::new(),
            skip_filters: Some(skip),
        }
    }
}

impl Composer {
    /// A composer whose calls run `filters` on every binding they reach, after the
    /// binding's own (Go's `UseFilters` / `ProvideFilters`).
    #[must_use]
    pub fn use_filters(&self, filters: impl IntoIterator<Item = FilterSpec>) -> Composer {
        self.with_options(FilterOptions::providers(filters))
    }

    /// A composer whose calls skip every filter that isn't required (Go's
    /// `DisableFilters`).
    #[must_use]
    pub fn skip_filters(&self) -> Composer {
        self.with_options(FilterOptions::skip(true))
    }

    /// A composer whose calls run filters, even on `skip_filters` bindings, unless a
    /// later layer skips them (Go's `EnableFilters`).
    #[must_use]
    pub fn enable_filters(&self) -> Composer {
        self.with_options(FilterOptions::skip(false))
    }
}

impl fmt::Debug for HandleContext<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HandleContext")
            .field("callback", &self.callback)
            .field("binding", &self.binding.name())
            .field("handler", &self.handler)
            .field("greedy", &self.greedy)
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for Next<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Next")
            .field("filters_remaining", &self.filters.len())
            .finish_non_exhaustive()
    }
}

impl fmt::Debug for FilterSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FilterSpec")
            .field("name", &self.name)
            .field("required", &self.required)
            .field("order", &self.order)
            .finish_non_exhaustive()
    }
}
