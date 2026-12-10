//! Transient, per-call storage (Go's `api.Stash`).
//!
//! [`post`](super::post), [`send`](super::send) and [`publish`](super::publish)
//! each put a new stash in front of the current one, so values stashed while
//! handling a message (by a filter, say) are visible to that message's handlers
//! and their dependencies, and disappear afterwards. Lookups fall back to enclosing
//! stashes and finally to the [`Context`](crate::Context), which acts as the root
//! stash. Stashed values are also injected as dependencies.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};

use crate::{Composer, Error, Instance, Key};

pub(crate) struct StashFrame {
    /// `None` hides the key from enclosing stashes.
    values: Mutex<HashMap<Key, Option<Instance>>>,
    parent: Option<Arc<StashFrame>>,
}

pub(crate) enum Lookup {
    Found(Instance),
    Hidden,
    Missing,
}

impl StashFrame {
    pub(crate) fn new(parent: Option<Arc<StashFrame>>) -> Arc<Self> {
        Arc::new(StashFrame {
            values: Mutex::new(HashMap::new()),
            parent,
        })
    }

    fn values(&self) -> MutexGuard<'_, HashMap<Key, Option<Instance>>> {
        self.values
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Searches this frame and its parents (nearest first).
    pub(crate) fn lookup(mut frame: Option<&StashFrame>, key: &Key) -> Lookup {
        while let Some(f) = frame {
            match f.values().get(key) {
                Some(Some(instance)) => return Lookup::Found(instance.clone()),
                Some(None) => return Lookup::Hidden,
                None => frame = f.parent.as_deref(),
            }
        }
        Lookup::Missing
    }
}

fn get_key(composer: &Composer, key: &Key) -> Option<Instance> {
    match StashFrame::lookup(composer.stash_frame().map(|f| &**f), key) {
        Lookup::Found(instance) => Some(instance),
        Lookup::Hidden => None,
        Lookup::Missing => composer.scope().get(key),
    }
}

fn put_key(composer: &Composer, key: Key, value: Option<Instance>) {
    match (composer.stash_frame(), value) {
        (Some(frame), value) => {
            frame.values().insert(key, value);
        }
        (None, Some(instance)) => composer.scope().put(key, instance),
        (None, None) => {
            composer.scope().remove(&key);
        }
    }
}

/// The stash seen by a composer: [`Composer::stash`].
#[derive(Clone, Copy)]
pub struct Stash<'c> {
    composer: &'c Composer,
}

impl fmt::Debug for Stash<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stash")
            .field("call_scoped", &self.composer.stash_frame().is_some())
            .finish()
    }
}

impl Composer {
    /// The nearest stash: the current call's (inside [`post`](Composer::post) /
    /// [`send`](Composer::send) / [`publish`](Composer::publish)), else the context.
    pub fn stash(&self) -> Stash<'_> {
        Stash { composer: self }
    }
}

impl Stash<'_> {
    /// Stashes `value` as a `T` (Go's `api.StashPut`).
    pub fn put<T: Send + Sync + 'static>(&self, value: T) -> Arc<T> {
        let value = Arc::new(value);
        self.put_shared(value.clone());
        value
    }

    /// Stashes a shared value; `T` may be a trait object.
    pub fn put_shared<T: ?Sized + Send + Sync + 'static>(&self, value: Arc<T>) {
        put_key(self.composer, Key::of::<T>(), Some(Instance::of(value)));
    }

    /// The nearest stashed `T` (Go's `api.StashGet`).
    pub fn get<T: ?Sized + Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        get_key(self.composer, &Key::of::<T>())?.get::<T>()
    }

    /// Hides any `T` stashed further out, for the rest of this call (Go's
    /// `api.StashPut[T](handler, nil)`).
    pub fn hide<T: ?Sized + 'static>(&self) {
        put_key(self.composer, Key::of::<T>(), None);
    }

    /// Removes `T` from the nearest stash; returns whether it was there (Go's
    /// `api.StashDrop`).
    pub fn remove<T: ?Sized + 'static>(&self) -> bool {
        let key = Key::of::<T>();
        match self.composer.stash_frame() {
            Some(frame) => frame.values().remove(&key).is_some(),
            None => self.composer.scope().remove(&key),
        }
    }

    /// The stashed `T`, or `value` after stashing it (Go's `api.StashGetOrPut`).
    pub fn get_or_put<T: Send + Sync + 'static>(&self, value: T) -> Arc<T> {
        match self.get::<T>() {
            Some(existing) => existing,
            None => self.put(value),
        }
    }

    /// The stashed `T`, or the result of `make` after stashing it (Go's
    /// `api.StashGetOrPutFunc`).
    pub async fn get_or_put_with<T, F, Fut>(&self, make: F) -> Result<Arc<T>, Error>
    where
        T: Send + Sync + 'static,
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<T, Error>>,
    {
        match self.get::<T>() {
            Some(value) => Ok(value),
            None => Ok(self.put(make().await?)),
        }
    }
}
