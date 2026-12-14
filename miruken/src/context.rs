use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::ops::Deref;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

use crate::rt::InstanceCell;
use crate::upcast::Upcasts;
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
    state: AtomicU8,
    reason: Mutex<Option<EndReason>>,
}

impl Scope {
    pub(crate) fn new_root() -> Arc<Scope> {
        Arc::new(Scope {
            parent: None,
            values: Mutex::new(Vec::new()),
            handlers: HandlerList::new(),
            cache: Mutex::new(HashMap::new()),
            children: Mutex::new(Vec::new()),
            state: AtomicU8::new(ContextState::ACTIVE),
            reason: Mutex::new(None),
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

    /// Handlers added to this scope and its ancestors, nearest scope first (in the
    /// order they were added within a scope).
    pub(crate) fn handlers(&self) -> Vec<HandlerInstance> {
        let mut all = Vec::new();
        let mut scope = Some(self);
        while let Some(s) = scope {
            all.extend(s.handlers.handlers());
            scope = s.parent.as_deref();
        }
        all
    }

    /// Offers values stored in this scope and its ancestors (nearest first): those
    /// stored under the callback's key, and those whose type declares an
    /// [`Upcast`](crate::Upcast) to it (Go's implied resolution), upcast.
    pub(crate) fn provide_stored(
        &self,
        cb: &mut Callback<'_>,
        greedy: bool,
        upcasts: &Upcasts,
    ) -> HandleResult {
        let mut result = HandleResult::NOT_HANDLED;
        if !cb.constraints().is_empty() {
            return result;
        }
        let mut scope = Some(self);
        while let Some(s) = scope {
            let matches: Vec<Instance> = lock(&s.values)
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
                    return result;
                }
                if cb.receive(Outcome::Value(instance)) {
                    result = result.or(HandleResult::HANDLED);
                }
            }
            scope = s.parent.as_deref();
        }
        result
    }

    /// Ends the children, the most recent first (Go's `Unwind`).
    fn unwind(&self, reason: &EndReason) {
        for child in self.children().iter().rev() {
            child.end(reason.clone());
        }
    }

    /// Go's `End`: Active → Ending, unwind the children, → Ended, then release
    /// what the scope holds. Does nothing unless active.
    fn end(self: &Arc<Self>, reason: EndReason) {
        if self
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
        *lock(&self.reason) = Some(reason);
        self.unwind(&EndReason::Unwound);
        self.state.store(ContextState::ENDED, Ordering::Release);
        if let Some(parent) = &self.parent {
            let me = Arc::as_ptr(self);
            lock(&parent.children).retain(|c| c.as_ptr() != me && c.strong_count() > 0);
        }
        lock(&self.children).clear();
        // Drop the instances outside the locks: their Drop impls may use the context.
        let values = std::mem::take(&mut *lock(&self.values));
        let handlers = self.handlers.take();
        let cache = std::mem::take(&mut *lock(&self.cache));
        drop(values);
        drop(handlers);
        drop(cache);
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
/// descendants. A scoped instance that keeps its own `Context` alive is a reference
/// cycle: call `end()` to break it.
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

    /// Makes `value` resolvable (as `T`) from this context and its descendants
    /// (Go's `context.Store`).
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
    /// this context and its descendants, never its parent or siblings, ahead of the
    /// registered handlers. It is released when the context ends.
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

    /// Adds a handler at `index` among this context's added handlers, `0` being
    /// the first tried (Go's `InsertHandlers`); an index past the end appends.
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
    /// `MutableHandlers`).
    pub fn handlers(&self) -> HandlerList {
        self.composer.scope().handlers.clone()
    }

    /// Ends this context and its descendants: their scoped instances and stored
    /// values are released, and further callbacks fail. Same as
    /// [`end_with(EndReason::Ended)`](Context::end_with).
    pub fn end(&self) {
        self.end_with(EndReason::Ended);
    }

    /// Ends this context for `reason` (Go's `End`): it becomes
    /// [`Ending`](ContextState::Ending), ends its children (most recent first, for
    /// [`EndReason::Unwound`]), becomes [`Ended`](ContextState::Ended) and releases its
    /// scoped instances, stored values and added handlers. It leaves its parent's
    /// [`children`](Context::children). Does nothing if it is not active.
    pub fn end_with(&self, reason: EndReason) {
        self.composer.scope().end(reason);
    }

    /// Ends every child of this context, most recent first, for
    /// [`EndReason::Unwound`], and returns this context, still active (Go's
    /// `Unwind`).
    pub fn unwind(&self) -> Context {
        self.composer.scope().unwind(&EndReason::Unwound);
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
