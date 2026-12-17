//! Batching (Go's `miruken.Batch`, `BatchTag`, `GetBatch`, `CompleteBatch`, `NoBatch`).

use std::any::{Any, TypeId};
use std::cell::RefCell;
use std::future::{Future, IntoFuture};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll};

use futures::channel::oneshot;

use crate::HandlerInstance;
use crate::{BoxFuture, Composer, Describe, Error, HandlerDescriptor, Instance};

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
    /// What completing reports to [`Composer::batch_with_results`]; `()` for nothing.
    type Output: Send + Sync + 'static;

    /// Flushes the collected work. `composer` is outside the batch, so callbacks sent
    /// from here are handled normally. Every batcher completes even if one fails; the
    /// batch then fails with the first error.
    fn complete(
        &self,
        composer: &Composer,
    ) -> impl Future<Output = Result<Self::Output, Error>> + Send;
}

/// The object-safe form of [`Batcher`] a batch stores.
trait DynBatcher: Send + Sync {
    fn dyn_complete<'a>(&'a self, composer: &'a Composer)
        -> BoxFuture<'a, Result<Instance, Error>>;
}

impl<B: Batcher> DynBatcher for B {
    fn dyn_complete<'a>(
        &'a self,
        composer: &'a Composer,
    ) -> BoxFuture<'a, Result<Instance, Error>> {
        Box::pin(async move { self.complete(composer).await.map(Instance::new) })
    }
}

struct Entry {
    type_id: TypeId,
    typed: Arc<dyn Any + Send + Sync>,
    batcher: Arc<dyn DynBatcher>,
    /// Set when the batcher is also a handler ([`Composer::batch_handler`]).
    handler: Option<HandlerInstance>,
}

pub(crate) struct BatchState {
    id: u64,
    completed: AtomicBool,
    /// The tags this batch accepts; empty accepts every tag (Go's `batch.tags`).
    tags: Vec<&'static str>,
    batchers: Mutex<Vec<Entry>>,
}

static NEXT_BATCH: AtomicU64 = AtomicU64::new(1);

impl BatchState {
    fn new(tags: Vec<&'static str>) -> Arc<Self> {
        Arc::new(BatchState {
            id: NEXT_BATCH.fetch_add(1, Ordering::Relaxed),
            completed: AtomicBool::new(false),
            tags,
            batchers: Mutex::new(Vec::new()),
        })
    }

    /// Whether batchers tagged `tag` take part in this batch (Go's `ShouldBatch`).
    fn should_batch(&self, tag: &str) -> bool {
        self.tags.is_empty() || self.tags.contains(&tag)
    }

    pub(crate) fn batcher<B: Batcher + Default>(&self) -> Option<Arc<B>> {
        self.get_or_add::<B>(None)
    }

    /// Like `batcher`, but the batcher also handles callbacks sent through the batch.
    pub(crate) fn batch_handler<B: Batcher + Describe + Default>(&self) -> Option<Arc<B>> {
        self.get_or_add::<B>(Some(B::describe))
    }

    fn get_or_add<B: Batcher + Default>(
        &self,
        describe: Option<fn() -> HandlerDescriptor>,
    ) -> Option<Arc<B>> {
        if self.completed.load(Ordering::Acquire) {
            return None;
        }
        let mut batchers = lock(&self.batchers);
        if let Some(entry) = batchers.iter_mut().find(|e| e.type_id == TypeId::of::<B>()) {
            let batcher = entry.typed.clone().downcast::<B>().ok()?;
            if let (None, Some(describe)) = (&entry.handler, describe) {
                entry.handler = Some(HandlerInstance::from_parts(
                    Arc::new(describe()),
                    Instance::of(batcher.clone()),
                ));
            }
            return Some(batcher);
        }
        let batcher = Arc::new(B::default());
        batchers.push(Entry {
            type_id: TypeId::of::<B>(),
            typed: batcher.clone(),
            batcher: batcher.clone(),
            handler: describe.map(|describe| {
                HandlerInstance::from_parts(Arc::new(describe()), Instance::of(batcher.clone()))
            }),
        });
        Some(batcher)
    }

    /// The batchers that are also handlers; none once the batch completed.
    pub(crate) fn handlers(&self) -> Vec<HandlerInstance> {
        if self.completed.load(Ordering::Acquire) {
            return Vec::new();
        }
        lock(&self.batchers)
            .iter()
            .filter_map(|e| e.handler.clone())
            .collect()
    }

    fn close(&self) -> Vec<Arc<dyn DynBatcher>> {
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

/// Polls a future with `ids` marked as configuring: a batch's configure future, or
/// spawned work it waits for.
struct Configuring<F> {
    ids: Vec<u64>,
    future: Pin<Box<F>>,
}

impl<F: Future> Future for Configuring<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        /// Unmarks them again, down to the number marked before.
        struct Restore(usize);
        impl Drop for Restore {
            fn drop(&mut self) {
                CONFIGURING.with(|c| c.borrow_mut().truncate(self.0));
            }
        }
        let _restore = CONFIGURING.with(|c| {
            let mut configuring = c.borrow_mut();
            let before = configuring.len();
            configuring.extend_from_slice(&self.ids);
            Restore(before)
        });
        self.future.as_mut().poll(cx)
    }
}

/// `future` for another thread, while a batch being configured here waits for it: a
/// [`Deferred`] of that batch awaited in it is still reported instead of hanging.
pub(crate) fn in_current_batches<F: Future>(future: F) -> impl Future<Output = F::Output> {
    Configuring {
        ids: CONFIGURING.with(|c| c.borrow().clone()),
        future: Box::pin(future),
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
    /// ```
    /// # use std::sync::{Mutex, PoisonError};
    /// # use miruken::{block_on, handles, Batcher, Composer, Deferred, Error, Fulfill, Setup};
    /// # struct ConfirmSend(&'static str);
    /// # #[derive(Default)]
    /// # struct EmailBatcher(Mutex<Vec<Fulfill<String>>>);
    /// # impl Batcher for EmailBatcher {
    /// #     type Output = ();
    /// #     async fn complete(&self, _composer: &Composer) -> Result<(), Error> {
    /// #         let pending = std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner));
    /// #         pending.into_iter().for_each(|fulfill| fulfill.resolve("sent".into()));
    /// #         Ok(())
    /// #     }
    /// # }
    /// # #[handles]
    /// # fn confirm(_cmd: &ConfirmSend, composer: Composer) -> Deferred<String> {
    /// #     match composer.batcher::<EmailBatcher>() {
    /// #         Some(batcher) => {
    /// #             let (fulfill, deferred) = Deferred::new();
    /// #             batcher.0.lock().unwrap_or_else(PoisonError::into_inner).push(fulfill);
    /// #             deferred
    /// #         }
    /// #         None => Deferred::ready("sent now".into()),
    /// #     }
    /// # }
    /// # let ctx = Setup::new().handler::<confirm>().build();
    /// # block_on(async {
    /// let pending = ctx.batch(|batch| async move {
    ///     batch.request::<Deferred<String>>(&ConfirmSend("hi")).await
    /// }).await??;
    /// let confirmation = pending.await?;
    /// assert_eq!(confirmation, "sent");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// # })?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub async fn batch<F, Fut, R>(&self, configure: F) -> Result<R, Error>
    where
        F: FnOnce(Composer) -> Fut,
        Fut: Future<Output = R>,
    {
        self.batch_tagged([], configure).await
    }

    /// Like [`batch`](Composer::batch), but only batchers asked for with one of
    /// `tags` take part (Go's `miruken.BatchTag`). Handlers ask with
    /// [`batcher_tagged`](Composer::batcher_tagged); for any other tag they get `None`
    /// and handle the callback immediately. No tags means every tag is accepted.
    pub async fn batch_tagged<F, Fut, R>(
        &self,
        tags: impl IntoIterator<Item = &'static str>,
        configure: F,
    ) -> Result<R, Error>
    where
        F: FnOnce(Composer) -> Fut,
        Fut: Future<Output = R>,
    {
        let (output, _) = self.batch_tagged_with_results(tags, configure).await?;
        Ok(output)
    }

    /// Like [`batch`](Composer::batch), also returning what each batcher's
    /// [`complete`](Batcher::complete) returned, in the order the batchers were first
    /// used (the results of Go's `Batch`). Read one with [`Instance::get`] for the
    /// batcher's [`Output`](Batcher::Output).
    ///
    /// ```
    /// use std::sync::atomic::{AtomicUsize, Ordering};
    /// use miruken::{block_on, handles, Batcher, Composer, Error, Setup};
    ///
    /// #[derive(Default)]
    /// struct Counter(AtomicUsize);
    ///
    /// impl Batcher for Counter {
    ///     type Output = usize;
    ///
    ///     async fn complete(&self, _composer: &Composer) -> Result<usize, Error> {
    ///         Ok(self.0.load(Ordering::Relaxed))
    ///     }
    /// }
    ///
    /// struct Hit;
    ///
    /// #[handles]
    /// fn hit(_hit: &Hit, composer: Composer) {
    ///     if let Some(counter) = composer.batcher::<Counter>() {
    ///         counter.0.fetch_add(1, Ordering::Relaxed);
    ///     }
    /// }
    ///
    /// let ctx = Setup::new().handler::<hit>().build();
    /// let (sent, results) = block_on(ctx.batch_with_results(|batch| async move {
    ///     batch.command(&Hit).await?;
    ///     batch.command(&Hit).await
    /// }))?;
    /// sent?;
    /// assert_eq!(results[0].get::<usize>().as_deref(), Some(&2));
    /// # Ok::<(), Error>(())
    /// ```
    pub async fn batch_with_results<F, Fut, R>(
        &self,
        configure: F,
    ) -> Result<(R, Vec<Instance>), Error>
    where
        F: FnOnce(Composer) -> Fut,
        Fut: Future<Output = R>,
    {
        self.batch_tagged_with_results([], configure).await
    }

    /// [`batch_with_results`](Composer::batch_with_results) for a batch with `tags`
    /// (see [`batch_tagged`](Composer::batch_tagged)).
    pub async fn batch_tagged_with_results<F, Fut, R>(
        &self,
        tags: impl IntoIterator<Item = &'static str>,
        configure: F,
    ) -> Result<(R, Vec<Instance>), Error>
    where
        F: FnOnce(Composer) -> Fut,
        Fut: Future<Output = R>,
    {
        let state = BatchState::new(tags.into_iter().collect());
        let output = Configuring {
            ids: vec![state.id],
            future: Box::pin(configure(self.with_batch(Some(state.clone())))),
        }
        .await;
        let batchers = state.close();
        let outside = self.with_batch(None);
        let mut first_error = None;
        let mut results = Vec::with_capacity(batchers.len());
        for batcher in &batchers {
            match batcher.dyn_complete(&outside).await {
                Ok(result) => results.push(result),
                Err(e) => {
                    first_error.get_or_insert(e);
                }
            }
        }
        match first_error {
            Some(e) => Err(e),
            None => Ok((output, results)),
        }
    }

    /// The current batch's `B`, created on first use; `None` outside a batch or after
    /// it completed (Go's `GetBatch[B]`).
    pub fn batcher<B: Batcher + Default>(&self) -> Option<Arc<B>> {
        self.batch_state()?.batcher::<B>()
    }

    /// Like [`batcher`](Composer::batcher), but the batcher is also a handler (Go's
    /// batchers that implement `Handle`): from now on, callbacks sent through the
    /// batch (other than resolutions) are offered to its `#[handles]` methods first.
    /// If it handles one (and the call isn't greedy), the registered handlers don't
    /// see it. Outside a batch, callbacks go to the registered handlers as usual.
    pub fn batch_handler<B: Batcher + Describe + Default>(&self) -> Option<Arc<B>> {
        self.batch_state()?.batch_handler::<B>()
    }

    /// The current batch's `B` for work tagged `tag` (Go's `GetBatch[B](handler,
    /// tag)`). `None` when the batch was started with
    /// [`batch_tagged`](Composer::batch_tagged) and `tag` isn't one of its tags;
    /// otherwise the same as [`batcher`](Composer::batcher). An untagged batch accepts
    /// every tag.
    pub fn batcher_tagged<B: Batcher + Default>(&self, tag: &str) -> Option<Arc<B>> {
        let state = self.batch_state()?;
        if !state.should_batch(tag) {
            return None;
        }
        state.batcher::<B>()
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

type Channel<T> = Result<T, Error>;

enum State<T> {
    Ready(Channel<T>),
    Pending(oneshot::Receiver<Channel<T>>),
    Taken,
}

/// A result settled later, typically when a batch completes (the role of Go's
/// `*promise.Promise[T]` from `promise.Defer`). Await it for `Result<T, Error>`.
///
/// A one-shot channel underneath ([`oneshot`]), plus the batch it
/// was created in, so awaiting it inside that batch is reported instead of hanging.
pub struct Deferred<T> {
    state: State<T>,
    batch: Option<u64>,
}

/// Settles the paired [`Deferred`]. Dropping it unsettled fails the `Deferred`.
pub struct Fulfill<T>(oneshot::Sender<Channel<T>>);

impl<T> Deferred<T> {
    /// A pending result and the handle that settles it. Created inside a batch, the
    /// `Deferred` remembers that batch so awaiting it too early is reported.
    pub fn new() -> (Fulfill<T>, Deferred<T>) {
        let (sender, receiver) = oneshot::channel();
        (
            Fulfill(sender),
            Deferred {
                state: State::Pending(receiver),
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

    fn settled(result: Channel<T>) -> Self {
        Deferred {
            state: State::Ready(result),
            batch: None,
        }
    }

    /// Whether the result is available (or the `Fulfill` was dropped).
    pub fn is_settled(&mut self) -> bool {
        let State::Pending(receiver) = &mut self.state else {
            return true;
        };
        match receiver.try_recv() {
            Ok(Some(result)) => {
                self.state = State::Ready(result);
                true
            }
            Ok(None) => false,
            Err(oneshot::Canceled) => {
                self.state = State::Ready(Err(unsettled()));
                true
            }
        }
    }
}

fn unsettled() -> Error {
    Error::Unsettled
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

// The result is moved out, never pinned in place.
impl<T> Unpin for Settled<T> {}

impl<T> Future for Settled<T> {
    type Output = Result<T, Error>;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let deferred = &mut self.get_mut().0;
        let batch = deferred.batch;
        match std::mem::replace(&mut deferred.state, State::Taken) {
            State::Ready(result) => Poll::Ready(result),
            State::Taken => Poll::Ready(Err(Error::AlreadyTaken)),
            State::Pending(mut receiver) => match Pin::new(&mut receiver).poll(cx) {
                Poll::Ready(Ok(result)) => Poll::Ready(result),
                Poll::Ready(Err(oneshot::Canceled)) => Poll::Ready(Err(unsettled())),
                Poll::Pending if batch.is_some_and(is_configuring) => {
                    Poll::Ready(Err(Error::AwaitedInBatch))
                }
                Poll::Pending => {
                    deferred.state = State::Pending(receiver);
                    Poll::Pending
                }
            },
        }
    }
}

impl<T> Fulfill<T> {
    pub fn resolve(self, value: T) {
        self.settle(Ok(value));
    }

    pub fn reject(self, error: Error) {
        self.settle(Err(error));
    }

    fn settle(self, result: Channel<T>) {
        // The receiver may be gone (nobody awaits the result); that is fine.
        let _ = self.0.send(result);
    }
}

impl<T> std::fmt::Debug for Deferred<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = match self.state {
            State::Ready(_) => "ready",
            State::Pending(_) => "pending",
            State::Taken => "taken",
        };
        f.debug_struct("Deferred").field("state", &state).finish()
    }
}

impl<T> std::fmt::Debug for Fulfill<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fulfill").finish_non_exhaustive()
    }
}

impl<T> std::fmt::Debug for Settled<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Settled").field(&self.0).finish()
    }
}
