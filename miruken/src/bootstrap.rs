use std::fmt;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use futures::future::join_all;

use crate::rt::{self, Spawn};
use crate::{block_on, handler, BoxFuture, Context, Error, Options, Setup};

/// Work done when an application starts and stops (Go's `setup.Bootstrap`), such as
/// opening a connection pool or running a server.
///
/// [`Setup::start`] resolves every bootstrap and starts them concurrently;
/// [`Context::shutdown`] shuts them down. Add one with [`Setup::bootstrap`], or, when it
/// has dependencies, as a handler that implements [`DynBootstrap`]. Both methods do
/// nothing by default.
///
/// ```
/// use std::sync::atomic::{AtomicBool, Ordering};
/// use std::sync::Arc;
/// use miruken::{block_on, handler, Bootstrap, Context, DynBootstrap, Error, Setup};
///
/// #[derive(Default)]
/// struct Connected(AtomicBool);
///
/// struct Database { connected: Arc<Connected> }
///
/// #[handler(implements(dyn DynBootstrap))]
/// impl Database {
///     #[constructor]
///     fn new(connected: Arc<Connected>) -> Self {
///         Database { connected }
///     }
/// }
///
/// impl Bootstrap for Database {
///     async fn startup(&self, _ctx: &Context) -> Result<(), Error> {
///         self.connected.0.store(true, Ordering::Relaxed);
///         Ok(())
///     }
///
///     async fn shutdown(&self) -> Result<(), Error> {
///         self.connected.0.store(false, Ordering::Relaxed);
///         Ok(())
///     }
/// }
///
/// # block_on(async {
/// let ctx = Setup::new().with(Connected::default()).handler::<Database>().start().await?;
/// let connected = ctx.require::<Connected>().await?;
/// assert!(connected.0.load(Ordering::Relaxed));
/// ctx.shutdown().await?;
/// assert!(!connected.0.load(Ordering::Relaxed));
/// # Ok::<(), Error>(())
/// # }).unwrap();
/// ```
pub trait Bootstrap: Send + Sync + 'static {
    /// Runs before [`Setup::start`] returns `ctx`, the root context.
    fn startup(&self, ctx: &Context) -> impl Future<Output = Result<(), Error>> + Send {
        let _ = ctx;
        std::future::ready(Ok(()))
    }

    /// Runs when the application [shuts down](Context::shutdown), if
    /// [`startup`](Bootstrap::startup) succeeded.
    fn shutdown(&self) -> impl Future<Output = Result<(), Error>> + Send {
        std::future::ready(Ok(()))
    }
}

/// The object-safe form of [`Bootstrap`], implemented by every bootstrap: the key
/// [`Setup::start`] resolves them by. Provide one as `Arc<dyn DynBootstrap>`, or with
/// `#[handler(implements(dyn DynBootstrap))]`.
pub trait DynBootstrap: Send + Sync {
    #[doc(hidden)]
    fn dyn_startup<'a>(&'a self, ctx: &'a Context) -> BoxFuture<'a, Result<(), Error>>;

    #[doc(hidden)]
    fn dyn_shutdown(&self) -> BoxFuture<'_, Result<(), Error>>;
}

impl<B: Bootstrap> DynBootstrap for B {
    fn dyn_startup<'a>(&'a self, ctx: &'a Context) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.startup(ctx))
    }

    fn dyn_shutdown(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(self.shutdown())
    }
}

/// How long [`Bootstrap`]s may take (Go's `setup.Options`): set it with
/// [`Setup::with_options`]. There is no limit by default.
///
/// ```
/// use std::time::Duration;
/// use miruken::{BootstrapOptions, Setup};
///
/// let setup = Setup::new().with_options(
///     BootstrapOptions::new()
///         .startup_timeout(Duration::from_secs(30))
///         .shutdown_timeout(Duration::from_secs(10)),
/// );
/// ```
#[derive(Clone, Debug, Default, Options)]
#[non_exhaustive]
#[must_use]
pub struct BootstrapOptions {
    /// The limit for every startup together.
    pub startup_timeout: Option<Duration>,
    /// The limit for every shutdown together.
    pub shutdown_timeout: Option<Duration>,
}

impl BootstrapOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn startup_timeout(mut self, timeout: Duration) -> Self {
        self.startup_timeout = Some(timeout);
        self
    }

    pub fn shutdown_timeout(mut self, timeout: Duration) -> Self {
        self.shutdown_timeout = Some(timeout);
        self
    }
}

/// Provides a bootstrap added with [`Setup::bootstrap`].
struct Provided(Arc<dyn DynBootstrap>);

#[handler(no_constructor)]
impl Provided {
    #[provides]
    fn bootstrap(&self) -> Arc<dyn DynBootstrap> {
        self.0.clone()
    }
}

/// The started bootstraps of a root context, waiting to be shut down.
pub(crate) struct Running {
    /// In the order they were resolved.
    bootstraps: Vec<Arc<dyn DynBootstrap>>,
    timeout: Option<Duration>,
    spawn: Option<Arc<dyn Spawn>>,
}

impl Running {
    /// Shuts the bootstraps down concurrently, starting with the last.
    async fn shutdown(self) -> Result<(), Error> {
        let all = join_all(self.bootstraps.iter().rev().map(|b| b.dyn_shutdown()));
        joined(limit(self.timeout, "shutdown", all).await?)
    }

    /// Shuts down from synchronous code ([`Context::end`]): on the installed
    /// [`Spawn`] service without waiting, else on a thread of its own, waiting for it.
    /// (Blocking on the caller's thread would panic inside `block_on`.)
    pub(crate) fn shutdown_now(mut self) {
        let spawn = self.spawn.take();
        let work = async move {
            if let Err(error) = self.shutdown().await {
                report(&error);
            }
        };
        match spawn {
            Some(spawn) => spawn.spawn(Box::pin(work)),
            None => {
                let thread = std::thread::Builder::new()
                    .name("miruken-shutdown".into())
                    .spawn(move || block_on(work));
                match thread {
                    // A panicking shutdown has already reported itself.
                    Ok(thread) => drop(thread.join()),
                    Err(error) => report(&Error::failed(error)),
                }
            }
        }
    }
}

impl fmt::Debug for Running {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Running")
            .field("bootstraps", &self.bootstraps.len())
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

/// A shutdown failure with no caller to return it to.
fn report(error: &Error) {
    #[cfg(feature = "logs")]
    tracing::error!(error = %error, "shutdown failed");
    #[cfg(not(feature = "logs"))]
    let _ = error;
}

async fn limit<F: Future>(
    timeout: Option<Duration>,
    operation: &'static str,
    future: F,
) -> Result<F::Output, Error> {
    match timeout {
        Some(timeout) => rt::timeout(timeout, operation, future).await,
        None => Ok(future.await),
    }
}

fn joined(results: Vec<Result<(), Error>>) -> Result<(), Error> {
    Error::join(results.into_iter().filter_map(Result::err)).map_or(Ok(()), Err)
}

/// Starts every bootstrap `ctx` resolves. If one fails, or they time out, those that
/// had started are shut down again.
async fn start(ctx: &Context) -> Result<Option<Running>, Error> {
    let bootstraps = ctx.resolve_all::<dyn DynBootstrap>().await?;
    if bootstraps.is_empty() {
        return Ok(None);
    }
    let options = ctx.options::<BootstrapOptions>().unwrap_or_default();
    let spawn = ctx.resolve::<dyn Spawn>().await?;
    let started: Vec<AtomicBool> = bootstraps.iter().map(|_| AtomicBool::new(false)).collect();
    let all = join_all(
        bootstraps
            .iter()
            .zip(&started)
            .map(|(bootstrap, started)| async move {
                bootstrap.dyn_startup(ctx).await?;
                started.store(true, Ordering::Release);
                Ok(())
            }),
    );
    let result = limit(options.startup_timeout, "startup", all)
        .await
        .and_then(joined);
    let running = |bootstraps| Running {
        bootstraps,
        timeout: options.shutdown_timeout,
        spawn,
    };
    let Err(error) = result else {
        return Ok(Some(running(bootstraps)));
    };
    let started = bootstraps
        .into_iter()
        .zip(&started)
        .filter(|(_, started)| started.load(Ordering::Acquire))
        .map(|(bootstrap, _)| bootstrap)
        .collect();
    let undone = running(started).shutdown().await;
    Err(Error::join(std::iter::once(error.clone()).chain(undone.err())).unwrap_or(error))
}

impl Setup {
    /// Adds a [`Bootstrap`] for [`start`](Setup::start) to run.
    pub fn bootstrap(self, bootstrap: impl Bootstrap) -> Self {
        self.instance(Provided(Arc::new(bootstrap)))
    }

    /// [Builds](Setup::try_build) the root context, then resolves every
    /// [`Bootstrap`] and runs their startups concurrently, returning the context once
    /// all have finished (Go's `ContextAsync`, and `Context` when blocked on).
    ///
    /// Fails with the setup's errors, or with those of the startups. They fail with
    /// [`Error::Timeout`] if they take longer than
    /// [`BootstrapOptions::startup_timeout`]. After a failure the bootstraps that had
    /// started are shut down and the context is ended.
    ///
    /// Call [`Context::shutdown`] to stop the application.
    pub async fn start(self) -> Result<Context, Error> {
        let ctx = self.try_build()?;
        match start(&ctx).await {
            Ok(running) => {
                if let Some(running) = running {
                    ctx.composer().scope().set_running(running);
                }
                Ok(ctx)
            }
            Err(e) => {
                ctx.end();
                Err(e)
            }
        }
    }
}

impl Context {
    /// Shuts down the application this context belongs to: runs the
    /// [`shutdown`](Bootstrap::shutdown) of every bootstrap [`Setup::start`] started,
    /// then [ends](Context::end) the [root](Context::root) context. The root handles
    /// callbacks until the bootstraps have finished.
    ///
    /// Shutdowns run concurrently, starting with the last bootstrap. Their errors are
    /// joined; if they take longer than [`BootstrapOptions::shutdown_timeout`] this
    /// fails with [`Error::Timeout`]. The context ends either way. Calling it again
    /// does nothing.
    ///
    /// Ending the root without calling this also shuts the bootstraps down, but
    /// [`end`](Context::end) is synchronous: it hands the work to the installed
    /// [`Spawn`] service without waiting for it, or, if there is none, blocks until a
    /// separate thread has done it. Failures then only go to the `logs` feature.
    /// Dropping the context without ending it doesn't run them.
    pub async fn shutdown(&self) -> Result<(), Error> {
        let root = self.root();
        let running = root.composer().scope().take_running();
        let result = match running {
            Some(running) => running.shutdown().await,
            None => Ok(()),
        };
        root.end();
        result
    }
}
