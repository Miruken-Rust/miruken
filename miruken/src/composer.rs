use std::any::{type_name, Any};
use std::borrow::Cow;
use std::fmt;
use std::future::Future;
use std::sync::{Arc, OnceLock};

use futures::FutureExt;

use crate::api::stash::{Lookup, StashFrame};
use crate::batch::BatchState;
use crate::callback::{offer_each, Target};
use crate::constraint::Constraint;
use crate::context::Scope;
use crate::layer::{self, Layer, LayerNode};
use crate::maps::{Direction, Format, IntoFormat};
use crate::rt::{overlap, InstanceCell};
use crate::upcast::Upcasts;
use crate::waits::{BuildGuard, Building};
use std::marker::PhantomData;
use std::ops::ControlFlow;

use crate::{
    BoxFuture, Callback, Creates, Describe, Error, FilterSpec, HandleResult, HandlerInstance,
    HandlerList, Instance, Interceptor, Key, Lifestyle, Maps, Policy, PolicyRef, Provides,
    Semantics, Traversing, TraversingAxis, Variance,
};

/// Anything that can accept callbacks. Implement it directly for a hand-written
/// handler (Go's `Handle(callback, greedy, composer)` method).
///
/// In a greedy call each handler gets its own copy of the callback: the results it finds
/// there are its own, not those of the handlers before it.
///
/// Register one with [`Setup::raw`](crate::Setup::raw).
///
/// ```
/// use miruken::{block_on, Callback, Composer, HandleResult, Handler, Instance, Setup};
///
/// struct Ping;
///
/// struct Echo;
///
/// impl Handler for Echo {
///     async fn handle(&self, cb: &mut Callback<'_>, _greedy: bool, _composer: &Composer) -> HandleResult {
///         if cb.input::<Ping>().is_some() {
///             cb.respond(Instance::new("pong"));
///             HandleResult::HANDLED
///         } else {
///             HandleResult::NOT_HANDLED
///         }
///     }
/// }
///
/// let ctx = Setup::new().raw(Echo).build();
/// let reply: &str = block_on(ctx.request(&Ping))?;
/// assert_eq!(reply, "pong");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub trait Handler: Send + Sync + 'static {
    fn handle(
        &self,
        cb: &mut Callback<'_>,
        greedy: bool,
        composer: &Composer,
    ) -> impl Future<Output = HandleResult> + Send;
}

/// The object-safe form of [`Handler`] a composer holds.
pub(crate) trait DynHandler: Send + Sync {
    fn dyn_handle<'a>(
        &'a self,
        cb: &'a mut Callback<'_>,
        greedy: bool,
        composer: &'a Composer,
    ) -> BoxFuture<'a, HandleResult>;
}

impl<H: Handler> DynHandler for H {
    fn dyn_handle<'a>(
        &'a self,
        cb: &'a mut Callback<'_>,
        greedy: bool,
        composer: &'a Composer,
    ) -> BoxFuture<'a, HandleResult> {
        Box::pin(self.handle(cb, greedy, composer))
    }
}

pub(crate) enum Reentry {
    None,
    /// A genuine dependency cycle.
    Cycle,
    /// The loop passes through an open provider that was only being tried: the
    /// probe simply does not apply.
    Speculative,
}

/// What a frame's binding resolves (Go's `LogicalOutputType`), for
/// [`For`](crate::constraint::For).
pub(crate) struct FrameOwner {
    pub(crate) key: Key,
    /// The traits the handler declares with `implements`.
    pub(crate) implements: Arc<[Key]>,
}

/// Where [`Composer::handle_context`] offers a callback, in order.
enum Place {
    /// The batchers that are also handlers.
    Batch,
    /// The contexts on the axis: their stored values and added handlers.
    Contexts,
    /// The registered handlers.
    Registry,
}

struct Frame {
    key: Key,
    lifestyle: Lifestyle,
    owner: Option<FrameOwner>,
    /// Set when the frame belongs to an open provider (`#[provides(any)]`): the
    /// binding's address. Open providers are offered every key speculatively, so
    /// their frames do not count as cycles for other bindings.
    open: Option<usize>,
    /// Set once the frame's binding builds its cached instance, holding the cell's lock.
    building: OnceLock<Arc<Building>>,
    parent: Option<Arc<Frame>>,
}

/// The entry point for sending callbacks. Cheap to clone; handlers receive one for
/// nested calls. It also tracks the in-flight resolution chain for cycle detection,
/// which travels with the composer across `.await` points (no thread-locals).
///
/// Every operation is async; from synchronous code use [`block_on`](crate::block_on).
#[derive(Clone)]
pub struct Composer {
    handler: Arc<dyn DynHandler>,
    scope: Arc<Scope>,
    stack: Option<Arc<Frame>>,
    batch: Option<Arc<BatchState>>,
    stash: Option<Arc<StashFrame>>,
    /// The registry's global filters ([`Setup::filter`](crate::Setup::filter)), also
    /// applied to batch handlers and handlers added to a context.
    filters: Arc<[FilterSpec]>,
    /// Per-call layers ([`with`](Composer::with), [`broadcast`](Composer::broadcast),
    /// ..), the most recently added first.
    layers: Option<Arc<LayerNode>>,
    /// The layers this composer inherited from the call that handed it to a handler
    /// (Go's `Composition`): semantics and non-reentrant interceptors skip them.
    boundary: Option<Arc<LayerNode>>,
    /// Declared assignability ([`Upcast`](crate::Upcast)) from the `Setup`.
    upcasts: Arc<Upcasts>,
    /// The captive holder (a `single` or `rooted` being built) of the resolution
    /// that created a detached composer for a [`Lazy`](crate::Lazy), which still
    /// holds what it resolves.
    holder: Option<Arc<Holder>>,
}

/// A `single` or `rooted` binding being resolved: what it resolves may not capture
/// shorter-lived instances or values.
pub(crate) struct Holder {
    pub(crate) key: Key,
    pub(crate) lifestyle: Lifestyle,
}

impl Composer {
    /// A composer over `handler` with its own root scope.
    pub fn new(handler: impl Handler) -> Self {
        Composer {
            handler: Arc::new(handler),
            scope: Scope::new_root(),
            stack: None,
            batch: None,
            stash: None,
            filters: Arc::from([]),
            layers: None,
            boundary: None,
            upcasts: Arc::default(),
            holder: None,
        }
    }

    /// This composer with the `Setup`'s declared upcasts.
    pub(crate) fn with_upcasts(self, upcasts: Arc<Upcasts>) -> Composer {
        Composer { upcasts, ..self }
    }

    pub(crate) fn upcasts(&self) -> &Upcasts {
        &self.upcasts
    }

    /// This composer with the registry's global filters.
    pub(crate) fn with_filters(self, filters: Arc<[FilterSpec]>) -> Composer {
        Composer { filters, ..self }
    }

    /// Offers `cb` to this composer's layers, then its context and the registered
    /// handlers (Go's `Handler.Handle`). Greedy offers it to every handler.
    ///
    /// This is the low-level entry point every typed method (`command`, `request`,
    /// `resolve`, `map`, ..) is built on: build any [`Callback`] (see
    /// [`Callback::builder`]), offer it here, then read the
    /// [`HandleResult`] (handled, stop, error) and the callback's
    /// [`results`](Callback::results). Unlike the typed methods it doesn't turn "not
    /// handled" into an error.
    pub async fn handle(&self, cb: &mut Callback<'_>, greedy: bool) -> HandleResult {
        if self.scope.is_ended() {
            return HandleResult::NOT_HANDLED.with_error(Error::ContextEnded {
                callback: format!("{cb:?}"),
            });
        }
        if self.layers.is_none() {
            return self
                .handle_context(cb, greedy, TraversingAxis::default())
                .await;
        }
        let semantics = layer::semantics(self.layers.as_ref(), self.boundary.as_ref());
        let axis = layer::axis(self.layers.as_ref(), self.boundary.as_ref());
        for constraint in layer::constraints(self.layers.as_ref(), self.boundary.as_ref()) {
            cb.push_constraint(constraint);
        }
        if semantics.is_best_effort() {
            cb.set_best_effort();
        }
        let greedy = semantics.broadcast.unwrap_or(greedy);
        // Handlers get a composer whose layers all count as inherited.
        let composed = self.inherited();
        let result = layer::walk(
            &composed,
            self.layers.as_ref(),
            self.boundary.as_ref(),
            true,
            axis,
            cb,
            greedy,
        )
        .await;
        if semantics.is_best_effort() {
            layer::best_effort(result)
        } else {
            result
        }
    }

    /// This composer as handlers receive it: its layers count as inherited, so
    /// semantics, constraints and non-reentrant interceptors don't apply to calls
    /// made through it (Go's `Composition`).
    pub(crate) fn inherited(&self) -> Composer {
        Composer {
            boundary: self.layers.clone(),
            ..self.clone()
        }
    }

    /// `Error::Captive` if a `single` or `rooted` instance is being resolved: a value
    /// from a layer or the stash (or provided by a handler in a layer) can't go into
    /// it.
    pub(crate) fn captive_stored(&self, cb: &Callback<'_>) -> Option<HandleResult> {
        self.captive_in(cb, None)
    }

    /// `Error::Captive` for a value stored in (or provided by a handler added to)
    /// `scope`, or, with `None`, a per-call value: a `single` can hold none of them,
    /// a `rooted` instance only those of the root context, which lives as long as
    /// it does.
    pub(crate) fn captive_in(
        &self,
        cb: &Callback<'_>,
        scope: Option<&Scope>,
    ) -> Option<HandleResult> {
        let (holder, lifestyle) = self.captive_holder()?;
        let rooted = lifestyle == Lifestyle::Rooted;
        if rooted && scope.is_some_and(Scope::is_root) {
            return None;
        }
        Some(HandleResult::NOT_HANDLED.with_error(Error::Captive {
            dependency: cb.key().to_string(),
            single: holder.to_string(),
            stored: true,
            rooted,
        }))
    }

    /// The part of [`handle`](Self::handle) below the layers: batch handlers, the
    /// stash, the contexts on `axis` and the registry.
    pub(crate) async fn handle_context(
        &self,
        cb: &mut Callback<'_>,
        greedy: bool,
        axis: TraversingAxis,
    ) -> HandleResult {
        let mut result = HandleResult::NOT_HANDLED;
        let provides = cb.policy().is::<Provides>();
        // Whether to offer the values stored in contexts.
        let mut stored = provides;
        if provides {
            match StashFrame::lookup(self.stash.as_deref(), cb.key()) {
                // A stash value (Composer::stash) wins; a hidden one also hides the
                // stored values.
                Lookup::Found(instance) if cb.constraints().is_empty() => {
                    stored = false;
                    result = HandleResult::from(cb.receive(crate::Outcome::Value(instance)));
                    if result.is_handled() {
                        if let Some(captive) = self.captive_stored(cb) {
                            return captive;
                        }
                        if !greedy {
                            return result;
                        }
                    }
                }
                Lookup::Hidden => stored = false,
                _ => {}
            }
        }
        // Batchers that are also handlers see callbacks first (Go's `batchHandler.Handle`).
        let batch = match &self.batch {
            Some(batch) if !provides => batch.handlers(),
            _ => Vec::new(),
        };
        let places = [
            (!batch.is_empty()).then_some(Place::Batch),
            Some(Place::Contexts),
            Some(Place::Registry),
        ];
        let mut places = places.into_iter().flatten();
        let batch = batch.as_slice();
        // Stored values don't wait. Without added handlers, only the registry might.
        let forks = greedy
            && (!batch.is_empty()
                || axis != TraversingAxis::SelfOrAncestor
                || self.scope.has_handlers());
        result.or(offer_each!(
            cb,
            greedy: greedy,
            forks: forks,
            next: |_| places.next(),
            offer: |place, cb| match place {
                Place::Batch => self.dispatch_instances(batch, cb, greedy).await,
                Place::Contexts => self.handle_contexts(cb, greedy, axis, stored).await,
                Place::Registry => self.handler.dyn_handle(cb, greedy, self).await,
            },
        ))
    }

    /// Values stored in (if `stored`) and handlers added to the contexts on `axis` (Go's
    /// `Context.HandleAxis`). The default, self or ancestors, offers every stored value
    /// before any added handler.
    async fn handle_contexts(
        &self,
        cb: &mut Callback<'_>,
        greedy: bool,
        axis: TraversingAxis,
        stored: bool,
    ) -> HandleResult {
        let provides = cb.policy().is::<Provides>();
        let scopes = match self.axis_scopes(axis) {
            Ok(scopes) => scopes,
            Err(e) => return HandleResult::NOT_HANDLED.with_error(e),
        };
        // Under a `rooted` holder, where a value comes from matters: only the root's
        // own values may go into it.
        let rooted_holder =
            provides && matches!(self.captive_holder(), Some((_, Lifestyle::Rooted)));
        let result = match scopes {
            None if rooted_holder => self.handle_ancestors_checked(cb, greedy, stored).await,
            None => self.handle_ancestors(cb, greedy, stored).await,
            Some(scopes) => {
                let forks = greedy && scopes.len() > 1;
                let mut scopes = scopes.iter();
                offer_each!(
                    cb,
                    greedy: greedy,
                    forks: forks,
                    next: |_| scopes.next(),
                    offer: |scope, cb| {
                        let own = self.handle_scope(scope, cb, greedy, stored).await;
                        self.checked(own, rooted_holder, cb, scope)
                    },
                )
            }
        };
        if !rooted_holder {
            if let Some(captive) = result
                .is_handled()
                .then(|| self.captive(cb, provides))
                .flatten()
            {
                return captive;
            }
        }
        result
    }

    /// `result`, or, under a `rooted` holder, `Error::Captive` if `scope` answered and
    /// isn't the root.
    fn checked(
        &self,
        result: HandleResult,
        rooted_holder: bool,
        cb: &Callback<'_>,
        scope: &Scope,
    ) -> HandleResult {
        if rooted_holder && result.is_handled() {
            if let Some(captive) = self.captive_in(cb, Some(scope)) {
                return captive;
            }
        }
        result
    }

    /// `Error::Captive` for a provided value that came from a context.
    fn captive(&self, cb: &Callback<'_>, provides: bool) -> Option<HandleResult> {
        if provides {
            self.captive_stored(cb)
        } else {
            None
        }
    }

    /// The scopes on `axis`, in order; `None` for the default axis (self or
    /// ancestors), which keeps its own order.
    fn axis_scopes(&self, axis: TraversingAxis) -> Result<Option<Vec<Arc<Scope>>>, Error> {
        if axis == TraversingAxis::SelfOrAncestor {
            return Ok(None);
        }
        let mut scopes = Vec::new();
        crate::Context::from_composer(self.clone()).traverse(axis, |ctx| {
            scopes.push(ctx.composer().scope().clone());
            ControlFlow::Continue(())
        })?;
        Ok(Some(scopes))
    }

    /// Values stored in this context and its ancestors, then the handlers added to
    /// them, nearest first.
    async fn handle_ancestors(
        &self,
        cb: &mut Callback<'_>,
        greedy: bool,
        stored: bool,
    ) -> HandleResult {
        let mut result = HandleResult::NOT_HANDLED;
        if stored {
            result = self.scope.provide_stored(cb, greedy, &self.upcasts);
            if result.is_handled() && !greedy {
                return result;
            }
        }
        // Handlers added to this context or an ancestor (Go's `context.AddHandlers`).
        let added = self.scope.handlers();
        if !added.is_empty() {
            result = result.or(self.dispatch_instances(&added, cb, greedy).await);
        }
        result
    }

    /// Like [`handle_ancestors`](Self::handle_ancestors) under a `rooted` holder: a
    /// value from any context but the root is captive.
    async fn handle_ancestors_checked(
        &self,
        cb: &mut Callback<'_>,
        greedy: bool,
        stored: bool,
    ) -> HandleResult {
        let chain = self.scope.chain();
        let mut result = HandleResult::NOT_HANDLED;
        if stored {
            for scope in &chain {
                if result.is_handled() && !greedy {
                    return result;
                }
                let own = scope.provide_own(cb, greedy, &self.upcasts);
                if own.is_handled() {
                    if let Some(captive) = self.captive_in(cb, Some(scope)) {
                        return captive;
                    }
                }
                result = result.or(own);
            }
            if result.is_handled() && !greedy {
                return result;
            }
        }
        let mut added = chain
            .iter()
            .map(|scope| (scope, scope.own_handlers()))
            .filter(|(_, added)| !added.is_empty());
        result.or(offer_each!(
            cb,
            greedy: greedy,
            forks: greedy,
            next: |_| added.next(),
            offer: |(scope, added), cb| {
                let own = self.dispatch_instances(&added, cb, greedy).await;
                self.checked(own, true, cb, scope)
            },
        ))
    }

    /// Values stored in `scope` alone, then the handlers added to it.
    async fn handle_scope(
        &self,
        scope: &Scope,
        cb: &mut Callback<'_>,
        greedy: bool,
        stored: bool,
    ) -> HandleResult {
        let mut result = HandleResult::NOT_HANDLED;
        if stored {
            result = scope.provide_own(cb, greedy, &self.upcasts);
            if result.is_handled() && !greedy {
                return result;
            }
        }
        let added = scope.own_handlers();
        if !added.is_empty() {
            result = result.or(self.dispatch_instances(&added, cb, greedy).await);
        }
        result
    }

    /// Offers `cb` to handler instances in order, like the registry does.
    pub(crate) async fn dispatch_instances(
        &self,
        handlers: &[HandlerInstance],
        cb: &mut Callback<'_>,
        greedy: bool,
    ) -> HandleResult {
        let forks = greedy && handlers.len() > 1;
        let mut handlers = handlers.iter();
        offer_each!(
            cb,
            greedy: greedy,
            forks: forks,
            next: |_| handlers.next(),
            offer: |handler, cb| handler.handle(cb, greedy, self, &self.filters).await,
        )
    }

    pub(crate) fn with_layer(&self, layer: Layer) -> Composer {
        Composer {
            layers: Some(LayerNode::push(self.layers.clone(), layer)),
            ..self.clone()
        }
    }

    pub(crate) fn layers(&self) -> Option<&Arc<LayerNode>> {
        self.layers.as_ref()
    }

    /// A composer whose calls can resolve `value` as a `T` (Go's `With(value)`), ahead
    /// of values stored in the context. Like a stored value, it can't be injected into
    /// a `single` ([`Error::Captive`]).
    #[must_use]
    pub fn with<T: Send + Sync + 'static>(&self, value: T) -> Composer {
        self.with_shared(Arc::new(value))
    }

    /// Like [`with`](Self::with) for a value already in an `Arc`; `T` may be a trait
    /// object.
    #[must_use]
    pub fn with_shared<T: ?Sized + Send + Sync + 'static>(&self, value: Arc<T>) -> Composer {
        self.with_layer(Layer::Value(Key::of::<T>(), Instance::of(value)))
    }

    /// A composer whose calls are offered to `handler` first (Go's `AddHandlers`):
    /// before handlers added by earlier layers, the context and the registered
    /// handlers. Values it provides can't be injected into a `single`.
    #[must_use]
    pub fn with_handler<T: Describe>(&self, handler: T) -> Composer {
        self.with_handlers([HandlerInstance::new(handler)])
    }

    /// Like [`with_handler`](Self::with_handler) for several handlers, tried in order.
    #[must_use]
    pub fn with_handlers(&self, handlers: impl IntoIterator<Item = HandlerInstance>) -> Composer {
        self.with_layer(Layer::Handlers(handlers.into_iter().collect()))
    }

    /// Like [`with_handlers`](Self::with_handlers) for a [`HandlerList`] that can
    /// change between calls (Go's `MutableHandlers` as a builder).
    #[must_use]
    pub fn with_handler_list(&self, list: HandlerList) -> Composer {
        self.with_layer(Layer::List(list))
    }

    /// A composer whose calls go to the contexts on `axis` (Go's `Axis(..)`): the
    /// values stored in and the handlers added to each of them, in the axis's order,
    /// then the registered handlers once. The default is
    /// [`SelfOrAncestor`](TraversingAxis::SelfOrAncestor). Like semantics, the axis
    /// applies to the calls made through this composer, not to the nested calls its
    /// handlers make.
    ///
    /// ```
    /// use miruken::{block_on, Setup, TraversingAxis};
    ///
    /// let root = Setup::new().build();
    /// let child = root.child();
    /// child.store(42_i32);
    /// assert!(block_on(root.resolve::<i32>())?.is_none());
    /// let found = block_on(root.axis(TraversingAxis::Descendant).resolve::<i32>())?;
    /// assert_eq!(found.as_deref(), Some(&42));
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    #[must_use]
    pub fn axis(&self, axis: TraversingAxis) -> Composer {
        self.with_layer(Layer::Axis(axis))
    }

    /// A composer whose calls require `constraint` (Go's `WithConstraints` on a
    /// call): only bindings declaring a constraint that satisfies it answer. Like
    /// semantics, it applies to the calls made through this composer, not to the
    /// nested calls their handlers make. See [`mod@crate::constraint`].
    #[must_use]
    pub fn with_constraint(&self, constraint: impl Constraint) -> Composer {
        self.with_layer(Layer::Constraint(Arc::new(constraint)))
    }

    /// A composer whose calls go to every handler, like
    /// [`command_all`](Self::command_all) (Go's `Broadcast`). Nested calls made by
    /// the handlers are not affected.
    #[must_use]
    pub fn broadcast(&self) -> Composer {
        self.call_with(Semantics::BROADCAST)
    }

    /// A composer whose calls succeed when nothing handles them (Go's `BestEffort`).
    /// A command then returns `Ok`; a request still fails, with
    /// [`Error::NoResponse`], as it has no value to return: use
    /// [`request_optional`](Self::request_optional) for one. Other failures are kept.
    ///
    /// A handler that fails because nothing handled a message it sent in turn, a
    /// cascaded command included, is skipped, and the call goes on to the next one.
    #[must_use]
    pub fn best_effort(&self) -> Composer {
        self.call_with(Semantics::BEST_EFFORT)
    }

    /// [`broadcast`](Self::broadcast) and [`best_effort`](Self::best_effort) (Go's
    /// `Notify`), as [`publish`](Self::publish) uses.
    #[must_use]
    pub fn notify(&self) -> Composer {
        self.call_with(Semantics::NOTIFY)
    }

    /// A composer with these call semantics (Go's `CallWith`). A setting left `None`
    /// comes from an earlier layer; the most recently added layer's setting wins.
    #[must_use]
    pub fn call_with(&self, semantics: Semantics) -> Composer {
        self.with_layer(Layer::Semantics(semantics))
    }

    /// The semantics this composer's calls use (Go's `GetSemantics`).
    pub fn semantics(&self) -> Semantics {
        layer::semantics(self.layers.as_ref(), self.boundary.as_ref())
    }

    /// A composer whose calls go through `interceptor` first (Go's `FilterFunc` used as
    /// a builder). Nested calls made while handling them skip it.
    #[must_use]
    pub fn intercept(&self, interceptor: impl Interceptor) -> Composer {
        self.with_layer(Layer::Intercept(Arc::new(interceptor), false))
    }

    /// Like [`intercept`](Self::intercept), but nested calls go through
    /// `interceptor` again (Go's `Reentrant`).
    #[must_use]
    pub fn reentrant(&self, interceptor: impl Interceptor) -> Composer {
        self.with_layer(Layer::Intercept(Arc::new(interceptor), true))
    }

    /// Sends a command to the first handler that accepts it.
    pub async fn command<C: Any + Send + Sync>(&self, cmd: &C) -> Result<(), Error> {
        self.dispatch_callback(Callback::handles(cmd), false)
            .await
            .map(|_| ())
    }

    /// Sends a command to every handler that accepts it.
    ///
    /// Handlers start in order. One that waits lets the next start, so those that wait
    /// overlap, on the current task. One that stops or fails without waiting keeps those
    /// after it from starting; those already started finish.
    pub async fn command_all<C: Any + Send + Sync>(&self, cmd: &C) -> Result<(), Error> {
        self.dispatch_callback(Callback::handles(cmd), true)
            .await
            .map(|_| ())
    }

    /// Sends a request and returns the first handler's response.
    pub async fn request<R: Send + Sync + 'static>(
        &self,
        req: &(impl Any + Send + Sync),
    ) -> Result<R, Error> {
        take(
            self.dispatch_callback(Callback::handles(req), false)
                .await?,
        )
    }

    /// Sends a request that may go without an answer (Go's `BestEffort` request, which
    /// returns a zero value then). `None` when nothing handles it, or when a handler
    /// accepts it without a value.
    ///
    /// It is sent with [`best_effort`](Self::best_effort) semantics, so a handler that fails
    /// because nothing handled a message it sent in turn is skipped. Other failures, and an
    /// answer that isn't an `R`, are errors.
    ///
    /// ```
    /// use miruken::{block_on, handles, Setup};
    ///
    /// struct Discount(u32);
    ///
    /// #[handles]
    /// fn discount(d: &Discount) -> Option<u32> {
    ///     (d.0 > 100).then_some(d.0 / 10)
    /// }
    ///
    /// let ctx = Setup::new().handler::<discount>().build();
    /// assert_eq!(block_on(ctx.request_optional::<u32>(&Discount(200)))?, Some(20));
    /// assert_eq!(block_on(ctx.request_optional::<u32>(&Discount(50)))?, None);
    /// # Ok::<(), miruken::Error>(())
    /// ```
    pub async fn request_optional<R: Send + Sync + 'static>(
        &self,
        req: &(impl Any + Send + Sync),
    ) -> Result<Option<R>, Error> {
        take_optional(
            self.best_effort()
                .dispatch_callback(Callback::handles(req), false)
                .await?,
        )
    }

    /// Sends a request to every handler and returns every response, in the order
    /// handlers answered (Go's `handles.RequestAll[R]` / `ExecuteAll`). Fails with
    /// [`Error::NotHandled`] when no handler accepts it, as Go does; handlers that
    /// accept it without a value (a command method) contribute nothing.
    pub async fn request_all<R: Send + Sync + 'static>(
        &self,
        req: &(impl Any + Send + Sync),
    ) -> Result<Vec<R>, Error> {
        take_all(
            self.dispatch_callback(Callback::handles(req).many(), true)
                .await?,
        )
    }

    /// Sends callbacks under policy `P` (built-in or your own).
    pub fn policy<P: Policy>(&self) -> PolicyCall<'_, P> {
        PolicyCall {
            composer: self,
            _policy: PhantomData,
        }
    }

    /// Maps `source` to an `R` (Go's `maps.Out[R]`), via `#[maps]` methods without a
    /// format.
    pub async fn map<R: Send + Sync + 'static>(
        &self,
        source: &(impl Any + Send + Sync),
    ) -> Result<R, Error> {
        self.policy::<Maps>().request(source).await
    }

    /// Maps `source` to an `R` in a format, via `#[maps(to = "format")]` methods (Go's
    /// `maps.Out[R](handler, source, maps.To("format"))`). The format is a string
    /// such as `"application/json"` or a [`Format`](crate::maps::Format) with params;
    /// see [`mod@crate::maps`] for the rules. An invalid format string fails with
    /// [`Error::InvalidFormat`].
    pub async fn map_to<R: Send + Sync + 'static>(
        &self,
        source: &(impl Any + Send + Sync),
        format: impl IntoFormat,
    ) -> Result<R, Error> {
        let format = format.into_format(Direction::To)?;
        self.map_with(source, Some(format)).await
    }

    /// Maps `source`, which is in a format, to an `R`, via `#[maps(from = "format")]`
    /// methods (Go's `maps.Out[R](handler, source, maps.From("format"))`).
    pub async fn map_from<R: Send + Sync + 'static>(
        &self,
        source: &(impl Any + Send + Sync),
        format: impl IntoFormat,
    ) -> Result<R, Error> {
        let format = format.into_format(Direction::From)?;
        self.map_with(source, Some(format)).await
    }

    async fn map_with<R: Send + Sync + 'static>(
        &self,
        source: &(impl Any + Send + Sync),
        format: Option<Format>,
    ) -> Result<R, Error> {
        let key = Key::pair(Key::of_val(source), Key::of::<R>());
        let mut cb = Callback::with_input(PolicyRef::of::<Maps>(), key, source);
        if let Some(format) = format {
            cb = cb.constrain(format);
        }
        take(self.dispatch_callback(cb, false).await?)
    }

    /// Maps `source` into an existing `target` (Go's `maps.Into`). A `#[maps]` method
    /// with a `&mut T` parameter fills it in place; otherwise the first method mapping
    /// the source to a `T` answers and its value replaces `*target`. Only one binding
    /// can fill the target: the first that takes it. For a format, add one with
    /// [`with_constraint`](Self::with_constraint) and a
    /// [`Format`](crate::maps::Format).
    ///
    /// ```
    /// use miruken::{block_on, handler, Setup};
    ///
    /// struct Entity { id: u32 }
    /// #[derive(Default)]
    /// struct Data { id: u32, visits: u32 }
    ///
    /// #[derive(Default)]
    /// struct Mapper;
    ///
    /// #[handler]
    /// impl Mapper {
    ///     #[maps]
    ///     fn fill(entity: &Entity, data: &mut Data) {
    ///         data.id = entity.id;
    ///         data.visits += 1;
    ///     }
    /// }
    ///
    /// let ctx = Setup::new().handler::<Mapper>().build();
    /// let mut data = Data { id: 0, visits: 4 };
    /// block_on(ctx.map_into(&Entity { id: 7 }, &mut data))?;
    /// assert_eq!((data.id, data.visits), (7, 5));
    /// # Ok::<(), miruken::Error>(())
    /// ```
    pub async fn map_into<T: Any + Send + Sync>(
        &self,
        source: &(impl Any + Send + Sync),
        target: &mut T,
    ) -> Result<(), Error> {
        let slot = Target::new(target);
        let key = Key::pair(Key::of_val(source), Key::of::<T>());
        let cb = Callback::with_input(PolicyRef::of::<Maps>(), key, source).into_target(&slot);
        let results = self.dispatch_callback(cb, false).await?;
        let Some(target) = slot.into_inner() else {
            return Ok(()); // a binding filled it in place
        };
        let value = take::<T>(results)?;
        if let Some(target) = (target as &mut dyn Any).downcast_mut::<T>() {
            *target = value;
        }
        Ok(())
    }

    /// Maps every element of `sources` to an `R`, in their order (Go's `maps.All[R]`).
    /// Mappings that wait overlap. Fails with the first element, in order, that fails or
    /// that nothing maps; one that does so without waiting keeps those after it from being
    /// mapped. For a format, add one with [`with_constraint`](Self::with_constraint).
    pub async fn map_all<R: Send + Sync + 'static, S: Any + Send + Sync>(
        &self,
        sources: &[S],
    ) -> Result<Vec<R>, Error> {
        let mut sources = sources.iter();
        let next = || {
            let source = sources.next()?;
            Some(self.map_with::<R>(source, None).boxed())
        };
        overlap(next, Result::is_err).await.into_iter().collect()
    }

    /// Creates a new `T` via `#[creates]` methods (Go's `creates.New[T]`).
    pub async fn create<T: ?Sized + Send + Sync + 'static>(&self) -> Result<Arc<T>, Error> {
        self.policy::<Creates>()
            .resolve::<T>()
            .await?
            .ok_or_else(|| {
                Error::not_handled(Callback::new(PolicyRef::of::<Creates>(), Key::of::<T>()))
            })
    }

    /// Creates a `T` via the `#[creates(key = "..")]` method registered under `key`
    /// (Go's `creates.Key[T](handler, key)`). Fails with [`Error::NotHandled`] when
    /// nothing creates it, and [`Error::TypeMismatch`] when the method creates
    /// something else.
    pub async fn create_key<T: ?Sized + Send + Sync + 'static>(
        &self,
        key: impl Into<Cow<'static, str>>,
    ) -> Result<Arc<T>, Error> {
        let key = Key::name(key);
        self.policy::<Creates>()
            .resolve_key::<T>(key.clone())
            .await?
            .ok_or_else(|| Error::not_handled(Callback::new(PolicyRef::of::<Creates>(), key)))
    }

    /// Resolves the first `T` (Go's `provides.Type[T]`).
    pub async fn resolve<T: ?Sized + Send + Sync + 'static>(
        &self,
    ) -> Result<Option<Arc<T>>, Error> {
        Ok(self
            .provide_typed::<T>(Key::of::<T>(), None, false)
            .await?
            .into_iter()
            .next())
    }

    /// Resolves the first `T` that a binding constructs or provides (Go's
    /// `provides.Explicit`): a handler instance (registered, added to a context or a
    /// [`Contextual`](crate::Contextual) in its context) doesn't answer for its own
    /// type, so a `scoped` binding builds this context's own instance even when an
    /// ancestor's is among the handlers.
    pub async fn resolve_explicit<T: ?Sized + Send + Sync + 'static>(
        &self,
    ) -> Result<Option<Arc<T>>, Error> {
        let mut cb = Callback::provides(Key::of::<T>()).explicit();
        let result = self.handle(&mut cb, false).await;
        if let Some(e) = result.error() {
            return Err(e.clone());
        }
        cb.into_results()
            .into_iter()
            .next()
            .map(|i| {
                i.get::<T>().ok_or_else(|| Error::TypeMismatch {
                    context: format!("provider of {}", Key::of::<T>()),
                    expected: type_name::<T>().into(),
                    found: i.type_name().into(),
                })
            })
            .transpose()
    }

    /// Resolves `T` or fails with [`Error::NotHandled`].
    pub async fn require<T: ?Sized + Send + Sync + 'static>(&self) -> Result<Arc<T>, Error> {
        self.resolve::<T>()
            .await?
            .ok_or_else(|| Error::not_handled(Callback::provides(Key::of::<T>())))
    }

    /// Resolves every `T` from every provider (Go's `provides.All[T]`), in the order of the
    /// providers. Those that wait overlap, as in [`command_all`](Self::command_all).
    pub async fn resolve_all<T: ?Sized + Send + Sync + 'static>(
        &self,
    ) -> Result<Vec<Arc<T>>, Error> {
        self.provide_typed::<T>(Key::of::<T>(), None, true).await
    }

    /// Resolves a `T` registered under a string key (`#[provides(key = "...")]`).
    pub async fn resolve_key<T: ?Sized + Send + Sync + 'static>(
        &self,
        key: impl Into<Cow<'static, str>>,
    ) -> Result<Option<Arc<T>>, Error> {
        Ok(self
            .provide_typed::<T>(Key::name(key), None, false)
            .await?
            .into_iter()
            .next())
    }

    /// Resolves a `T` whose binding carries the matching `named` constraint.
    pub async fn resolve_named<T: ?Sized + Send + Sync + 'static>(
        &self,
        name: impl Into<Cow<'static, str>>,
    ) -> Result<Option<Arc<T>>, Error> {
        Ok(self
            .provide_typed::<T>(Key::of::<T>(), Some(name.into()), false)
            .await?
            .into_iter()
            .next())
    }

    /// Untyped resolution.
    pub async fn provide(
        &self,
        key: Key,
        named: Option<Cow<'static, str>>,
        many: bool,
    ) -> Result<Vec<Instance>, Error> {
        let named: Option<Arc<dyn Constraint>> =
            named.map(|n| Arc::new(crate::constraint::Named::new(n)) as Arc<dyn Constraint>);
        self.provide_with(key, named.as_slice(), many).await
    }

    /// Untyped resolution requiring `constraints`.
    pub async fn provide_with(
        &self,
        key: Key,
        constraints: &[Arc<dyn Constraint>],
        many: bool,
    ) -> Result<Vec<Instance>, Error> {
        let mut cb = Callback::provides(key);
        if many {
            cb = cb.many();
        }
        for c in constraints {
            cb = cb.constrain_shared(c.clone());
        }
        let result = self.handle(&mut cb, many).await;
        if let Some(e) = result.error() {
            return Err(e.clone());
        }
        Ok(cb.into_results())
    }

    pub(crate) async fn provide_typed<T: ?Sized + Send + Sync + 'static>(
        &self,
        key: Key,
        named: Option<Cow<'static, str>>,
        many: bool,
    ) -> Result<Vec<Arc<T>>, Error> {
        let named: Option<Arc<dyn Constraint>> =
            named.map(|n| Arc::new(crate::constraint::Named::new(n)) as Arc<dyn Constraint>);
        self.provide_constrained(key, named.as_slice(), many).await
    }

    pub(crate) async fn provide_constrained<T: ?Sized + Send + Sync + 'static>(
        &self,
        key: Key,
        constraints: &[Arc<dyn Constraint>],
        many: bool,
    ) -> Result<Vec<Arc<T>>, Error> {
        self.provide_with(key.clone(), constraints, many)
            .await?
            .into_iter()
            .map(|i| {
                i.get::<T>().ok_or_else(|| Error::TypeMismatch {
                    context: format!("provider of {key}"),
                    expected: type_name::<T>().into(),
                    found: i.type_name().into(),
                })
            })
            .collect()
    }

    pub(crate) async fn dispatch_callback(
        &self,
        mut cb: Callback<'_>,
        greedy: bool,
    ) -> Result<Vec<Instance>, Error> {
        let result = self.handle(&mut cb, greedy).await;
        if let Some(e) = result.error() {
            return Err(e.clone());
        }
        if !result.is_handled() {
            return Err(Error::not_handled(&cb));
        }
        Ok(cb.into_results())
    }

    /// Whether resolving `key` here would re-enter a resolution already in progress.
    pub(crate) fn reentry(&self, key: &Key) -> Reentry {
        let mut through_open = false;
        let mut frame = self.stack.as_deref();
        while let Some(f) = frame {
            if f.open.is_some() {
                through_open = true;
            } else if &f.key == key {
                return if through_open {
                    Reentry::Speculative
                } else {
                    Reentry::Cycle
                };
            }
            frame = f.parent.as_deref();
        }
        Reentry::None
    }

    /// Whether the open provider `binding` is already being asked for `key` (or for
    /// anything while `handler` is under construction) on this chain.
    pub(crate) fn is_open_resolving(&self, binding: usize, key: &Key, handler: &Key) -> bool {
        let mut frame = self.stack.as_deref();
        while let Some(f) = frame {
            if (f.open == Some(binding) && &f.key == key) || (f.open.is_none() && &f.key == handler)
            {
                return true;
            }
            frame = f.parent.as_deref();
        }
        false
    }

    /// The keys being resolved on this chain, outermost first, then `key`.
    pub(crate) fn resolution_path(&self, key: &Key) -> Vec<String> {
        let mut path = self.resolving_path();
        path.push(key.to_string());
        path
    }

    fn resolving_path(&self) -> Vec<String> {
        let mut path = Vec::new();
        let mut frame = self.stack.as_deref();
        while let Some(f) = frame {
            path.push(f.key.to_string());
            frame = f.parent.as_deref();
        }
        path.reverse();
        path
    }

    /// Locks the cell of the cached instance this composer's innermost frame resolves,
    /// waiting for another resolution that is building it. `Error::Cycle` if that one
    /// waits, perhaps through others, for an instance this chain is building: neither
    /// could ever finish.
    pub(crate) async fn lock_cell<'a>(
        &self,
        cell: &'a InstanceCell,
    ) -> Result<futures::lock::MutexGuard<'a, Option<crate::Outcome>>, Error> {
        if let Some(guard) = cell.try_lock() {
            return Ok(guard);
        }
        // Every instance being built up the chain waits, not only the nearest.
        let mut waiting = Vec::new();
        let mut frame = self.stack.as_deref();
        while let Some(f) = frame {
            waiting.extend(f.building.get().filter(|b| b.is_active()).cloned());
            frame = f.parent.as_deref();
        }
        if waiting.is_empty() {
            return Ok(cell.lock().await);
        }
        let _wait = self
            .scope
            .waits()
            .wait(waiting, cell_id(cell))
            .map_err(|rest| {
                let mut path = self.resolving_path();
                path.extend(rest.iter().map(Key::to_string));
                Error::Cycle { path }
            })?;
        Ok(cell.lock().await)
    }

    /// Marks the innermost frame as building the instance of `cell`, whose lock it holds,
    /// until the guard is dropped.
    pub(crate) fn building(&self, cell: &InstanceCell) -> Option<BuildGuard> {
        let frame = self.stack.as_ref()?;
        let building = Building::new(cell_id(cell), frame.key.clone());
        frame.building.set(building.clone()).ok()?;
        Some(BuildGuard(building))
    }

    /// The binding that would hold what this resolution produces, if it must
    /// outlive the context: the nearest `single` being resolved on this chain (or
    /// carried into a [`Lazy`](crate::Lazy)), otherwise the nearest `rooted` one.
    pub(crate) fn captive_holder(&self) -> Option<(&Key, Lifestyle)> {
        let mut rooted = None;
        let mut frame = self.stack.as_deref();
        while let Some(f) = frame {
            match f.lifestyle {
                Lifestyle::Single => return Some((&f.key, Lifestyle::Single)),
                Lifestyle::Rooted if rooted.is_none() => rooted = Some(&f.key),
                _ => {}
            }
            frame = f.parent.as_deref();
        }
        match (&self.holder, rooted) {
            (Some(h), _) if h.lifestyle == Lifestyle::Single => Some((&h.key, h.lifestyle)),
            (_, Some(key)) => Some((key, Lifestyle::Rooted)),
            (Some(h), None) => Some((&h.key, h.lifestyle)),
            (None, None) => None,
        }
    }

    /// Whether the resolution this composer works for is resolving `key`: the
    /// innermost frame only, or (`graph`) any frame up the chain.
    pub(crate) fn resolving_for(&self, key: &Key, graph: bool) -> bool {
        let mut frame = self.stack.as_deref();
        while let Some(f) = frame {
            let owned = f
                .owner
                .as_ref()
                .is_some_and(|o| &o.key == key || o.implements.contains(key));
            if &f.key == key || owned {
                return true;
            }
            if !graph {
                return false;
            }
            frame = f.parent.as_deref();
        }
        false
    }

    pub(crate) fn push(&self, key: Key, lifestyle: Lifestyle, open: Option<usize>) -> Composer {
        self.push_owned(key, lifestyle, open, None)
    }

    pub(crate) fn push_owned(
        &self,
        key: Key,
        lifestyle: Lifestyle,
        open: Option<usize>,
        owner: Option<FrameOwner>,
    ) -> Composer {
        Composer {
            stack: Some(Arc::new(Frame {
                key,
                lifestyle,
                owner,
                open,
                building: OnceLock::new(),
                parent: self.stack.clone(),
            })),
            ..self.clone()
        }
    }

    /// The same composer without the in-flight resolution chain, for work that runs
    /// after the current resolution finishes.
    pub(crate) fn detached(&self) -> Composer {
        self.with_scope(self.scope.clone())
    }

    /// Like [`detached`](Self::detached), keeping the chain's captive holder: what
    /// a [`Lazy`](crate::Lazy) resolves later still goes into that holder.
    pub(crate) fn detached_holding(&self) -> Composer {
        let holder = self.captive_holder().map(|(key, lifestyle)| {
            Arc::new(Holder {
                key: key.clone(),
                lifestyle,
            })
        });
        Composer {
            holder,
            ..self.detached()
        }
    }

    pub(crate) fn with_scope(&self, scope: Arc<Scope>) -> Composer {
        Composer {
            scope,
            stack: None,
            holder: None,
            ..self.clone()
        }
    }

    pub(crate) fn stash_frame(&self) -> Option<&Arc<StashFrame>> {
        self.stash.as_ref()
    }

    /// This composer with a new, empty stash in front of the current one.
    pub(crate) fn with_stash(&self) -> Composer {
        Composer {
            stash: Some(StashFrame::new(self.stash.clone())),
            ..self.clone()
        }
    }

    pub(crate) fn with_batch(&self, batch: Option<Arc<BatchState>>) -> Composer {
        Composer {
            batch,
            ..self.clone()
        }
    }

    pub(crate) fn batch_state(&self) -> Option<&Arc<BatchState>> {
        self.batch.as_ref()
    }

    pub(crate) fn scope(&self) -> &Arc<Scope> {
        &self.scope
    }
}

fn cell_id(cell: &InstanceCell) -> usize {
    Arc::as_ptr(cell) as usize
}

fn take<R: Send + Sync + 'static>(instances: Vec<Instance>) -> Result<R, Error> {
    take_optional(instances)?.ok_or(Error::NoResponse)
}

/// The first response, if there is one.
fn take_optional<R: Send + Sync + 'static>(instances: Vec<Instance>) -> Result<Option<R>, Error> {
    instances.into_iter().next().map(take_one).transpose()
}

fn take_one<R: Send + Sync + 'static>(response: Instance) -> Result<R, Error> {
    response.take::<R>().map_err(|other| Error::TypeMismatch {
        context: "response".into(),
        expected: type_name::<R>().into(),
        found: other.type_name().into(),
    })
}

fn take_all<R: Send + Sync + 'static>(instances: Vec<Instance>) -> Result<Vec<R>, Error> {
    instances.into_iter().map(take_one).collect()
}

/// Callbacks under one policy: `composer.policy::<P>()`.
///
/// | Method | Contravariant | Covariant | Bivariant |
/// |---|---|---|---|
/// | [`command`](Self::command) / [`command_all`](Self::command_all) | ✓ | | |
/// | [`request`](Self::request) / [`request_all`](Self::request_all) | ✓ (keyed by input) | | ✓ (input → `R`) |
/// | [`request_to`](Self::request_to) | | | ✓ (input → named target) |
/// | [`resolve`](Self::resolve) / [`resolve_all`](Self::resolve_all) / [`resolve_key`](Self::resolve_key) | | ✓ | |
///
/// Other combinations fail with [`Error::WrongVariance`].
pub struct PolicyCall<'c, P> {
    composer: &'c Composer,
    _policy: PhantomData<fn() -> P>,
}

impl<P: Policy> PolicyCall<'_, P> {
    fn wrong_variance(operation: &'static str) -> Error {
        Error::WrongVariance {
            policy: P::name(),
            variance: P::VARIANCE,
            operation,
        }
    }

    fn key(
        &self,
        input: Option<Key>,
        output: Option<Key>,
        operation: &'static str,
    ) -> Result<Key, Error> {
        PolicyRef::of::<P>()
            .key(input, output)
            .ok_or_else(|| Self::wrong_variance(operation))
    }

    fn require(&self, allowed: &[Variance], operation: &'static str) -> Result<(), Error> {
        if allowed.contains(&P::VARIANCE) {
            Ok(())
        } else {
            Err(Self::wrong_variance(operation))
        }
    }

    fn contravariant(&self, what: &'static str) -> Result<(), Error> {
        self.require(&[Variance::Contravariant], what)
    }

    /// Sends `input` to the first matching binding.
    pub async fn command<C: Any + Send + Sync>(&self, input: &C) -> Result<(), Error> {
        self.contravariant("command")?;
        let cb = Callback::with_input(PolicyRef::of::<P>(), Key::of::<C>(), input);
        self.composer.dispatch_callback(cb, false).await.map(|_| ())
    }

    /// Sends `input` to every matching binding.
    pub async fn command_all<C: Any + Send + Sync>(&self, input: &C) -> Result<(), Error> {
        self.contravariant("command_all")?;
        let cb = Callback::with_input(PolicyRef::of::<P>(), Key::of::<C>(), input);
        self.composer.dispatch_callback(cb, true).await.map(|_| ())
    }

    /// Sends `input` and returns the first response.
    pub async fn request<R: Send + Sync + 'static>(
        &self,
        input: &(impl Any + Send + Sync),
    ) -> Result<R, Error> {
        self.require(&[Variance::Contravariant, Variance::Bivariant], "request")?;
        let key = self.key(Some(Key::of_val(input)), Some(Key::of::<R>()), "request")?;
        let cb = Callback::with_input(PolicyRef::of::<P>(), key, input);
        take(self.composer.dispatch_callback(cb, false).await?)
    }

    /// Sends `input` to every matching binding and returns every response (Go's
    /// `ExecuteAll` under any policy). Fails with [`Error::NotHandled`] when nothing
    /// accepts it.
    pub async fn request_all<R: Send + Sync + 'static>(
        &self,
        input: &(impl Any + Send + Sync),
    ) -> Result<Vec<R>, Error> {
        self.require(
            &[Variance::Contravariant, Variance::Bivariant],
            "request_all",
        )?;
        let key = self.key(
            Some(Key::of_val(input)),
            Some(Key::of::<R>()),
            "request_all",
        )?;
        let cb = Callback::with_input(PolicyRef::of::<P>(), key, input).many();
        take_all(self.composer.dispatch_callback(cb, true).await?)
    }

    /// Sends `input` for a target key, such as `Key::name("x")` for a
    /// `#[policy(P, key = "x")]` binding of a bivariant policy.
    pub async fn request_to<R: Send + Sync + 'static>(
        &self,
        input: &(impl Any + Send + Sync),
        target: Key,
    ) -> Result<R, Error> {
        self.require(&[Variance::Bivariant], "request_to")?;
        let key = self.key(Some(Key::of_val(input)), Some(target), "request_to")?;
        let cb = Callback::with_input(PolicyRef::of::<P>(), key, input);
        take(self.composer.dispatch_callback(cb, false).await?)
    }

    /// The first `T` from a covariant policy.
    pub async fn resolve<T: ?Sized + Send + Sync + 'static>(
        &self,
    ) -> Result<Option<Arc<T>>, Error> {
        Ok(self.resolve_many::<T>(false).await?.into_iter().next())
    }

    /// Every `T` from a covariant policy.
    pub async fn resolve_all<T: ?Sized + Send + Sync + 'static>(
        &self,
    ) -> Result<Vec<Arc<T>>, Error> {
        self.resolve_many::<T>(true).await
    }

    /// The first `T` from a covariant policy's bindings registered under `key`,
    /// e.g. `#[creates(key = "login.pwd")]` or `#[policy(P, key = "..")]` for
    /// `Key::name("login.pwd")` (Go's `creates.Key[T](h, "login.pwd")`).
    pub async fn resolve_key<T: ?Sized + Send + Sync + 'static>(
        &self,
        key: Key,
    ) -> Result<Option<Arc<T>>, Error> {
        Ok(self.resolve_with::<T>(key, false).await?.into_iter().next())
    }

    async fn resolve_many<T: ?Sized + Send + Sync + 'static>(
        &self,
        many: bool,
    ) -> Result<Vec<Arc<T>>, Error> {
        self.resolve_with::<T>(Key::of::<T>(), many).await
    }

    async fn resolve_with<T: ?Sized + Send + Sync + 'static>(
        &self,
        output: Key,
        many: bool,
    ) -> Result<Vec<Arc<T>>, Error> {
        self.require(&[Variance::Covariant], "resolve")?;
        let key = self.key(None, Some(output), "resolve")?;
        let mut cb = Callback::new(PolicyRef::of::<P>(), key);
        if many {
            cb = cb.many();
        }
        let result = self.composer.handle(&mut cb, many).await;
        if let Some(e) = result.error() {
            return Err(e.clone());
        }
        cb.into_results()
            .into_iter()
            .map(|i| {
                i.get::<T>().ok_or_else(|| Error::TypeMismatch {
                    context: format!("{} result", P::name()),
                    expected: type_name::<T>().into(),
                    found: i.type_name().into(),
                })
            })
            .collect()
    }
}

impl fmt::Debug for Composer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Composer")
            .field("resolving", &self.stack.as_ref().map(|frame| &frame.key))
            .field("batching", &self.batch.is_some())
            .field("stash", &self.stash.is_some())
            .field("layers", &self.layers.is_some())
            .finish_non_exhaustive()
    }
}

impl<P: Policy> fmt::Debug for PolicyCall<'_, P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PolicyCall")
            .field("policy", &P::name())
            .finish_non_exhaustive()
    }
}
