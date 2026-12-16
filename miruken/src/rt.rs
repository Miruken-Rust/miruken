//! Async plumbing shared by the crate, on the runtime-agnostic `futures` crate, and the
//! [`Spawn`] service for work in the background.

use std::future::Future;
use std::sync::{mpsc, Arc};
use std::task::Poll;
use std::time::Duration;

pub use futures::executor::block_on;
pub use futures::future::BoxFuture;
use futures::future::{join_all, maybe_done, FutureExt, MaybeDone};

use crate::{Error, Outcome};

/// The cached instance of a `single` or `scoped` binding. The lock is held while the
/// instance is built, so concurrent callers wait for that one construction; dropping
/// the guard (cancellation, failure) lets the next caller try. Lock it with
/// `Composer::lock_cell`, which finds resolutions waiting for each other.
pub(crate) type InstanceCell = Arc<futures::lock::Mutex<Option<Outcome>>>;

/// Runs the futures `next` returns, until `None`, as Go does promises. Each is polled
/// once, in order, going on to the next if it is pending; then the pending ones are
/// awaited together, on the current task. So futures that don't wait run one after the
/// other, and those that do overlap.
///
/// One that is ready at once with an output that `stops` keeps the ones after it from
/// starting: `next` isn't called again. Those already started are still finished.
/// Returns the outputs of the started futures, in order.
///
/// `next` is a closure rather than an iterator because a caller's future that holds a
/// `Map` over borrowed items isn't provably `Send` ("not general enough").
pub(crate) async fn overlap<F: Future + Unpin>(
    mut next: impl FnMut() -> Option<F>,
    stops: impl Fn(&F::Output) -> bool,
) -> Vec<F::Output> {
    let mut started = Vec::new();
    std::future::poll_fn(|cx| {
        while let Some(future) = next() {
            let mut future = maybe_done(future);
            // The output stays in `future`; if it is pending, `join_all` polls it again.
            let _ = future.poll_unpin(cx);
            let stop = matches!(&future, MaybeDone::Done(output) if stops(output));
            started.push(future);
            if stop {
                break;
            }
        }
        Poll::Ready(())
    })
    .await;
    let pending = |future: &&mut MaybeDone<F>| matches!(future, MaybeDone::Future(_));
    join_all(started.iter_mut().filter(pending)).await;
    started
        .into_iter()
        .filter_map(|future| match future {
            MaybeDone::Done(output) => Some(output),
            MaybeDone::Future(_) | MaybeDone::Gone => None,
        })
        .collect()
}

/// Awaits `future` for at most `after`, else fails with [`Error::Timeout`] naming
/// `operation`. The timer is a thread, so it works on any runtime; it ends as soon as
/// this returns or is dropped.
pub(crate) async fn timeout<F: Future>(
    after: Duration,
    operation: &'static str,
    future: F,
) -> Result<F::Output, Error> {
    use futures::future::{select, Either};

    let (expired, expiry) = futures::channel::oneshot::channel();
    // Nothing is sent: dropping `_running` wakes the thread.
    let (_running, finished) = mpsc::channel::<()>();
    std::thread::Builder::new()
        .name("miruken-timeout".into())
        .spawn(move || {
            if finished.recv_timeout(after) == Err(mpsc::RecvTimeoutError::Timeout) {
                let _ = expired.send(());
            }
        })
        .map_err(Error::failed)?;
    match select(std::pin::pin!(future), expiry).await {
        Either::Left((output, _)) => Ok(output),
        Either::Right(_) => Err(Error::Timeout { operation, after }),
    }
}

/// Runs futures in the background. The crate doesn't depend on an async runtime, so
/// [`effect::Async`](crate::effect::Async) resolves a `dyn Spawn` through the composer:
/// install `TokioSpawn` (`tokio` feature), or provide your own.
///
/// ```
/// use std::sync::Arc;
/// use miruken::rt::{block_on, BoxFuture, Spawn};
/// use miruken::{provides, Setup};
///
/// struct Threads;
///
/// impl Spawn for Threads {
///     fn spawn(&self, future: BoxFuture<'static, ()>) {
///         std::thread::spawn(|| block_on(future));
///     }
/// }
///
/// #[provides]
/// fn threads() -> Arc<dyn Spawn> {
///     Arc::new(Threads)
/// }
///
/// let ctx = Setup::new().handler::<threads>().build();
/// # assert!(block_on(ctx.resolve::<dyn Spawn>()).unwrap().is_some());
/// ```
pub trait Spawn: Send + Sync + 'static {
    /// Starts `future` and returns without waiting for it.
    fn spawn(&self, future: BoxFuture<'static, ()>);
}

/// [`Spawn`] on the current tokio runtime: `Setup::install(rt::TokioSpawn)`.
///
/// # Panics
///
/// Spawning outside a tokio runtime panics, like `tokio::spawn`.
#[cfg(feature = "tokio")]
#[derive(Clone, Copy, Debug, Default)]
pub struct TokioSpawn;

#[cfg(feature = "tokio")]
impl Spawn for TokioSpawn {
    fn spawn(&self, future: BoxFuture<'static, ()>) {
        tokio::spawn(future);
    }
}

#[cfg(feature = "tokio")]
impl crate::Feature for TokioSpawn {
    fn install(self, setup: crate::Setup) -> crate::Setup {
        setup.instance(Spawner(Arc::new(self)))
    }
}

/// Provides the installed spawner.
#[cfg(feature = "tokio")]
struct Spawner(Arc<dyn Spawn>);

#[cfg(feature = "tokio")]
#[crate::handler(no_constructor)]
impl Spawner {
    #[provides]
    fn spawn(&self) -> Arc<dyn Spawn> {
        self.0.clone()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Mutex, PoisonError};

    use super::*;

    type Log = Mutex<Vec<String>>;

    fn log(log: &Log, entry: String) {
        log.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(entry);
    }

    /// Runs one future per `(output, yields)`: each is pending `yields` times, then ready
    /// with its output. Negative outputs stop. Returns the outputs and what happened.
    fn run(steps: &[(i32, usize)]) -> (Vec<i32>, Vec<String>) {
        let events = Log::default();
        let mut futures = steps.iter().map(|&(output, yields)| {
            let events = &events;
            async move {
                log(events, format!("{output} start"));
                for _ in 0..yields {
                    let mut yielded = false;
                    std::future::poll_fn(|cx| {
                        if yielded {
                            return Poll::Ready(());
                        }
                        yielded = true;
                        cx.waker().wake_by_ref();
                        Poll::Pending
                    })
                    .await;
                }
                log(events, format!("{output} end"));
                output
            }
            .boxed()
        });
        let outputs = block_on(overlap(|| futures.next(), |output| *output < 0));
        let events = events.into_inner().unwrap_or_else(PoisonError::into_inner);
        (outputs, events)
    }

    #[test]
    fn nothing_to_overlap() {
        assert_eq!(run(&[]), (vec![], vec![]));
    }

    #[test]
    fn ready_futures_run_one_after_the_other() {
        let (outputs, events) = run(&[(1, 0), (2, 0)]);
        assert_eq!(outputs, [1, 2]);
        assert_eq!(events, ["1 start", "1 end", "2 start", "2 end"]);
    }

    #[test]
    fn pending_futures_overlap_and_keep_their_order() {
        let (outputs, events) = run(&[(1, 3), (2, 0), (3, 1)]);
        assert_eq!(outputs, [1, 2, 3]);
        assert_eq!(
            events,
            ["1 start", "2 start", "2 end", "3 start", "3 end", "1 end"]
        );
    }

    #[test]
    fn a_ready_stop_starts_nothing_more() {
        let (outputs, events) = run(&[(1, 0), (-2, 0), (3, 0)]);
        assert_eq!(outputs, [1, -2]);
        assert_eq!(events, ["1 start", "1 end", "-2 start", "-2 end"]);
    }

    #[test]
    fn a_stop_after_pending_futures_lets_them_finish() {
        let (outputs, events) = run(&[(1, 2), (-2, 0), (3, 0)]);
        assert_eq!(outputs, [1, -2]);
        assert_eq!(events, ["1 start", "-2 start", "-2 end", "1 end"]);
    }

    #[test]
    fn a_pending_future_stops_nothing() {
        let (outputs, _) = run(&[(-1, 1), (2, 0), (3, 1)]);
        assert_eq!(outputs, [-1, 2, 3]);
    }
}
