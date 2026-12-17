//! Per-call builders (Go's `BuildUp` and its builders): layers a [`Composer`] puts in
//! front of its context for the calls made through it.
//!
//! Each builder method on [`Composer`] ([`with`](Composer::with),
//! [`with_handler`](Composer::with_handler), [`broadcast`](Composer::broadcast),
//! [`with_options`](Composer::with_options), [`intercept`](Composer::intercept), ..)
//! returns a new composer with one more layer. The context is untouched: a layer lives
//! only as long as the composer it was added to (and the composers handed to handlers
//! from it).

use std::any::{type_name, Any, TypeId};
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::binding::Source;
use crate::callback::offer_each;
use crate::composer::DynHandler;
use crate::constraint::Constraint;
use crate::{
    BoxFuture, Callback, Composer, Describe, FilterSpec, HandleResult, Handler, HandlerDescriptor,
    Instance, Key, Options, Outcome, Provides, TraversingAxis,
};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Clone)]
enum HandlerKind {
    /// A `#[handler]` instance and its bindings.
    Described {
        descriptor: Arc<HandlerDescriptor>,
        instance: Instance,
    },
    /// A hand-written [`Handler`].
    Raw {
        type_id: TypeId,
        type_name: &'static str,
        handler: Arc<dyn DynHandler>,
    },
    /// Where the registered handlers come among those of a root context.
    Registry,
}

/// The type of [`HandlerKind::Registry`].
struct Registered;

/// A handler instance for a [`HandlerList`] or
/// [`Composer::with_handlers`]: a `#[handler]` value with its bindings, or a
/// hand-written [`Handler`] (Go's `ToHandler`).
///
/// Every `#[handler]` type converts into one (`HandlerInstance::from(handler)`).
#[derive(Clone)]
pub struct HandlerInstance(HandlerKind);

impl HandlerInstance {
    /// A `#[handler]` instance. Its bindings are described anew, so its `single`
    /// bindings are its own.
    pub fn new<T: Describe>(handler: T) -> Self {
        Self::shared(Arc::new(handler))
    }

    /// Like [`new`](Self::new) for a handler already in an `Arc`.
    pub fn shared<T: Describe>(handler: Arc<T>) -> Self {
        Self::from_parts(Arc::new(T::describe()), Instance::of(handler))
    }

    /// A hand-written [`Handler`].
    pub fn raw<H: Handler>(handler: H) -> Self {
        HandlerInstance(HandlerKind::Raw {
            type_id: TypeId::of::<H>(),
            type_name: type_name::<H>(),
            handler: Arc::new(handler),
        })
    }

    /// The place of the handlers registered with the [`Setup`](crate::Setup) in the
    /// [list](crate::Context::handlers) of a root context. Anywhere else it answers nothing.
    fn registry() -> Self {
        HandlerInstance(HandlerKind::Registry)
    }

    /// Whether this stands for the handlers registered with the [`Setup`](crate::Setup),
    /// in the [list](crate::Context::handlers) of a root context.
    pub fn is_registry(&self) -> bool {
        matches!(self.0, HandlerKind::Registry)
    }

    pub(crate) fn from_parts(descriptor: Arc<HandlerDescriptor>, instance: Instance) -> Self {
        HandlerInstance(HandlerKind::Described {
            descriptor,
            instance,
        })
    }

    /// The handler's type.
    pub fn type_id(&self) -> TypeId {
        match &self.0 {
            // Not `descriptor.type_id()`: that is `Any::type_id` of the `Arc`.
            HandlerKind::Described { descriptor, .. } => HandlerDescriptor::type_id(descriptor),
            HandlerKind::Raw { type_id, .. } => *type_id,
            HandlerKind::Registry => TypeId::of::<Registered>(),
        }
    }

    /// The handler's type name.
    pub fn type_name(&self) -> &'static str {
        match &self.0 {
            HandlerKind::Described { descriptor, .. } => descriptor.type_name(),
            HandlerKind::Raw { type_name, .. } => type_name,
            HandlerKind::Registry => type_name::<Registered>(),
        }
    }

    /// Whether the handler is a `T`.
    pub fn is<T: 'static>(&self) -> bool {
        self.type_id() == TypeId::of::<T>()
    }

    /// Whether this is the handler `handler` points to (the same instance).
    pub fn is_instance<T: Send + Sync + 'static>(&self, handler: &Arc<T>) -> bool {
        match &self.0 {
            HandlerKind::Described { instance, .. } => instance
                .get::<T>()
                .is_some_and(|held| Arc::ptr_eq(&held, handler)),
            HandlerKind::Raw { .. } | HandlerKind::Registry => false,
        }
    }

    /// Offers `cb` to this handler; `filters` are the registry's global filters.
    pub(crate) async fn handle(
        &self,
        cb: &mut Callback<'_>,
        greedy: bool,
        composer: &Composer,
        filters: &[FilterSpec],
    ) -> HandleResult {
        match &self.0 {
            HandlerKind::Described {
                descriptor,
                instance,
            } => {
                let source = Source::Instance(instance.clone());
                let r: BoxFuture<'_, HandleResult> =
                    Box::pin(descriptor.dispatch(&source, cb, greedy, composer, filters));
                r.await
            }
            HandlerKind::Raw { handler, .. } => handler.dyn_handle(cb, greedy, composer).await,
            // `Composer::handle_context` offers it the callback itself.
            HandlerKind::Registry => HandleResult::NOT_HANDLED,
        }
    }
}

impl<T: Describe> From<T> for HandlerInstance {
    fn from(handler: T) -> Self {
        HandlerInstance::new(handler)
    }
}

impl fmt::Debug for HandlerInstance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("HandlerInstance")
            .field(&self.type_name())
            .finish()
    }
}

/// A shared, mutable list of handlers (Go's `MutableHandlers`). Clones share the
/// list: a change is seen by the next callback sent through any composer or context
/// using it.
///
/// Use one as a layer ([`Composer::with_handler_list`]); every [`Context`](crate::Context)
/// keeps its added handlers in one ([`Context::handlers`](crate::Context::handlers)).
///
/// ```
/// use miruken::{block_on, handles, HandlerList, Setup};
///
/// struct Ping;
///
/// #[handles]
/// fn pong(_: &Ping) -> &'static str {
///     "pong"
/// }
///
/// let ctx = Setup::new().build();
/// let list = HandlerList::new();
/// let composer = ctx.with_handler_list(list.clone());
/// assert!(block_on(composer.request::<&str>(&Ping)).is_err());
/// list.append(pong {});
/// assert_eq!(block_on(composer.request::<&str>(&Ping))?, "pong");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Default)]
pub struct HandlerList {
    items: Arc<Mutex<Vec<HandlerInstance>>>,
}

impl HandlerList {
    pub fn new() -> Self {
        Self::default()
    }

    /// The list of a root context: the registered handlers are its first entry, as in Go.
    pub(crate) fn of_root() -> Self {
        let list = Self::new();
        list.append(HandlerInstance::registry());
        list
    }

    /// The handlers before the registered ones, and those after them. Without the
    /// registered ones, all come before.
    pub(crate) fn around_registry(&self) -> (Vec<HandlerInstance>, Vec<HandlerInstance>) {
        let items = lock(&self.items);
        match items.iter().position(HandlerInstance::is_registry) {
            Some(at) => (items[..at].to_vec(), items[at + 1..].to_vec()),
            None => (items.clone(), Vec::new()),
        }
    }

    /// Whether the list holds anything but the registered handlers.
    pub(crate) fn has_added(&self) -> bool {
        lock(&self.items).iter().any(|h| !h.is_registry())
    }

    /// Adds `handler` at the end (Go's `AppendHandlers`).
    pub fn append(&self, handler: impl Into<HandlerInstance>) -> &Self {
        lock(&self.items).push(handler.into());
        self
    }

    /// Adds `handler` at `index`, `0` being the front; an index past the end
    /// appends (Go's `InsertHandlers`).
    pub fn insert(&self, index: usize, handler: impl Into<HandlerInstance>) -> &Self {
        let mut items = lock(&self.items);
        let index = index.min(items.len());
        items.insert(index, handler.into());
        self
    }

    /// Removes every handler of type `T`; whether there was one (Go's
    /// `RemoveHandlers`, which matches instances: Rust matches the type).
    pub fn remove<T: 'static>(&self) -> bool {
        let mut items = lock(&self.items);
        let before = items.len();
        items.retain(|h| !h.is::<T>());
        items.len() != before
    }

    /// Removes the handler instance `handler` points to; whether it was there (Go's
    /// `RemoveHandlers`, matching the instance).
    pub fn remove_instance<T: Send + Sync + 'static>(&self, handler: &Arc<T>) -> bool {
        let removed: Vec<HandlerInstance> = {
            let mut items = lock(&self.items);
            let (gone, kept) = std::mem::take(&mut *items)
                .into_iter()
                .partition(|h| h.is_instance(handler));
            *items = kept;
            gone
        };
        // Dropped outside the lock: the handler's Drop may use the list.
        !removed.is_empty()
    }

    /// Replaces the handlers with `handlers` (Go's `ResetHandlers`). In the list of a root
    /// context the [registered handlers](HandlerInstance::is_registry) stay, unlike in Go:
    /// first, unless `handlers` places them.
    pub fn reset(&self, handlers: impl IntoIterator<Item = HandlerInstance>) -> &Self {
        let mut handlers: Vec<HandlerInstance> = handlers.into_iter().collect();
        let old = {
            let mut items = lock(&self.items);
            if items.iter().any(HandlerInstance::is_registry)
                && !handlers.iter().any(HandlerInstance::is_registry)
            {
                handlers.insert(0, HandlerInstance::registry());
            }
            std::mem::replace(&mut *items, handlers)
        };
        // Dropped outside the lock: a handler's Drop may use the list.
        drop(old);
        self
    }

    /// Removes every handler, except the registered ones of a root context (see
    /// [`reset`](Self::reset)).
    pub fn clear(&self) -> &Self {
        self.reset([])
    }

    /// The handlers now in the list, in order.
    pub fn handlers(&self) -> Vec<HandlerInstance> {
        lock(&self.items).clone()
    }

    pub fn len(&self) -> usize {
        lock(&self.items).len()
    }

    pub fn is_empty(&self) -> bool {
        lock(&self.items).is_empty()
    }

    /// Takes every handler out, so they can be dropped outside any lock.
    pub(crate) fn take(&self) -> Vec<HandlerInstance> {
        std::mem::take(&mut *lock(&self.items))
    }
}

impl fmt::Debug for HandlerList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.handlers()).finish()
    }
}

/// How a call is dispatched (Go's `CallbackSemantics`): set with
/// [`Composer::broadcast`], [`best_effort`](Composer::best_effort),
/// [`notify`](Composer::notify) or [`call_with`](Composer::call_with).
///
/// `None` leaves a setting to an earlier layer (Go's "specified" flags).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Semantics {
    /// Every call is greedy: offered to every handler (Go's `SemanticBroadcast`).
    pub broadcast: Option<bool>,
    /// A call nothing handles succeeds anyway (Go's `SemanticBestEffort`).
    pub best_effort: Option<bool>,
}

impl Semantics {
    /// Nothing specified.
    pub const NONE: Self = Semantics {
        broadcast: None,
        best_effort: None,
    };
    /// Go's `Broadcast`.
    pub const BROADCAST: Self = Semantics {
        broadcast: Some(true),
        best_effort: None,
    };
    /// Go's `BestEffort`.
    pub const BEST_EFFORT: Self = Semantics {
        broadcast: None,
        best_effort: Some(true),
    };
    /// Go's `Notify`: broadcast and best effort.
    pub const NOTIFY: Self = Semantics {
        broadcast: Some(true),
        best_effort: Some(true),
    };

    /// These semantics with `broadcast` specified.
    pub const fn with_broadcast(mut self, broadcast: bool) -> Self {
        self.broadcast = Some(broadcast);
        self
    }

    /// These semantics with `best_effort` specified.
    pub const fn with_best_effort(mut self, best_effort: bool) -> Self {
        self.best_effort = Some(best_effort);
        self
    }

    pub fn is_broadcast(&self) -> bool {
        self.broadcast == Some(true)
    }

    pub fn is_best_effort(&self) -> bool {
        self.best_effort == Some(true)
    }

    /// Fills what `self` leaves unspecified from `from` (Go's `MergeInto`).
    pub fn merge(&mut self, from: &Semantics) {
        if self.broadcast.is_none() {
            self.broadcast = from.broadcast;
        }
        if self.best_effort.is_none() {
            self.best_effort = from.best_effort;
        }
    }
}

/// Intercepts every callback sent through a composer (Go's `FilterFunc`): add one
/// with [`Composer::intercept`] or [`Composer::reentrant`].
///
/// Call [`proceed`](Proceed::proceed) to pass the callback on, or return without
/// calling it to short-circuit.
///
/// ```
/// use std::sync::atomic::{AtomicUsize, Ordering};
/// use miruken::{block_on, handles, Callback, Composer, HandleResult, Interceptor, Proceed, Setup};
///
/// struct Ping;
///
/// #[handles]
/// fn pong(_: &Ping) {}
///
/// #[derive(Default)]
/// struct Count(AtomicUsize);
///
/// impl Interceptor for Count {
///     async fn intercept(
///         &self,
///         cb: &mut Callback<'_>,
///         _greedy: bool,
///         _composer: &Composer,
///         proceed: Proceed<'_>,
///     ) -> HandleResult {
///         self.0.fetch_add(1, Ordering::Relaxed);
///         proceed.proceed(cb).await
///     }
/// }
///
/// let ctx = Setup::new().handler::<pong>().build();
/// block_on(ctx.intercept(Count::default()).command(&Ping))?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub trait Interceptor: Send + Sync + 'static {
    fn intercept(
        &self,
        cb: &mut Callback<'_>,
        greedy: bool,
        composer: &Composer,
        proceed: Proceed<'_>,
    ) -> impl Future<Output = HandleResult> + Send;
}

/// The object-safe form of [`Interceptor`] a layer holds.
pub(crate) trait DynInterceptor: Send + Sync {
    fn dyn_intercept<'a>(
        &'a self,
        cb: &'a mut Callback<'_>,
        greedy: bool,
        composer: &'a Composer,
        proceed: Proceed<'a>,
    ) -> BoxFuture<'a, HandleResult>;
}

impl<I: Interceptor> DynInterceptor for I {
    fn dyn_intercept<'a>(
        &'a self,
        cb: &'a mut Callback<'_>,
        greedy: bool,
        composer: &'a Composer,
        proceed: Proceed<'a>,
    ) -> BoxFuture<'a, HandleResult> {
        Box::pin(self.intercept(cb, greedy, composer, proceed))
    }
}

/// The rest of the call after an [`Interceptor`] (Go's `ProceedFunc`).
pub struct Proceed<'a> {
    composer: &'a Composer,
    next: Option<&'a Arc<LayerNode>>,
    boundary: Option<&'a Arc<LayerNode>>,
    fresh: bool,
    axis: TraversingAxis,
    greedy: bool,
}

impl Proceed<'_> {
    /// Passes `cb` on to the layers below the interceptor and the context.
    pub async fn proceed(self, cb: &mut Callback<'_>) -> HandleResult {
        walk(
            self.composer,
            self.next,
            self.boundary,
            self.fresh,
            self.axis,
            cb,
            self.greedy,
        )
        .await
    }
}

impl fmt::Debug for Proceed<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Proceed")
            .field("greedy", &self.greedy)
            .finish_non_exhaustive()
    }
}

pub(crate) enum Layer {
    /// Go's `With(value)` / `NewProvider`.
    Value(Key, Instance),
    /// Go's `AddHandlers`.
    Handlers(Arc<[HandlerInstance]>),
    /// Go's `MutableHandlers` used as a builder.
    List(HandlerList),
    /// Go's `CallWith`.
    Semantics(Semantics),
    /// Go's `Options(..)`: a value of a type implementing [`Options`].
    Options(Arc<dyn Any + Send + Sync>),
    /// Go's `FilterFunc` (and `Reentrant` when the flag is set).
    Intercept(Arc<dyn DynInterceptor>, bool),
    /// A constraint the calls require (Go's `WithConstraints`).
    Constraint(Arc<dyn Constraint>),
    /// The contexts the calls go to (Go's `Axis`).
    Axis(TraversingAxis),
}

/// One layer and the layers added before it.
pub(crate) struct LayerNode {
    layer: Layer,
    parent: Option<Arc<LayerNode>>,
}

impl LayerNode {
    pub(crate) fn push(parent: Option<Arc<LayerNode>>, layer: Layer) -> Arc<LayerNode> {
        Arc::new(LayerNode { layer, parent })
    }

    fn iter(node: Option<&Arc<LayerNode>>) -> impl Iterator<Item = &Arc<LayerNode>> {
        std::iter::successors(node, |n| n.parent.as_ref())
    }
}

/// The semantics of the layers above `boundary` (the layers a nested call
/// inherited), the most recently added layer's settings first.
pub(crate) fn semantics(
    head: Option<&Arc<LayerNode>>,
    boundary: Option<&Arc<LayerNode>>,
) -> Semantics {
    let mut semantics = Semantics::NONE;
    for node in LayerNode::iter(head) {
        if boundary.is_some_and(|b| Arc::ptr_eq(b, node)) {
            break;
        }
        if let Layer::Semantics(s) = &node.layer {
            semantics.merge(s);
        }
    }
    semantics
}

/// The axis of the most recently added axis layer above `boundary` (the layers a
/// nested call inherited), or the default.
pub(crate) fn axis(
    head: Option<&Arc<LayerNode>>,
    boundary: Option<&Arc<LayerNode>>,
) -> TraversingAxis {
    for node in LayerNode::iter(head) {
        if boundary.is_some_and(|b| Arc::ptr_eq(b, node)) {
            break;
        }
        if let Layer::Axis(axis) = &node.layer {
            return *axis;
        }
    }
    TraversingAxis::default()
}

/// The constraints of the layers above `boundary`: the calls made through the
/// composer require them, the nested calls its handlers make don't.
pub(crate) fn constraints(
    head: Option<&Arc<LayerNode>>,
    boundary: Option<&Arc<LayerNode>>,
) -> Vec<Arc<dyn Constraint>> {
    let mut constraints = Vec::new();
    for node in LayerNode::iter(head) {
        if boundary.is_some_and(|b| Arc::ptr_eq(b, node)) {
            break;
        }
        if let Layer::Constraint(c) = &node.layer {
            constraints.push(c.clone());
        }
    }
    constraints.reverse();
    constraints
}

/// Merges every `T` in the layers into `into`, the most recently added first;
/// whether there was one.
pub(crate) fn merge_options<T: Options>(head: Option<&Arc<LayerNode>>, into: &mut T) -> bool {
    let mut found = false;
    for node in LayerNode::iter(head) {
        if let Layer::Options(options) = &node.layer {
            if let Some(options) = options.downcast_ref::<T>() {
                into.merge(options);
                found = true;
            }
        }
    }
    found
}

/// Go's best effort: a call that isn't handled, or fails only because nothing
/// handled something, is handled.
pub(crate) fn best_effort(result: HandleResult) -> HandleResult {
    match result.error() {
        Some(e) if !e.is_unhandled() => result,
        _ => HandleResult::HANDLED,
    }
}

/// A value a layer's handler provided can't go into a `single`, as for a stored value.
fn captive(composer: &Composer, cb: &Callback<'_>, result: &HandleResult) -> Option<HandleResult> {
    if cb.policy().is::<Provides>() && result.is_handled() {
        composer.captive_stored(cb)
    } else {
        None
    }
}

/// Offers `cb` to the layers from `node` down, then to `composer`'s context.
/// `composer` is the composer handed to handlers. Layers at or below `boundary` were
/// inherited by a nested call (Go's `Composition`): non-reentrant interceptors skip
/// them.
pub(crate) fn walk<'a>(
    composer: &'a Composer,
    node: Option<&'a Arc<LayerNode>>,
    boundary: Option<&'a Arc<LayerNode>>,
    fresh: bool,
    axis: TraversingAxis,
    cb: &'a mut Callback<'_>,
    greedy: bool,
) -> BoxFuture<'a, HandleResult> {
    Box::pin(async move {
        let Some(node) = node else {
            return composer.handle_context(cb, greedy, axis).await;
        };
        let fresh = fresh && !boundary.is_some_and(|b| Arc::ptr_eq(b, node));
        let next = node.parent.as_ref();
        let result = match &node.layer {
            Layer::Value(key, instance) => {
                if !cb.policy().is::<Provides>() || !cb.constraints().is_empty() {
                    return walk(composer, next, boundary, fresh, axis, cb, greedy).await;
                }
                // The value, or the value upcast to a trait its type declares (Go's
                // implied resolution).
                let value = if key == cb.key() {
                    Some(instance.clone())
                } else if composer.upcasts().is_assignable(key, cb.key()) {
                    composer.upcasts().cast_instance(instance, cb.key())
                } else {
                    None
                };
                let Some(value) = value else {
                    return walk(composer, next, boundary, fresh, axis, cb, greedy).await;
                };
                if let Some(captive) = composer.captive_stored(cb) {
                    return captive;
                }
                HandleResult::from(cb.receive(Outcome::Value(value)))
            }
            Layer::Handlers(_) | Layer::List(_) => {
                let listed;
                let handlers: &[HandlerInstance] = match &node.layer {
                    Layer::Handlers(handlers) => handlers,
                    Layer::List(list) => {
                        listed = list.handlers();
                        &listed
                    }
                    _ => &[],
                };
                // The layer's handlers, then what is below it.
                let mut own = [true, false].into_iter();
                return offer_each!(
                    cb,
                    greedy: greedy,
                    forks: greedy && !handlers.is_empty(),
                    next: |_| own.next(),
                    offer: |own, cb| if own {
                        let result = composer.dispatch_instances(handlers, cb, greedy).await;
                        captive(composer, cb, &result).unwrap_or(result)
                    } else {
                        walk(composer, next, boundary, fresh, axis, cb, greedy).await
                    },
                );
            }
            Layer::Semantics(_) | Layer::Options(_) | Layer::Constraint(_) | Layer::Axis(_) => {
                return walk(composer, next, boundary, fresh, axis, cb, greedy).await;
            }
            Layer::Intercept(interceptor, reentrant) => {
                if !fresh && !reentrant {
                    return walk(composer, next, boundary, fresh, axis, cb, greedy).await;
                }
                let proceed = Proceed {
                    composer,
                    next,
                    boundary,
                    fresh,
                    axis,
                    greedy,
                };
                return interceptor
                    .dyn_intercept(cb, greedy, composer, proceed)
                    .await;
            }
        };
        if result.is_stop() || (result.is_handled() && !greedy) {
            return result;
        }
        result.or(walk(composer, next, boundary, fresh, axis, cb, greedy).await)
    })
}
