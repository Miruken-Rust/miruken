//! Batching (Go's `miruken.Batch`, `GetBatch`, `CompleteBatch`, `NoBatch`).

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};

use crate::{BoxFuture, Composer, Error};

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Collects work during a batch and performs it all at once when the batch completes
/// (Go's `batching` interface with `CompleteBatch`).
///
/// Handlers get the batch's batcher with [`Composer::batcher`]; it is created on first
/// use (with `Default`) and shared by everything in the batch. Batcher methods usually
/// record the request and return a [`Deferred`] that `complete` settles.
pub trait Batcher: Send + Sync + 'static {
    /// Flushes the collected work. `composer` is outside the batch, so callbacks sent
    /// from here are handled normally. Every batcher completes even if one fails; the
    /// batch then fails with the first error.
    fn complete<'a>(&'a self, composer: &'a Composer) -> BoxFuture<'a, Result<(), Error>>;
}

struct Entry {
    type_id: TypeId,
    typed: Arc<dyn Any + Send + Sync>,
    batcher: Arc<dyn Batcher>,
}

pub(crate) struct BatchState {
    id: u64,
    completed: AtomicBool,
    batchers: Mutex<Vec<Entry>>,
}

static NEXT_BATCH: AtomicU64 = AtomicU64::new(1);

impl BatchState {
    fn new() -> Arc<Self> {
        Arc::new(BatchState {
            id: NEXT_BATCH.fetch_add(1, Ordering::Relaxed),
            completed: AtomicBool::new(false),
            batchers: Mutex::new(Vec::new()),
        })
    }

    pub(crate) fn batcher<B: Batcher + Default>(&self) -> Option<Arc<B>> {
        if self.completed.load(Ordering::Acquire) {
            return None;
        }
        let mut batchers = lock(&self.batchers);
        if let Some(entry) = batchers.iter().find(|e| e.type_id == TypeId::of::<B>()) {
            return entry.typed.clone().downcast::<B>().ok();
        }
        let batcher = Arc::new(B::default());
        batchers.push(Entry {
            type_id: TypeId::of::<B>(),
            typed: batcher.clone(),
            batcher: batcher.clone(),
        });
        Some(batcher)
    }

    fn close(&self) -> Vec<Arc<dyn Batcher>> {
        self.completed.store(true, Ordering::Release);
        std::mem::take(&mut *lock(&self.batchers))
            .into_iter()
            .map(|e| e.batcher)
            .collect()
    }
}

thread_local! {
    /// Batches whose configure closure is being polled on this thread.
    static CONFIGURING: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

fn current_batch() -> Option<u64> {
    CONFIGURING.with(|c| c.borrow().last().copied())
}

fn is_configuring(id: u64) -> bool {
    CONFIGURING.with(|c| c.borrow().contains(&id))
}

/// Polls a batch's configure future with the batch marked as configuring.
struct Configuring<F> {
    id: u64,
    future: Pin<Box<F>>,
}

impl<F: Future> Future for Configuring<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        struct Pop;
        impl Drop for Pop {
            fn drop(&mut self) {
                CONFIGURING.with(|c| c.borrow_mut().pop());
            }
        }
        CONFIGURING.with(|c| c.borrow_mut().push(self.id));
        let _pop = Pop;
        self.future.as_mut().poll(cx)
    }
}

impl Composer {
    /// Runs `configure` with a batching composer, then completes every [`Batcher`]
    /// the batch used (Go's `miruken.Batch`).
    ///
    /// Batched results ([`Deferred`]) settle only when the batch completes, so return
    /// them from the closure and await them afterwards; awaiting one inside the
    /// closure fails instead of waiting forever.
    ///
    /// ```ignore
    /// let pending = ctx.batch(|batch| async move {
    ///     batch.request::<Deferred<String>>(&ConfirmSend("hi")).await
    /// }).await??;
    /// let confirmation = pending.await?;
    /// ```
    pub async fn batch<F, Fut, R>(&self, configure: F) -> Result<R, Error>
    where
        F: FnOnce(Composer) -> Fut,
        Fut: Future<Output = R>,
    {
        let state = BatchState::new();
        let output = Configuring {
            id: state.id,
            future: Box::pin(configure(self.with_batch(Some(state.clone())))),
        }
        .await;
        let batchers = state.close();
        let outside = self.with_batch(None);
        let mut first_error = None;
        for batcher in &batchers {
            if let Err(e) = batcher.complete(&outside).await {
                first_error.get_or_insert(e);
            }
        }
        match first_error {
            Some(e) => Err(e),
            None => Ok(output),
        }
    }

    /// The current batch's `B`, created on first use; `None` outside a batch or after
    /// it completed (Go's `GetBatch[B]`).
    pub fn batcher<B: Batcher + Default>(&self) -> Option<Arc<B>> {
        self.batch_state()?.batcher::<B>()
    }

    /// Whether callbacks sent through this composer are batched.
    pub fn is_batching(&self) -> bool {
        self.batch_state()
            .is_some_and(|b| !b.completed.load(Ordering::Acquire))
    }

    /// This composer without batching (Go's `NoBatch`).
    pub fn no_batch(&self) -> Composer {
        self.with_batch(None)
    }
}

// ------------------------------------------------------------------ Deferred

struct Shared<T> {
    value: Option<Result<T, Error>>,
    waker: Option<Waker>,
    sender: bool,
}

/// A result settled later, typically when a batch completes (the role of Go's
/// `*promise.Promise[T]` from `promise.Defer`). Await it for `Result<T, Error>`.
pub struct Deferred<T> {
    shared: Arc<Mutex<Shared<T>>>,
    batch: Option<u64>,
}

/// Settles the paired [`Deferred`]. Dropping it unsettled fails the `Deferred`.
pub struct Fulfill<T> {
    shared: Arc<Mutex<Shared<T>>>,
}

impl<T> Deferred<T> {
    /// A pending result and the handle that settles it. Created inside a batch, the
    /// `Deferred` remembers that batch so awaiting it too early is reported.
    pub fn new() -> (Fulfill<T>, Deferred<T>) {
        let shared = Arc::new(Mutex::new(Shared {
            value: None,
            waker: None,
            sender: true,
        }));
        (
            Fulfill {
                shared: shared.clone(),
            },
            Deferred {
                shared,
                batch: current_batch(),
            },
        )
    }

    /// An already available result (the unbatched path).
    pub fn ready(value: T) -> Self {
        Self::settled(Ok(value))
    }

    pub fn failed(error: Error) -> Self {
        Self::settled(Err(error))
    }

    fn settled(result: Result<T, Error>) -> Self {
        Deferred {
            shared: Arc::new(Mutex::new(Shared {
                value: Some(result),
                waker: None,
                sender: false,
            })),
            batch: None,
        }
    }

    pub fn is_settled(&self) -> bool {
        let shared = lock(&self.shared);
        shared.value.is_some() || !shared.sender
    }
}

/// `Deferred` is [`IntoFuture`] rather than a `Future` so it can be returned from
/// async blocks (e.g. a batch closure) without tripping `clippy::async_yields_async`.
impl<T> IntoFuture for Deferred<T> {
    type Output = Result<T, Error>;
    type IntoFuture = Settled<T>;

    fn into_future(self) -> Settled<T> {
        Settled(self)
    }
}

/// The future of a [`Deferred`] result.
pub struct Settled<T>(Deferred<T>);

impl<T> Future for Settled<T> {
    type Output = Result<T, Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let this = &self.0;
        let mut shared = lock(&this.shared);
        if let Some(value) = shared.value.take() {
            return Poll::Ready(value);
        }
        if !shared.sender {
            return Poll::Ready(Err(Error::Invalid(
                "deferred result was dropped without being settled".into(),
            )));
        }
        if this.batch.is_some_and(is_configuring) {
            return Poll::Ready(Err(Error::Invalid(
                "a batched result was awaited inside its batch; return it from the batch \
                 closure and await it after the batch completes"
                    .into(),
            )));
        }
        shared.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

impl<T> Fulfill<T> {
    pub fn resolve(self, value: T) {
        self.settle(Ok(value));
    }

    pub fn reject(self, error: Error) {
        self.settle(Err(error));
    }

    fn settle(&self, result: Result<T, Error>) {
        let waker = {
            let mut shared = lock(&self.shared);
            shared.value = Some(result);
            shared.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl<T> Drop for Fulfill<T> {
    fn drop(&mut self) {
        let waker = {
            let mut shared = lock(&self.shared);
            shared.sender = false;
            shared.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

impl<T> std::fmt::Debug for Deferred<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Deferred")
            .field("settled", &self.is_settled())
            .finish()
    }
}
