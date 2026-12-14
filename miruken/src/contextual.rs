//! Objects bound to a context (Go's `context.Contextual` and `ContextualBase`).

use std::any::Any;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::context::{remove_observer, Subscription};
use crate::{Context, Describe, HandlerInstance, Instance};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Hears about the context of a [`Contextual`] changing (Go's `ChangingObserver` and
/// `ChangedObserver`); register one with [`ContextualBase::observe`]. Both methods do
/// nothing by default.
///
/// `contextual` is the object whose context changes (downcast it to its type). The
/// methods run synchronously inside [`ContextualBase::change_context`], with no lock
/// held, but they must not change the same object's context again.
pub trait ContextualObserver: Send + Sync + 'static {
    /// The context is about to change from `old` to `new`; the observer may replace
    /// `new`.
    fn changing(
        &self,
        contextual: &(dyn Any + Send + Sync),
        old: Option<&Context>,
        new: &mut Option<Context>,
    ) {
        let _ = (contextual, old, new);
    }

    /// The context changed from `old` to `new`.
    fn changed(
        &self,
        contextual: &(dyn Any + Send + Sync),
        old: Option<&Context>,
        new: Option<&Context>,
    ) {
        let _ = (contextual, old, new);
    }
}

type Observers = Vec<(u64, Arc<dyn ContextualObserver>)>;

#[derive(Default)]
struct Inner {
    ctx: Mutex<Option<Context>>,
    /// Serializes [`ContextualBase::change_context`].
    changing: Mutex<()>,
    observers: Mutex<Observers>,
    next_observer: AtomicU64,
}

/// The state of a [`Contextual`] object, embedded as a field (Go's `ContextualBase`):
/// its current context and its observers. Every method takes `&self`.
///
/// Setting a context [inserts](Context::insert_handler) the object first among that
/// context's handlers (it answers callbacks there and in descendants); clearing it or
/// moving it removes it. The object and its context then hold each other until the
/// context is cleared or ended.
#[derive(Default)]
pub struct ContextualBase {
    inner: Arc<Inner>,
}

impl ContextualBase {
    /// No context, no observers.
    pub fn new() -> Self {
        Self::default()
    }

    /// The current context (Go's `Context`), if any.
    pub fn context(&self) -> Option<Context> {
        lock(&self.inner.ctx).clone()
    }

    /// Moves `owner`, the object embedding this base, to `ctx` (Go's
    /// `ChangeContext`): observers hear `changing` (and may replace `ctx`), `owner`
    /// leaves the old context's handlers and goes first among the new one's, then
    /// observers hear `changed`. Nothing happens when `ctx` is the current context.
    ///
    /// # Panics
    ///
    /// When `owner` is a scoped or rooted instance its context manages, moving it to
    /// another context panics with "managed instances cannot change context"
    /// (clearing it is allowed: the instance is disposed and leaves the cache).
    pub fn change_context<T: Describe>(&self, owner: &Arc<T>, ctx: Option<&Context>) {
        let _changing = lock(&self.inner.changing);
        let old = self.context();
        if old.as_ref() == ctx {
            return;
        }
        let mut new = ctx.cloned();
        let observers: Vec<_> = lock(&self.inner.observers)
            .iter()
            .map(|(_, o)| o.clone())
            .collect();
        let contextual: &(dyn Any + Send + Sync) = owner.as_ref();
        for observer in &observers {
            observer.changing(contextual, old.as_ref(), &mut new);
        }
        if let Some(old) = &old {
            old.handlers().remove_instance(owner);
        }
        *lock(&self.inner.ctx) = new.clone();
        if let Some(new) = &new {
            new.insert_handler(0, HandlerInstance::shared(owner.clone()));
        }
        for observer in &observers {
            observer.changed(contextual, old.as_ref(), new.as_ref());
        }
    }

    /// Ends the current context, if any (Go's `EndContext`).
    pub fn end_context(&self) {
        if let Some(ctx) = self.context() {
            ctx.end();
        }
    }

    /// Registers `observer` for context changes (Go's `Observe`) until the returned
    /// [`Subscription`] is dropped.
    pub fn observe(&self, observer: impl ContextualObserver) -> Subscription {
        self.observe_shared(Arc::new(observer))
    }

    /// Like [`observe`](Self::observe) for an observer already in an `Arc`, e.g. one
    /// the caller keeps to read what it saw.
    pub fn observe_shared(&self, observer: Arc<dyn ContextualObserver>) -> Subscription {
        let id = self.inner.next_observer.fetch_add(1, Ordering::Relaxed);
        lock(&self.inner.observers).push((id, observer));
        let inner = Arc::downgrade(&self.inner);
        Subscription::new(move || {
            if let Some(inner) = inner.upgrade() {
                remove_observer(&inner.observers, id);
            }
        })
    }
}

impl fmt::Debug for ContextualBase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContextualBase")
            .field("context", &self.context())
            .finish_non_exhaustive()
    }
}

/// An object bound to a [`Context`] (Go's `context.Contextual`): it embeds a
/// [`ContextualBase`] and returns it from [`contextual`](Contextual::contextual).
///
/// Declared with `#[handler(scoped, contextual)]` (or `rooted`), each instance the
/// context caches is given that context when it is created and is first among its
/// handlers; when the context ends it is disposed (if also `disposable`) and its
/// context is cleared. Clearing the context by hand releases it from the cache, so
/// the next resolution builds another; moving it to another context panics.
///
/// ```
/// use std::sync::Arc;
/// use miruken::{block_on, handler, Contextual, ContextualBase, Setup};
///
/// #[derive(Default)]
/// struct Session {
///     base: ContextualBase,
/// }
///
/// #[handler(scoped, contextual)]
/// impl Session {}
///
/// impl Contextual for Session {
///     fn contextual(&self) -> &ContextualBase {
///         &self.base
///     }
/// }
///
/// let root = Setup::new().handler::<Session>().build();
/// let session = block_on(root.require::<Session>())?;
/// assert_eq!(session.context(), Some(root.clone()));
/// root.end();
/// assert!(session.context().is_none());
/// # Ok::<(), miruken::Error>(())
/// ```
pub trait Contextual: Send + Sync + 'static {
    /// The embedded state.
    fn contextual(&self) -> &ContextualBase;

    /// The current context (Go's `Context`).
    fn context(&self) -> Option<Context> {
        self.contextual().context()
    }

    /// Moves this object to `ctx`, or clears its context (Go's `SetContext`); see
    /// [`ContextualBase::change_context`].
    ///
    /// # Panics
    ///
    /// Moving a managed (scoped or rooted) instance to another context; see
    /// [`ContextualBase::change_context`].
    fn set_context(self: &Arc<Self>, ctx: Option<&Context>)
    where
        Self: Sized + Describe,
    {
        self.contextual().change_context(self, ctx);
    }

    /// Ends the current context, if any (Go's `EndContext`).
    fn end_context(&self) {
        self.contextual().end_context();
    }
}

/// A [`Contextual`] instance, type-erased for the scope that manages it.
pub(crate) trait DynContextual: Send + Sync {
    fn base(&self) -> &ContextualBase;
    fn set_context(&self, ctx: Option<&Context>);
}

struct Owned<T>(Arc<T>);

impl<T: Contextual + Describe> DynContextual for Owned<T> {
    fn base(&self) -> &ContextualBase {
        self.0.contextual()
    }

    fn set_context(&self, ctx: Option<&Context>) {
        self.0.set_context(ctx);
    }
}

pub(crate) type ContextualHook = fn(&Instance) -> Option<Box<dyn DynContextual>>;

pub(crate) fn contextual_hook<T: Contextual + Describe>(
    instance: &Instance,
) -> Option<Box<dyn DynContextual>> {
    instance
        .get::<T>()
        .map(|t| Box::new(Owned(t)) as Box<dyn DynContextual>)
}
