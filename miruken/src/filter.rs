use std::sync::Arc;

use crate::{Binding, BoxFuture, Callback, Composer, Error, Outcome};

/// Middleware wrapped around a binding invocation (Go's `miruken.Filter`).
///
/// Filters are themselves resolved through the composer, so they get constructor
/// injection like any other handler.
///
/// ```ignore
/// impl Filter for LogFilter {
///     fn next<'a>(&'a self, ctx: &'a HandleContext<'a>, next: Next<'a>)
///         -> BoxFuture<'a, Result<Outcome, Error>> {
///         Box::pin(async move {
///             println!("before {}", ctx.binding.name());
///             let out = next.pipe().await;
///             println!("after");
///             out
///         })
///     }
/// }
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

    fn next<'a>(
        &'a self,
        ctx: &'a HandleContext<'a>,
        next: Next<'a>,
    ) -> BoxFuture<'a, Result<Outcome, Error>>;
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
    pub(crate) filters: &'a [Arc<dyn Filter>],
    pub(crate) ctx: &'a HandleContext<'a>,
    pub(crate) terminal: Terminal<'a>,
}

impl<'a> Next<'a> {
    /// Continue to the next filter, and eventually the handler method.
    pub fn pipe(self) -> BoxFuture<'a, Result<Outcome, Error>> {
        match self.filters.split_first() {
            Some((filter, rest)) => filter.next(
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
    pub fn abort(self) -> BoxFuture<'a, Result<Outcome, Error>> {
        Box::pin(std::future::ready(Ok(Outcome::NotHandled)))
    }
}

type ResolveFilter =
    for<'c> fn(&'c Composer) -> BoxFuture<'c, Result<Option<Arc<dyn Filter>>, Error>>;

fn resolve_filter<F: Filter>(
    composer: &Composer,
) -> BoxFuture<'_, Result<Option<Arc<dyn Filter>>, Error>> {
    Box::pin(async move {
        let filter = composer.resolve::<F>().await?;
        Ok(filter.map(|f| f as Arc<dyn Filter>))
    })
}

#[derive(Clone)]
enum FilterSource {
    Resolve(ResolveFilter),
    Instance(Arc<dyn Filter>),
}

/// Declares a filter on a binding, a handler or globally.
#[derive(Clone)]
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
    ) -> Result<(i32, Arc<dyn Filter>), Error> {
        let filter = match &self.source {
            FilterSource::Instance(f) => f.clone(),
            FilterSource::Resolve(resolve) => resolve(composer)
                .await?
                .ok_or_else(|| Error::unresolved(self.name, "filter is not provided"))?,
        };
        Ok((self.order.unwrap_or_else(|| filter.order()), filter))
    }
}
