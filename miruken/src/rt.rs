//! Runtime-agnostic async plumbing: a boxed-future alias, a minimal `block_on`, and
//! the async lock behind the `single` lifestyle. No executor dependency.

use std::future::Future;
use std::pin::{pin, Pin};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, Thread};

/// A pinned, boxed, `Send` future (the shape of every async miruken extension point).
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

struct ThreadWaker(Thread);

impl Wake for ThreadWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

/// Runs a future to completion on the current thread.
///
/// For synchronous callers (`main`, tests, FFI). Inside an async runtime, `.await`
/// instead: blocking a runtime worker thread stalls it.
pub fn block_on<F: Future>(future: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut future = pin!(future);
    loop {
        match future.as_mut().poll(&mut cx) {
            Poll::Ready(value) => return value,
            Poll::Pending => thread::park(),
        }
    }
}

/// A once-filled cell whose initializer may await. Concurrent callers wait for the
/// one in-flight initialization instead of starting their own.
pub(crate) struct SingleCell<T> {
    state: Mutex<CellState<T>>,
}

struct CellState<T> {
    value: Option<T>,
    busy: bool,
    waiters: Vec<Waker>,
}

pub(crate) enum Slot<'a, T> {
    Ready(T),
    Vacant(SlotGuard<'a, T>),
}

/// Exclusive right to fill the cell. Dropping it (including on cancellation or
/// failure) lets the next waiter try.
pub(crate) struct SlotGuard<'a, T> {
    cell: &'a SingleCell<T>,
}

impl<T: Clone> SingleCell<T> {
    pub(crate) fn new() -> Self {
        SingleCell {
            state: Mutex::new(CellState {
                value: None,
                busy: false,
                waiters: Vec::new(),
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, CellState<T>> {
        self.state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// The cached value, or the right to produce it.
    pub(crate) async fn acquire(&self) -> Slot<'_, T> {
        std::future::poll_fn(|cx| {
            let mut state = self.lock();
            if let Some(value) = &state.value {
                return Poll::Ready(Slot::Ready(value.clone()));
            }
            if !state.busy {
                state.busy = true;
                return Poll::Ready(Slot::Vacant(SlotGuard { cell: self }));
            }
            state.waiters.push(cx.waker().clone());
            Poll::Pending
        })
        .await
    }
}

impl<T> SlotGuard<'_, T> {
    pub(crate) fn fill(self, value: T) {
        self.cell
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .value = Some(value);
    }
}

impl<T> Drop for SlotGuard<'_, T> {
    fn drop(&mut self) {
        let waiters = {
            let mut state = self
                .cell
                .state
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            state.busy = false;
            std::mem::take(&mut state.waiters)
        };
        for waker in waiters {
            waker.wake();
        }
    }
}

/// Polls every future concurrently on the current task; results keep their order.
pub(crate) async fn join_all<'a, T>(futures: Vec<BoxFuture<'a, T>>) -> Vec<T> {
    let mut futures: Vec<Option<BoxFuture<'a, T>>> = futures.into_iter().map(Some).collect();
    let mut results: Vec<Option<T>> = futures.iter().map(|_| None).collect();
    std::future::poll_fn(|cx| {
        let mut pending = false;
        for (slot, result) in futures.iter_mut().zip(results.iter_mut()) {
            if let Some(future) = slot {
                match future.as_mut().poll(cx) {
                    Poll::Ready(value) => {
                        *result = Some(value);
                        *slot = None;
                    }
                    Poll::Pending => pending = true,
                }
            }
        }
        if pending {
            return Poll::Pending;
        }
        // Every future has completed, so every slot holds a result.
        match results
            .iter_mut()
            .map(Option::take)
            .collect::<Option<Vec<T>>>()
        {
            Some(all) => Poll::Ready(all),
            None => Poll::Pending,
        }
    })
    .await
}

/// Runs a future, turning a panic while polling it into `Err(message)`.
pub(crate) async fn catch_unwind<F: Future>(future: F) -> Result<F::Output, String> {
    let mut future = pin!(future);
    std::future::poll_fn(|cx| {
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| future.as_mut().poll(cx))) {
            Ok(Poll::Ready(value)) => Poll::Ready(Ok(value)),
            Ok(Poll::Pending) => Poll::Pending,
            Err(payload) => Poll::Ready(Err(payload
                .downcast_ref::<&str>()
                .map(ToString::to_string)
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".into()))),
        }
    })
    .await
}
