use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::ops::Deref;
use std::sync::atomic::{AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use crate::bootstrap::Running;
use crate::contextual::{ContextualHook, ContextualObserver, DynContextual};
use crate::rt::InstanceCell;
use crate::upcast::Upcasts;
use crate::waits::WaitGraph;
use crate::{
    Callback, Composer, DepSpec, Dependency, Describe, Error, HandleResult, HandlerInstance,
    HandlerList, Instance, Key, Outcome,
};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

type ScopedCache = HashMap<(usize, Key), InstanceCell>;

/// The lifecycle state of a [`Context`] (Go's `context.State`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ContextState {
    /// Handling callbacks; the initial state.
    Active,
    /// [Ending](Context::end_with): its children are being ended.
    Ending,
    /// Ended: its scoped instances, stored values and added handlers are released and
    /// further callbacks fail with [`Error::ContextEnded`].
    Ended,
}

impl ContextState {
    const ACTIVE: u8 = 0;
    const ENDING: u8 = 1;
    const ENDED: u8 = 2;

    fn from_u8(state: u8) -> Self {
        match state {
            Self::ACTIVE => ContextState::Active,
            Self::ENDING => ContextState::Ending,
            _ => ContextState::Ended,
        }
    }
}

/// Why a [`Context`] ended (Go's `context.Reason`, or any value passed to `End`).
#[derive(Clone)]
#[non_exhaustive]
pub enum EndReason {
    /// [`Context::end`] with no particular reason (Go's `End(nil)`).
    Ended,
    /// The context had already ended, e.g. a child created from an ended context
    /// (Go's `ReasonAlreadyEnded`).
    AlreadyEnded,
    /// Ended because its parent ended or was [unwound](Context::unwind)
    /// (Go's `ReasonUnwinded`).
    Unwound,
    /// Ended by disposal (Go's `ReasonDisposed`).
    Disposed,
    /// An application-defined reason; see [`EndReason::custom`].
    Custom(Arc<dyn Any + Send + Sync>),
}

impl EndReason {
    /// A [`Custom`](EndReason::Custom) reason holding `value`.
    pub fn custom<T: Any + Send + Sync>(value: T) -> Self {
        EndReason::Custom(Arc::new(value))
    }

    /// The value of a [`Custom`](EndReason::Custom) reason, if it is a `T`.
    pub fn downcast_ref<T: Any>(&self) -> Option<&T> {
        match self {
            EndReason::Custom(value) => value.downcast_ref(),
            _ => None,
        }
    }
}

impl fmt::Debug for EndReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EndReason::Ended => f.write_str("Ended"),
            EndReason::AlreadyEnded => f.write_str("AlreadyEnded"),
            EndReason::Unwound => f.write_str("Unwound"),
            EndReason::Disposed => f.write_str("Disposed"),
            EndReason::Custom(_) => f.write_str("Custom(..)"),
        }
    }
}

/// Custom reasons are equal when they share the same value (`Arc::ptr_eq`).
impl PartialEq for EndReason {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (EndReason::Custom(a), EndReason::Custom(b)) => Arc::ptr_eq(a, b),
            (EndReason::Ended, EndReason::Ended)
            | (EndReason::AlreadyEnded, EndReason::AlreadyEnded)
            | (EndReason::Unwound, EndReason::Unwound)
            | (EndReason::Disposed, EndReason::Disposed) => true,
            _ => false,
        }
    }
}

/// Receives the lifecycle events of a [`Context`] (Go's `EndingObserver`,
/// `EndedObserver`, `ChildEndingObserver` and `ChildEndedObserver`); register one with
/// [`Context::observe`]. Every method does nothing by default: implement the ones you
/// need.
///
/// The methods run synchronously, inside [`Context::end_with`], with no lock held:
/// they may use the context (an ending context still handles callbacks; an ended one
/// fails them) and may end other contexts. For a single event, a closure is shorter:
/// [`Context::on_ending`], [`on_ended`](Context::on_ended),
/// [`on_child_ending`](Context::on_child_ending) and
/// [`on_child_ended`](Context::on_child_ended).
pub trait ContextObserver: Send + Sync + 'static {
    /// `ctx` is [ending](ContextState::Ending): its children have not ended yet.
    fn ending(&self, ctx: &Context, reason: &EndReason) {
        let _ = (ctx, reason);
    }

    /// `ctx` has [ended](ContextState::Ended): its children have ended; its scoped
    /// instances, stored values and added handlers are released next.
    fn ended(&self, ctx: &Context, reason: &EndReason) {
        let _ = (ctx, reason);
    }

    /// `child`, a child of the observed context, is ending.
    fn child_ending(&self, child: &Context, reason: &EndReason) {
        let _ = (child, reason);
    }

    /// `child`, a child of the observed context, has ended and left its
    /// [`children`](Context::children).
    fn child_ended(&self, child: &Context, reason: &EndReason) {
        let _ = (child, reason);
    }
}

#[derive(Clone, Copy)]
enum Event {
    Ending,
    Ended,
    ChildEnding,
    ChildEnded,
}

type EventFn = dyn Fn(&Context, &EndReason) + Send + Sync;

/// A closure observing one [`Event`].
struct FnObserver {
    event: Event,
    f: Box<EventFn>,
}

impl ContextObserver for FnObserver {
    fn ending(&self, ctx: &Context, reason: &EndReason) {
        if let Event::Ending = self.event {
            (self.f)(ctx, reason);
        }
    }

    fn ended(&self, ctx: &Context, reason: &EndReason) {
        if let Event::Ended = self.event {
            (self.f)(ctx, reason);
        }
    }

    fn child_ending(&self, child: &Context, reason: &EndReason) {
        if let Event::ChildEnding = self.event {
            (self.f)(child, reason);
        }
    }

    fn child_ended(&self, child: &Context, reason: &EndReason) {
        if let Event::ChildEnded = self.event {
            (self.f)(child, reason);
        }
    }
}

impl Event {
    fn send(self, observer: &dyn ContextObserver, ctx: &Context, reason: &EndReason) {
        match self {
            Event::Ending => observer.ending(ctx, reason),
            Event::Ended => observer.ended(ctx, reason),
            Event::ChildEnding => observer.child_ending(ctx, reason),
            Event::ChildEnded => observer.child_ended(ctx, reason),
        }
    }
}

type Observers = Vec<(u64, Arc<dyn ContextObserver>)>;

/// Keeps an observer registered with [`Context::observe`] (or
/// [`ContextualBase::observe`](crate::ContextualBase::observe)): dropping it (or calling
/// [`unsubscribe`](Subscription::unsubscribe)) removes the observer (Go returns a
/// `Disposable`). [`detach`](Subscription::detach) keeps the observer for the life
/// of what it observes instead.
#[must_use = "dropping a Subscription unsubscribes the observer; call detach() to keep it"]
pub struct Subscription {
    unsubscribe: Option<Box<dyn FnOnce() + Send + Sync>>,
}

impl Subscription {
    pub(crate) fn inert() -> Self {
        Subscription { unsubscribe: None }
    }

    pub(crate) fn new(unsubscribe: impl FnOnce() + Send + Sync + 'static) -> Self {
        Subscription {
            unsubscribe: Some(Box::new(unsubscribe)),
        }
    }

    /// Removes the observer now; same as dropping the subscription.
    pub fn unsubscribe(self) {}

    /// Keeps the observer, without holding the subscription.
    pub fn detach(mut self) {
        self.unsubscribe = None;
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(unsubscribe) = self.unsubscribe.take() {
            unsubscribe();
        }
    }
}

impl fmt::Debug for Subscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Subscription")
            .field("active", &self.unsubscribe.is_some())
            .finish()
    }
}

/// Removes observer `id` from `observers` (dropping it outside the lock: its Drop may
/// use what it observed).
pub(crate) fn remove_observer<O: ?Sized>(observers: &Mutex<Vec<(u64, Arc<O>)>>, id: u64) {
    let removed = {
        let mut observers = lock(observers);
        observers
            .iter()
            .position(|(i, _)| *i == id)
            .map(|i| observers.remove(i))
    };
    drop(removed);
}

/// Something released deterministically (Go's `miruken.Disposable`).
///
/// A `scoped` or `rooted` instance declared with `#[handler(scoped, disposable)]` (or
/// [`Binding::disposable`](crate::Binding::disposable)) is disposed when its context
/// ends, in reverse creation order, so an instance is disposed before the ones it was
/// built from. `dispose` runs synchronously inside [`Context::end_with`], once.
pub trait Disposable: Send + Sync {
    /// Releases what the value holds.
    fn dispose(&self);
}

/// An instance cached by a scoped binding that needs work when its context ends:
/// disposal and, for a [`Contextual`](crate::Contextual), its context cleared.
pub(crate) struct Managed {
    id: u64,
    cell: (usize, Key),
    instance: Instance,
    dispose: Option<fn(&Instance)>,
    contextual: Option<(Box<dyn DynContextual>, Subscription)>,
}

impl Managed {
    /// Go's order: stop watching the contextual, dispose, clear its context.
    fn release(self) {
        let Managed {
            instance,
            dispose,
            contextual,
            ..
        } = self;
        let contextual = contextual.map(|(c, subscription)| {
            drop(subscription);
            c
        });
        if let Some(dispose) = dispose {
            dispose(&instance);
        }
        if let Some(contextual) = contextual {
            contextual.set_context(None);
        }
    }
}

/// Watches a managed [`Contextual`](crate::Contextual): clearing its context releases
/// it from the scope, moving it to another context is a programming error.
struct Manager {
    scope: Weak<Scope>,
    id: u64,
}

impl ContextualObserver for Manager {
    fn changing(
        &self,
        _: &(dyn Any + Send + Sync),
        old: Option<&Context>,
        new: &mut Option<Context>,
    ) {
        if old == new.as_ref() {
            return;
        }
        assert!(new.is_none(), "managed instances cannot change context");
        if let Some(scope) = self.scope.upgrade() {
            let managed = {
                let mut managed = lock(&scope.managed);
                managed
                    .iter()
                    .position(|m| m.id == self.id)
                    .map(|i| managed.remove(i))
            };
            if let Some(managed) = managed {
                let cell = lock(&scope.cache).remove(&managed.cell);
                drop(cell);
                let Managed {
                    instance, dispose, ..
                } = managed;
                // The subscription (and so this observer) goes with `managed`; the
                // context is being cleared by the caller.
                if let Some(dispose) = dispose {
                    dispose(&instance);
                }
            }
        }
    }
}

/// The state behind one [`Context`]: `scoped` instances and stored values.
pub(crate) struct Scope {
    parent: Option<Arc<Scope>>,
    values: Mutex<Vec<(Key, Instance)>>,
    /// Handler instances added with [`Context::add_handler`].
    handlers: HandlerList,
    /// Scoped binding caches, keyed by binding address (bindings live as long as the
    /// registry, which every scope keeps alive through its composer) and requested key
    /// (one binding answers many keys when it is an open provider).
    cache: Mutex<ScopedCache>,
    children: Mutex<Vec<Weak<Scope>>>,
    /// The state; Active → Ending and Ending → Ended change with `observers` locked,
    /// so an observer is either registered in time for the event or told at once.
    state: AtomicU8,
    reason: Mutex<Option<EndReason>>,
    observers: Mutex<Observers>,
    next_observer: AtomicU64,
    /// Cached instances to dispose or detach when the scope ends, in creation order.
    managed: Mutex<Vec<Managed>>,
    /// The bootstraps to shut down when the (root) scope ends.
    running: Mutex<Option<Running>>,
    /// The waits for cached instances being built, shared with the root.
    waits: Arc<WaitGraph>,
}

impl Scope {
    pub(crate) fn new_root() -> Arc<Scope> {
        Arc::new(Scope {
            parent: None,
            values: Mutex::new(Vec::new()),
            handlers: HandlerList::of_root(),
            cache: Mutex::new(HashMap::new()),
            children: Mutex::new(Vec::new()),
            state: AtomicU8::new(ContextState::ACTIVE),
            reason: Mutex::new(None),
            observers: Mutex::new(Vec::new()),
            next_observer: AtomicU64::new(1),
            managed: Mutex::new(Vec::new()),
            running: Mutex::new(None),
            waits: Arc::default(),
        })
    }

    fn child(self: &Arc<Self>) -> Arc<Scope> {
        let ended = self.state() != ContextState::Active;
        let child = Arc::new(Scope {
            parent: Some(self.clone()),
            values: Mutex::new(Vec::new()),
            handlers: HandlerList::new(),
            cache: Mutex::new(HashMap::new()),
            children: Mutex::new(Vec::new()),
            state: AtomicU8::new(if ended {
                ContextState::ENDED
            } else {
                ContextState::ACTIVE
            }),
            reason: Mutex::new(ended.then_some(EndReason::AlreadyEnded)),
            observers: Mutex::new(Vec::new()),
            next_observer: AtomicU64::new(1),
            managed: Mutex::new(Vec::new()),
            running: Mutex::new(None),
            waits: self.waits.clone(),
        });
        if !ended {
            let mut children = lock(&self.children);
            children.retain(|c| c.strong_count() > 0);
            children.push(Arc::downgrade(&child));
        }
        child
    }

    /// The live children, in creation order.
    fn children(&self) -> Vec<Arc<Scope>> {
        lock(&self.children)
            .iter()
            .filter_map(Weak::upgrade)
            .collect()
    }

    /// Whether this is the root scope (it has no parent).
    pub(crate) fn is_root(&self) -> bool {
        self.parent.is_none()
    }

    /// This scope and its ancestors, nearest first.
    pub(crate) fn lineage(&self) -> impl Iterator<Item = &Scope> {
        std::iter::successors(Some(self), |scope| scope.parent.as_deref())
    }

    /// Whether the scope is active (neither ending nor ended).
    pub(crate) fn is_active(&self) -> bool {
        self.state() == ContextState::Active
    }

    /// The top of this scope's chain (itself when it has no parent).
    pub(crate) fn root(self: &Arc<Self>) -> Arc<Scope> {
        let mut scope = self;
        while let Some(parent) = &scope.parent {
            scope = parent;
        }
        scope.clone()
    }

    fn state(&self) -> ContextState {
        ContextState::from_u8(self.state.load(Ordering::Acquire))
    }

    pub(crate) fn is_ended(&self) -> bool {
        self.state() == ContextState::Ended
    }

    pub(crate) fn waits(&self) -> &WaitGraph {
        &self.waits
    }

    /// The cache cell for a scoped binding in this scope.
    pub(crate) fn cell(&self, binding: usize, key: &Key) -> InstanceCell {
        lock(&self.cache)
            .entry((binding, key.clone()))
            .or_default()
            .clone()
    }

    /// Replaces (or adds) the value stored under `key` in this scope.
    pub(crate) fn put(&self, key: Key, instance: Instance) {
        let mut values = lock(&self.values);
        values.retain(|(k, _)| k != &key);
        values.push((key, instance));
    }

    /// Removes values stored under `key` in this scope; whether any were.
    pub(crate) fn remove(&self, key: &Key) -> bool {
        let mut values = lock(&self.values);
        let before = values.len();
        values.retain(|(k, _)| k != key);
        values.len() != before
    }

    /// The nearest value stored under `key` in this scope or an ancestor.
    pub(crate) fn get(&self, key: &Key) -> Option<Instance> {
        let mut scope = Some(self);
        while let Some(s) = scope {
            if let Some((_, i)) = lock(&s.values).iter().rev().find(|(k, _)| k == key) {
                return Some(i.clone());
            }
            scope = s.parent.as_deref();
        }
        None
    }

    /// The handlers added to this scope.
    pub(crate) fn added(&self) -> &HandlerList {
        &self.handlers
    }

    /// Whether handlers were added to this scope or, if `stored`, it holds values.
    pub(crate) fn has_own(&self, stored: bool) -> bool {
        (stored && !lock(&self.values).is_empty()) || self.handlers.has_added()
    }

    /// Offers the values stored in this scope: those stored under the callback's key, and
    /// those whose type declares an [`Upcast`](crate::Upcast) to it (Go's implied
    /// resolution), upcast.
    pub(crate) fn provide_own(
        &self,
        cb: &mut Callback<'_>,
        greedy: bool,
        upcasts: &Upcasts,
    ) -> HandleResult {
        let mut result = HandleResult::NOT_HANDLED;
        if !cb.constraints().is_empty() {
            return result;
        }
        let matches: Vec<Instance> = lock(&self.values)
            .iter()
            .filter_map(|(key, i)| {
                if key == cb.key() {
                    Some(i.clone())
                } else if upcasts.is_assignable(key, cb.key()) {
                    upcasts.cast_instance(i, cb.key())
                } else {
                    None
                }
            })
            .collect();
        for instance in matches {
            if result.is_handled() && !greedy {
                break;
            }
            if cb.receive(Outcome::Value(instance)) {
                result = result.or(HandleResult::HANDLED);
            }
        }
        result
    }

    fn observers(&self) -> Vec<Arc<dyn ContextObserver>> {
        lock(&self.observers)
            .iter()
            .map(|(_, o)| o.clone())
            .collect()
    }

    /// Takes charge of `instance`, just cached under `cell` by a scoped binding with
    /// `hooks`: a [`Contextual`](crate::Contextual) gets `ctx` (this scope's context)
    /// and is watched; both kinds are released when the scope ends.
    pub(crate) fn manage(
        self: &Arc<Self>,
        ctx: &Context,
        cell: (usize, Key),
        instance: &Instance,
        hooks: ScopedHooks,
    ) {
        let id = self.next_observer.fetch_add(1, Ordering::Relaxed);
        let contextual = hooks.contextual.and_then(|hook| hook(instance)).map(|c| {
            c.set_context(Some(ctx));
            let subscription = c.base().observe(Manager {
                scope: Arc::downgrade(self),
                id,
            });
            (c, subscription)
        });
        lock(&self.managed).push(Managed {
            id,
            cell,
            instance: instance.clone(),
            dispose: hooks.dispose,
            contextual,
        });
    }

    /// Keeps the started bootstraps until the scope ends.
    pub(crate) fn set_running(&self, running: Running) {
        *lock(&self.running) = Some(running);
    }

    /// Takes the started bootstraps, to shut them down once.
    pub(crate) fn take_running(&self) -> Option<Running> {
        lock(&self.running).take()
    }

    /// Disposes the managed instances, most recent first.
    fn release_managed(&self) {
        let managed = std::mem::take(&mut *lock(&self.managed));
        for m in managed.into_iter().rev() {
            m.release();
        }
    }

    /// Releases what the scope holds once it has ended.
    fn release(&self) {
        self.release_managed();
        lock(&self.children).clear();
        // Drop the instances outside the locks: their Drop impls may use the context.
        let observers = std::mem::take(&mut *lock(&self.observers));
        let values = std::mem::take(&mut *lock(&self.values));
        let handlers = self.handlers.take();
        let cache = std::mem::take(&mut *lock(&self.cache));
        drop(observers);
        drop(values);
        drop(handlers);
        drop(cache);
    }
}

/// A scope dropped without being ended still disposes its managed instances.
impl Drop for Scope {
    fn drop(&mut self) {
        self.release_managed();
    }
}

/// What a scoped binding asks of the scope for the instances it caches; see
/// [`Binding::disposable`](crate::Binding::disposable) and
/// [`Binding::contextual`](crate::Binding::contextual).
#[derive(Clone, Copy, Default)]
pub(crate) struct ScopedHooks {
    pub(crate) dispose: Option<fn(&Instance)>,
    pub(crate) contextual: Option<ContextualHook>,
}

impl ScopedHooks {
    pub(crate) fn is_empty(&self) -> bool {
        self.dispose.is_none() && self.contextual.is_none()
    }
}

/// A scope in the handler graph (Go's `context.Context`). Dereferences to its
/// [`Composer`].
///
/// [`Setup::build`](crate::Setup::build) creates the root context; [`child`](Context::child)
/// creates nested ones, for example one per request. All contexts share the
/// registered handlers, but each has its own:
///
/// - `scoped` instances (`#[handler(scoped)]`, `#[provides(scoped)]`,
///   `#[constructor(scoped)]`): one per context, shared by everything resolved
///   through it;
/// - stored values ([`store`](Context::store)) and added handlers
///   ([`add_handler`](Context::add_handler)): visible to the context and its
///   descendants, never to its parent or siblings.
///
/// `rooted` instances (`#[handler(rooted)]`, ..) are scoped too, but always cached in
/// the root context, so every child shares the root's instance.
///
/// Scoped instances, stored values and added handlers are released when the context is
/// [ended](Context::end) or its last clone is dropped. Ending a context also ends its
/// descendants. Ending disposes the [`Disposable`] scoped instances (most recent first)
/// and clears the context of [`Contextual`](crate::Contextual) ones, then drops the
/// cache, so a scoped instance that holds its own `Context` is freed too; without
/// `end()` such an instance keeps the context alive.
///
/// A context moves from [`ContextState::Active`] through `Ending` to `Ended`
/// ([`state`](Context::state)). It knows its [`parent`](Context::parent),
/// [`root`](Context::root) and live [`children`](Context::children); a parent holds its
/// children weakly, so a child whose last clone is dropped is no longer listed.
///
/// Two `Context` values are equal when they are the same context.
#[derive(Clone)]
pub struct Context {
    composer: Composer,
}

impl Context {
    pub(crate) fn from_composer(composer: Composer) -> Self {
        Context { composer }
    }

    /// A child context sharing this context's handlers and stored values.
    pub fn child(&self) -> Context {
        Context {
            composer: self.composer.with_scope(self.composer.scope().child()),
        }
    }

    /// The parent context, if any.
    pub fn parent(&self) -> Option<Context> {
        self.composer
            .scope()
            .parent
            .clone()
            .map(|scope| self.at(scope))
    }

    /// The top of this context's tree: itself when it has no parent (Go's `Root`).
    pub fn root(&self) -> Context {
        self.at(self.composer.scope().root())
    }

    /// The live children of this context, in creation order (Go's `Children`). An
    /// ended child, or one whose last clone was dropped, is not listed.
    pub fn children(&self) -> Vec<Context> {
        self.composer
            .scope()
            .children()
            .into_iter()
            .map(|scope| self.at(scope))
            .collect()
    }

    /// Whether this context has live [`children`](Context::children) (Go's
    /// `HasChildren`).
    pub fn has_children(&self) -> bool {
        !self.composer.scope().children().is_empty()
    }

    fn at(&self, scope: Arc<Scope>) -> Context {
        Context {
            composer: self.composer.with_scope(scope),
        }
    }

    /// Offers `cb` to the contexts on `axis`, then the registered handlers (Go's
    /// `Context.HandleAxis`); the same as `self.axis(axis).handle(cb, greedy)`.
    /// See [`Composer::axis`].
    pub async fn handle_axis(
        &self,
        axis: crate::TraversingAxis,
        cb: &mut Callback<'_>,
        greedy: bool,
    ) -> HandleResult {
        self.composer.axis(axis).handle(cb, greedy).await
    }

    /// Makes `value` resolvable (as `T`) from this context and its descendants
    /// (Go's `context.Store`).
    ///
    /// On a child it comes before what the parent and the [`Setup`](crate::Setup) provide.
    /// On a root context the registered providers come first, as in Go. To replace one
    /// there, use [`Setup::with`](crate::Setup::with),
    /// [`insert_handler(0, ..)`](Context::insert_handler) or a [`child`](Context::child).
    pub fn store<T: Send + Sync + 'static>(&self, value: T) {
        self.store_shared(Arc::new(value));
    }

    /// Like [`store`](Context::store) for a value already in an `Arc`; `T` may be a
    /// trait object.
    pub fn store_shared<T: ?Sized + Send + Sync + 'static>(&self, value: Arc<T>) {
        lock(&self.composer.scope().values).push((Key::of::<T>(), Instance::of(value)));
    }

    /// Adds a handler instance to this context (Go's `context.AddHandlers`). Its
    /// `#[handles]`, `#[provides]` and other bindings answer callbacks sent through
    /// this context and its descendants, never its parent or siblings. It is released when
    /// the context ends.
    ///
    /// The handlers of the nearest context come first. The registered handlers are the
    /// first of the root's, so they come after those added to a child and before those
    /// added to the root; [`insert_handler`](Context::insert_handler) at `0` goes before them.
    ///
    /// A `single` that resolves a value from it fails with [`Error::Captive`], as for
    /// stored values.
    pub fn add_handler<T: Describe>(&self, handler: T) {
        self.add_shared_handler(Arc::new(handler));
    }

    /// Like [`add_handler`](Context::add_handler) for a handler already in an `Arc`.
    pub fn add_shared_handler<T: Describe>(&self, handler: Arc<T>) {
        self.composer
            .scope()
            .handlers
            .append(HandlerInstance::shared(handler));
    }

    /// Adds a handler at `index` in this context's [`handlers`](Context::handlers), `0`
    /// being the first tried (Go's `InsertHandlers`); an index past the end appends.
    ///
    /// The registered handlers are the first of a root context's list. There, `0` puts the
    /// handler before them, which overrides them, and `1` right after them.
    ///
    /// ```
    /// use miruken::{block_on, handles, Setup};
    ///
    /// struct Ping;
    ///
    /// #[handles]
    /// fn registered(_: &Ping) -> &'static str {
    ///     "registered"
    /// }
    ///
    /// #[handles]
    /// fn other(_: &Ping) -> &'static str {
    ///     "other"
    /// }
    ///
    /// let ctx = Setup::new().handler::<registered>().build();
    /// ctx.add_handler(other {});
    /// assert_eq!(block_on(ctx.request::<&str>(&Ping))?, "registered");
    /// ctx.insert_handler(0, other {});
    /// assert_eq!(block_on(ctx.request::<&str>(&Ping))?, "other");
    /// # Ok::<(), miruken::Error>(())
    /// ```
    pub fn insert_handler(&self, index: usize, handler: impl Into<HandlerInstance>) {
        self.composer.scope().handlers.insert(index, handler);
    }

    /// Removes the handlers of type `T` added to this context; whether there was
    /// one (Go's `RemoveHandlers`). Child contexts no longer see them either.
    pub fn remove_handler<T: 'static>(&self) -> bool {
        self.composer.scope().handlers.remove::<T>()
    }

    /// The handlers added to this context (not its ancestors), as a shared
    /// [`HandlerList`]: changing it changes the context (Go's `Context` embedding
    /// `MutableHandlers`). The list of a root context also has an entry for the registered
    /// handlers ([`HandlerInstance::is_registry`]), the first unless others are inserted
    /// before it. It can't be removed.
    pub fn handlers(&self) -> HandlerList {
        self.composer.scope().handlers.clone()
    }

    /// Ends this context and its descendants: their scoped instances and stored
    /// values are released, and further callbacks fail. Same as
    /// [`end_with(EndReason::Ended)`](Context::end_with).
    ///
    /// To end an application started with [`Setup::start`](crate::Setup::start), await
    /// [`shutdown`](Context::shutdown) instead.
    pub fn end(&self) {
        self.end_with(EndReason::Ended);
    }

    /// Ends this context for [`EndReason::Disposed`] (Go's `Dispose`).
    pub fn dispose(&self) {
        self.end_with(EndReason::Disposed);
    }

    /// Ends this context for `reason` (Go's `End`): it becomes
    /// [`Ending`](ContextState::Ending), ends its children (most recent first, for
    /// [`EndReason::Unwound`]), becomes [`Ended`](ContextState::Ended) and releases its
    /// scoped instances, stored values and added handlers. It leaves its parent's
    /// [`children`](Context::children). Does nothing if it is not active.
    ///
    /// [Observers](Context::observe) are told as it goes: the parent's `child_ending`
    /// and this context's `ending` before the children end, the parent's
    /// `child_ended` and this context's `ended` after.
    pub fn end_with(&self, reason: EndReason) {
        let scope = self.composer.scope();
        let observers = {
            let observers = lock(&scope.observers);
            if scope
                .state
                .compare_exchange(
                    ContextState::ACTIVE,
                    ContextState::ENDING,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                )
                .is_err()
            {
                return;
            }
            *lock(&scope.reason) = Some(reason.clone());
            observers.iter().map(|(_, o)| o.clone()).collect::<Vec<_>>()
        };
        let parent = self.parent();
        if let Some(parent) = &parent {
            parent.notify(Event::ChildEnding, self, &reason);
        }
        for observer in &observers {
            observer.ending(self, &reason);
        }
        drop(observers);
        self.unwind_with(&EndReason::Unwound);
        let observers = {
            let mut observers = lock(&scope.observers);
            scope.state.store(ContextState::ENDED, Ordering::Release);
            std::mem::take(&mut *observers)
        };
        if let Some(parent) = &parent {
            let me = Arc::as_ptr(scope);
            lock(&parent.composer.scope().children)
                .retain(|c| c.as_ptr() != me && c.strong_count() > 0);
            parent.notify(Event::ChildEnded, self, &reason);
        }
        for (_, observer) in &observers {
            observer.ended(self, &reason);
        }
        drop(observers);
        // Before the release: bootstraps may use scoped instances.
        if let Some(running) = scope.take_running() {
            running.shutdown_now();
        }
        scope.release();
    }

    /// Sends `event` about `ctx` (a child) to this context's observers.
    fn notify(&self, event: Event, ctx: &Context, reason: &EndReason) {
        for observer in self.composer.scope().observers() {
            event.send(observer.as_ref(), ctx, reason);
        }
    }

    fn unwind_with(&self, reason: &EndReason) {
        for child in self.children().iter().rev() {
            child.end_with(reason.clone());
        }
    }

    /// Registers `observer` for this context's lifecycle events and its children's
    /// (Go's `Observe`); it is kept until the returned [`Subscription`] is dropped
    /// or the context ends.
    ///
    /// On a context that is already [`Ending`](ContextState::Ending), `ending` is
    /// called at once with [`EndReason::AlreadyEnded`] and the observer is kept for
    /// the rest. On an [`Ended`](ContextState::Ended) one, `ended` is called at once
    /// with [`EndReason::AlreadyEnded`] and nothing is kept.
    pub fn observe(&self, observer: impl ContextObserver) -> Subscription {
        self.observe_shared(Arc::new(observer))
    }

    /// Like [`observe`](Context::observe) for an observer already in an `Arc`, e.g.
    /// one the caller keeps to read what it saw.
    pub fn observe_shared(&self, observer: Arc<dyn ContextObserver>) -> Subscription {
        let scope = self.composer.scope();
        let mut observers = lock(&scope.observers);
        let state = scope.state();
        if state == ContextState::Ended {
            drop(observers);
            observer.ended(self, &EndReason::AlreadyEnded);
            return Subscription::inert();
        }
        let id = scope.next_observer.fetch_add(1, Ordering::Relaxed);
        observers.push((id, observer.clone()));
        drop(observers);
        if state == ContextState::Ending {
            observer.ending(self, &EndReason::AlreadyEnded);
        }
        let scope = Arc::downgrade(scope);
        Subscription::new(move || {
            if let Some(scope) = scope.upgrade() {
                remove_observer(&scope.observers, id);
            }
        })
    }

    fn on(&self, event: Event, f: Box<EventFn>) -> Subscription {
        self.observe(FnObserver { event, f })
    }

    /// Calls `f` when this context starts [ending](ContextObserver::ending).
    pub fn on_ending(
        &self,
        f: impl Fn(&Context, &EndReason) + Send + Sync + 'static,
    ) -> Subscription {
        self.on(Event::Ending, Box::new(f))
    }

    /// Calls `f` when this context has [ended](ContextObserver::ended).
    pub fn on_ended(
        &self,
        f: impl Fn(&Context, &EndReason) + Send + Sync + 'static,
    ) -> Subscription {
        self.on(Event::Ended, Box::new(f))
    }

    /// Calls `f` with each child that starts [ending](ContextObserver::child_ending).
    pub fn on_child_ending(
        &self,
        f: impl Fn(&Context, &EndReason) + Send + Sync + 'static,
    ) -> Subscription {
        self.on(Event::ChildEnding, Box::new(f))
    }

    /// Calls `f` with each child that has [ended](ContextObserver::child_ended).
    pub fn on_child_ended(
        &self,
        f: impl Fn(&Context, &EndReason) + Send + Sync + 'static,
    ) -> Subscription {
        self.on(Event::ChildEnded, Box::new(f))
    }

    /// Ends every child of this context, most recent first, for
    /// [`EndReason::Unwound`], and returns this context, still active (Go's
    /// `Unwind`).
    pub fn unwind(&self) -> Context {
        self.unwind_with(&EndReason::Unwound);
        self.clone()
    }

    /// [Unwinds](Context::unwind) the [root](Context::root) and returns it (Go's
    /// `UnwindToRoot`): every context in the tree but the root ends.
    pub fn unwind_to_root(&self) -> Context {
        self.root().unwind()
    }

    /// The lifecycle state (Go's `State`).
    pub fn state(&self) -> ContextState {
        self.composer.scope().state()
    }

    /// Why this context ended; `None` while it is active.
    pub fn end_reason(&self) -> Option<EndReason> {
        lock(&self.composer.scope().reason).clone()
    }

    /// Whether the context has [ended](ContextState::Ended).
    pub fn is_ended(&self) -> bool {
        self.composer.scope().is_ended()
    }

    /// The composer for this context.
    pub fn composer(&self) -> &Composer {
        &self.composer
    }
}

/// Disposing a context [ends](Context::dispose) it.
impl Disposable for Context {
    fn dispose(&self) {
        Context::dispose(self);
    }
}

impl Deref for Context {
    type Target = Composer;

    fn deref(&self) -> &Composer {
        &self.composer
    }
}

impl PartialEq for Context {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(self.composer.scope(), other.composer.scope())
    }
}

impl Eq for Context {}

impl std::hash::Hash for Context {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        Arc::as_ptr(self.composer.scope()).hash(state);
    }
}

/// Walks the context tree; [`children`](Context::children) are the live ones.
impl crate::Traversing for Context {
    fn parent(&self) -> Option<Self> {
        Context::parent(self)
    }

    fn children(&self) -> Vec<Self> {
        Context::children(self)
    }
}

impl fmt::Debug for Context {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut depth = 0;
        let mut scope = self.composer.scope().parent.as_deref();
        while let Some(s) = scope {
            depth += 1;
            scope = s.parent.as_deref();
        }
        f.debug_struct("Context")
            .field("depth", &depth)
            .field("state", &self.state())
            .finish()
    }
}

/// Injects the context the callback is being handled in, e.g. to create a child.
impl Dependency for Context {
    async fn resolve(composer: &Composer, _: &DepSpec) -> Result<Self, Error> {
        Ok(Context {
            composer: composer.detached(),
        })
    }
}
