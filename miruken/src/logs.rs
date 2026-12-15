//! Logging of handled callbacks with [`tracing`] (Go's `logs` package).
//!
//! Install [`Feature`] to wrap every `#[handles]` invocation in a `miruken.handle`
//! span carrying the handler type and the callback key. Inside the span the filter
//! emits a `debug` "handling" event before the handler runs, then an `info`
//! "completed" event (with `duration_us`) on success or an `error` "failed" event
//! (with `error` and `duration_us`) on failure. A handler's own `tracing` events nest
//! inside the span.
//!
//! Other policies (`provides`, `maps`, ...) are not logged.
//!
//! ```
//! use miruken::{block_on, handles, logs, Setup};
//!
//! struct Ping;
//!
//! #[handles]
//! fn ping(_ping: &Ping) -> &'static str {
//!     tracing::info!("inside the miruken.handle span");
//!     "pong"
//! }
//!
//! let ctx = Setup::new()
//!     .handler::<ping>()
//!     .install(logs::Feature::new())
//!     .build();
//! let reply: &str = block_on(ctx.request(&Ping))?;
//! assert_eq!(reply, "pong");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! A handler that takes a [`Logger`] gets one named after its type, and
//! `#[meta(logs::Verbosity(n))]` on a method or a handler makes the filter's output for
//! it more verbose, so that a subscriber at the usual level leaves it out.

use std::fmt;
use std::time::Instant;

use tracing::{Instrument, Level, Span};

use crate::{
    Composer, DepSpec, Dependency, Error, Filter, FilterSpec, HandleContext, Handles, Next,
    Outcome, Setup,
};

mod callsite;

/// Where [`Emit`] runs in the pipeline: outside validation
/// ([`validates::FILTER_ORDER`](crate::validates::FILTER_ORDER)), so rejected
/// commands are logged as failures.
pub const FILTER_ORDER: i32 = crate::filter::stage::LOGGING;

/// The span name of a handled callback.
pub const SPAN_NAME: &str = "miruken.handle";

/// The name of the spans made by [`Logger::span`].
pub const LOGGER_SPAN_NAME: &str = "miruken.logger";

/// How detailed some output is: 0 is the least verbose (Go's logr `V(n)`).
///
/// As `#[meta(logs::Verbosity(n))]` on a method, or `#[handler(meta(..))]` for all of
/// a handler's methods, it sets the verbosity of the [`Emit`] filter there (Go's
/// `logs:"verbosity=n"` tag), in place of [`Feature::verbosity`].
///
/// ```
/// use miruken::{handles, logs};
///
/// struct Heartbeat;
///
/// #[handles]
/// #[meta(logs::Verbosity(2))] // logged at TRACE
/// fn heartbeat(_beat: &Heartbeat) {}
/// ```
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Verbosity(pub u8);

impl Verbosity {
    /// The `tracing` level: `INFO` for 0, `DEBUG` for 1 and `TRACE` from 2.
    pub fn level(self) -> Level {
        match self.0 {
            0 => Level::INFO,
            1 => Level::DEBUG,
            _ => Level::TRACE,
        }
    }
}

/// The target of a [`Logger`] that belongs to no handler.
const ROOT: &str = "miruken";

/// A logger named after the handler that asks for it (Go's `logr.Logger` from
/// `logs.Factory`).
///
/// Declare it as a parameter of a method or a constructor. The handler's type name is
/// the `tracing` target of its events, so a subscriber can filter by handler
/// (`my_app::Orders=debug`). It works without [`Feature`], which only adds the filter.
///
/// ```
/// use miruken::{block_on, handles, logs::Logger, Setup};
///
/// struct Ship(u32);
///
/// #[handles]
/// fn ship(cmd: &Ship, logger: Logger) {
///     logger.log("shipping");
///     logger.v(1).log(format_args!("order {}", cmd.0)); // at DEBUG
/// }
///
/// let ctx = Setup::new().handler::<ship>().build();
/// block_on(ctx.command(&Ship(7)))?;
/// # Ok::<(), miruken::Error>(())
/// ```
///
/// Its events carry only a message. For structured fields, use the `tracing` macros
/// inside [`span`](Logger::span).
#[derive(Clone, Copy, PartialEq, Eq)]
#[must_use]
pub struct Logger {
    name: &'static str,
    verbosity: Verbosity,
}

impl Logger {
    /// A logger whose events have the target `name`, at verbosity 0.
    ///
    /// Each distinct name keeps a little memory for the life of the program once it
    /// is logged to, so don't make names up from data.
    pub fn named(name: &'static str) -> Self {
        Logger {
            name,
            verbosity: Verbosity(0),
        }
    }

    /// The logger of the type `T`.
    pub fn of<T: ?Sized>() -> Self {
        Logger::named(std::any::type_name::<T>())
    }

    /// The target of the logger's events.
    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn verbosity(&self) -> Verbosity {
        self.verbosity
    }

    /// A logger `more` verbose than this one (Go's `V(n)`, which also adds up).
    pub fn v(self, more: u8) -> Self {
        Logger {
            verbosity: Verbosity(self.verbosity.0.saturating_add(more)),
            ..self
        }
    }

    /// Whether the subscriber wants this logger's events at its verbosity.
    pub fn enabled(&self) -> bool {
        callsite::enabled(self.name, self.verbosity.level())
    }

    /// Emits `message` at the verbosity's level (Go's `Info`).
    pub fn log(&self, message: impl fmt::Display) {
        callsite::event(self.name, self.verbosity.level(), &message);
    }

    /// Emits `message` with an `error` field, at `ERROR` whatever the verbosity.
    pub fn error(&self, error: impl fmt::Display, message: impl fmt::Display) {
        callsite::error(self.name, &message, &error);
    }

    /// A new span called [`LOGGER_SPAN_NAME`] at the verbosity's level, with the
    /// logger's name as its target and in its `handler` field. `tracing` events inside
    /// it are tied to the handler.
    ///
    /// ```
    /// use miruken::logs::Logger;
    ///
    /// struct Orders;
    ///
    /// Logger::of::<Orders>()
    ///     .span()
    ///     .in_scope(|| tracing::info!(order = 7, "shipping"));
    /// ```
    pub fn span(&self) -> Span {
        callsite::span(self.name, self.verbosity.level())
    }
}

impl fmt::Debug for Logger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Logger")
            .field("name", &self.name)
            .field("verbosity", &self.verbosity.0)
            .finish()
    }
}

impl Dependency for Logger {
    async fn resolve(_composer: &Composer, spec: &DepSpec) -> Result<Self, Error> {
        Ok(Logger::named(spec.handler().unwrap_or(ROOT)))
    }
}

/// The logging filter (Go's `logs.Emit`). Usually installed through [`Feature`].
///
/// [`Verbosity`] metadata on the binding, else [`verbosity`](Emit::verbosity), decides
/// the level of the span, and the least verbose level of the "handling" and
/// "completed" events. "failed" is always an `ERROR`.
#[derive(Debug, Clone, Copy)]
pub struct Emit {
    level: Level,
    verbosity: Option<Verbosity>,
}

impl Emit {
    /// A filter whose spans have the given level.
    pub fn new(level: Level) -> Self {
        Emit {
            level,
            verbosity: None,
        }
    }

    /// The verbosity for bindings without [`Verbosity`] metadata. It replaces the
    /// level given to [`new`](Emit::new).
    #[must_use]
    pub fn verbosity(mut self, verbosity: u8) -> Self {
        self.verbosity = Some(Verbosity(verbosity));
        self
    }

    /// The level of the spans where no verbosity is set.
    pub fn level(&self) -> Level {
        self.level
    }

    fn span(level: Level, ctx: &HandleContext<'_>) -> Span {
        let handler = ctx.handler();
        let callback = ctx.callback().key();
        // `span!` needs a constant level.
        match level {
            Level::TRACE => {
                tracing::trace_span!("miruken.handle", handler, callback = %callback)
            }
            Level::DEBUG => {
                tracing::debug_span!("miruken.handle", handler, callback = %callback)
            }
            Level::INFO => tracing::info_span!("miruken.handle", handler, callback = %callback),
            Level::WARN => tracing::warn_span!("miruken.handle", handler, callback = %callback),
            Level::ERROR => {
                tracing::error_span!("miruken.handle", handler, callback = %callback)
            }
        }
    }
}

impl Default for Emit {
    fn default() -> Self {
        Emit::new(Level::INFO)
    }
}

/// `tracing::event!` at a level only known at runtime.
macro_rules! event_at {
    ($level:expr, $($arg:tt)+) => {
        match $level {
            Level::TRACE => tracing::trace!($($arg)+),
            Level::DEBUG => tracing::debug!($($arg)+),
            Level::INFO => tracing::info!($($arg)+),
            Level::WARN => tracing::warn!($($arg)+),
            Level::ERROR => tracing::error!($($arg)+),
        }
    };
}

fn micros(start: Instant) -> u64 {
    u64::try_from(start.elapsed().as_micros()).unwrap_or(u64::MAX)
}

impl Filter for Emit {
    fn order(&self) -> i32 {
        FILTER_ORDER
    }

    async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        if !ctx.callback().policy().is::<Handles>() {
            return next.pipe().await;
        }
        let verbosity = ctx.binding().metadata::<Verbosity>().copied();
        let verbosity = verbosity.or(self.verbosity);
        let span = Emit::span(verbosity.map_or(self.level, Verbosity::level), ctx);
        // `Level` orders the more verbose levels higher.
        let least = verbosity.map_or(Level::INFO, Verbosity::level);
        async move {
            event_at!(least.max(Level::DEBUG), "handling");
            let start = Instant::now();
            let out = next.pipe().await;
            let duration_us = micros(start);
            match &out {
                Ok(_) => event_at!(least, duration_us, "completed"),
                Err(e) => tracing::error!(error = %e, duration_us, "failed"),
            }
            out
        }
        .instrument(span)
        .await
    }
}

/// Installs the [`Emit`] filter globally (Go's `logs.Feature`).
///
/// ```
/// use miruken::{logs, Setup};
///
/// let ctx = Setup::new()
///     .install(logs::Feature::new().level(tracing::Level::DEBUG))
///     .build();
/// # drop(ctx);
/// ```
#[derive(Debug, Clone, Copy)]
#[must_use]
pub struct Feature {
    emit: Emit,
}

impl Feature {
    /// Spans at level `INFO`.
    pub fn new() -> Self {
        Feature {
            emit: Emit::default(),
        }
    }

    /// Sets the level of the `miruken.handle` spans. The events keep theirs.
    pub fn level(mut self, level: Level) -> Self {
        self.emit.level = level;
        self
    }

    /// Sets the default [`Verbosity`] of the spans and of the "handling" and
    /// "completed" events (Go's `logs.Verbosity`). It takes the place of
    /// [`level`](Feature::level), and `#[meta(logs::Verbosity(n))]` overrides it.
    pub fn verbosity(mut self, verbosity: u8) -> Self {
        self.emit = self.emit.verbosity(verbosity);
        self
    }
}

impl Default for Feature {
    fn default() -> Self {
        Feature::new()
    }
}

impl crate::Feature for Feature {
    fn install(self, setup: Setup) -> Setup {
        setup.filter_spec(FilterSpec::instance(self.emit))
    }
}
