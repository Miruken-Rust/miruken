use std::fmt;
use std::future::Future;
use std::sync::Arc;

use crate::{Binding, BoxFuture, Callback, Composer, Error, Outcome};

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
///         println!("before {}", ctx.binding.name());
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

/// What a filter can see about the invocation it wraps.
pub struct HandleContext<'a> {
    pub callback: &'a Callback<'a>,
    pub binding: &'a Binding,
    /// Type name of the handler owning the binding.
    pub handler: &'static str,
    pub composer: &'a Composer,
    /// Whether the callback is offered to every handler (`command_all`, publish).
    pub greedy: bool,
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
