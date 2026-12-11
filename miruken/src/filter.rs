use std::fmt;
use std::future::Future;
use std::sync::Arc;

use crate::{Binding, BoxFuture, Callback, Composer, Error, Key, Outcome, PolicyRef};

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
    /// Lower runs first (outermost). Overridden by `order = N` on the attribute.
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

type Terminal<'a> = Box<dyn FnOnce() -> BoxFuture<'a, Result<Outcome, Error>> + Send + 'a>;

/// The rest of the pipeline. Consumed by [`pipe`](Next::pipe) or [`abort`](Next::abort),
/// so the handler runs at most once.
pub struct Next<'a> {
    pub(crate) filters: &'a [Arc<dyn DynFilter>],
    pub(crate) ctx: &'a HandleContext<'a>,
    pub(crate) terminal: Terminal<'a>,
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
                    terminal: self.terminal,
                },
            ),
            None => (self.terminal)(),
        }
    }

    /// Short-circuit: the binding is treated as not handled.
    #[allow(clippy::unnecessary_wraps)]
    pub fn abort(self) -> Result<Outcome, Error> {
        Ok(Outcome::NotHandled)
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
    Resolve(ResolveFilter),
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
            source: FilterSource::Resolve(resolve_filter::<F>),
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

    pub(crate) async fn create(
        &self,
        composer: &Composer,
    ) -> Result<(i32, Arc<dyn DynFilter>), Error> {
        let filter = match &self.source {
            FilterSource::Instance(f) => f.clone(),
            FilterSource::Resolve(resolve) => resolve(composer)
                .await?
                .ok_or_else(|| Error::unresolved(self.name, "filter is not provided"))?,
        };
        Ok((self.order.unwrap_or_else(|| filter.dyn_order()), filter))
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
