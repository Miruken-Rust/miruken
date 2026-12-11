use std::collections::HashMap;
use std::fmt;
use std::ops::Deref;
use std::sync::atomic::{AtomicBool, Ordering};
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
    ended: AtomicBool,
}

impl Scope {
    pub(crate) fn new_root() -> Arc<Scope> {
        Arc::new(Scope {
            parent: None,
            values: Mutex::new(Vec::new()),
            handlers: HandlerList::new(),
            cache: Mutex::new(HashMap::new()),
            children: Mutex::new(Vec::new()),
            ended: AtomicBool::new(false),
        })
    }

    fn child(self: &Arc<Self>) -> Arc<Scope> {
        let child = Arc::new(Scope {
            parent: Some(self.clone()),
            values: Mutex::new(Vec::new()),
            handlers: HandlerList::new(),
            cache: Mutex::new(HashMap::new()),
            children: Mutex::new(Vec::new()),
            ended: AtomicBool::new(self.is_ended()),
        });
        let mut children = lock(&self.children);
        children.retain(|c| c.strong_count() > 0);
        children.push(Arc::downgrade(&child));
        child
    }

    /// The top of this scope's chain (itself when it has no parent).
    pub(crate) fn root(self: &Arc<Self>) -> Arc<Scope> {
        let mut scope = self;
        while let Some(parent) = &scope.parent {
            scope = parent;
        }
        scope.clone()
    }

    pub(crate) fn is_ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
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

    fn end(&self) {
        if self.ended.swap(true, Ordering::AcqRel) {
            return;
        }
        let children = std::mem::take(&mut *lock(&self.children));
        for child in children.iter().filter_map(Weak::upgrade) {
            child.end();
        }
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
        self.composer.scope().parent.clone().map(|scope| Context {
            composer: self.composer.with_scope(scope),
        })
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
    /// values are released, and further callbacks fail.
    pub fn end(&self) {
        self.composer.scope().end();
    }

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
            .field("ended", &self.is_ended())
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
