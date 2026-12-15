//! Async plumbing shared by the crate, on the runtime-agnostic `futures` crate, and the
//! [`Spawn`] service for work in the background.

use std::future::Future;
use std::sync::{mpsc, Arc};
use std::time::Duration;

pub use futures::executor::block_on;
pub use futures::future::BoxFuture;

use crate::{Error, Outcome};

/// The cached instance of a `single` or `scoped` binding. The lock is held while the
/// instance is built, so concurrent callers wait for that one construction; dropping
/// the guard (cancellation, failure) lets the next caller try.
pub(crate) type InstanceCell = Arc<futures::lock::Mutex<Option<Outcome>>>;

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
