//! Logging of handled callbacks with [`tracing`] (Go's `logs` package).
//!
//! Install [`Feature`] to wrap every `#[handles]` invocation in a `miruken.handle`
//! span carrying the handler type and the callback key. Inside the span the filter
//! emits a `debug` "handling" event before the handler runs, then an `info`
//! "completed" event (with `duration_us`) on success or an `error` "failed" event
//! (with `error` and `duration_us`) on failure. A handler's own `tracing` events nest
//! inside the span, which replaces Go's loggers named after the handler type.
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

use std::time::Instant;

use tracing::{Instrument, Level, Span};

use crate::{Error, Filter, FilterSpec, HandleContext, Handles, Next, Outcome, Setup};

/// Where [`Emit`] runs in the pipeline: outside validation
/// ([`validates::FILTER_ORDER`](crate::validates::FILTER_ORDER)), so rejected
/// commands are logged as failures.
pub const FILTER_ORDER: i32 = crate::filter::stage::LOGGING;

/// The span name of a handled callback.
pub const SPAN_NAME: &str = "miruken.handle";

/// The logging filter (Go's `logs.Emit`). Usually installed through [`Feature`].
#[derive(Debug, Clone, Copy)]
pub struct Emit {
    level: Level,
}

impl Emit {
    /// A filter whose spans have the given level.
    pub fn new(level: Level) -> Self {
        Emit { level }
    }

    /// The level of the spans.
    pub fn level(&self) -> Level {
        self.level
    }

    fn span(&self, ctx: &HandleContext<'_>) -> Span {
        let handler = ctx.handler();
        let callback = ctx.callback().key();
        // `span!` needs a constant level.
        match self.level {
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
        let span = self.span(ctx);
        async move {
            tracing::debug!("handling");
            let start = Instant::now();
            let out = next.pipe().await;
            let duration_us = micros(start);
            match &out {
                Ok(_) => tracing::info!(duration_us, "completed"),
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
    level: Level,
}

impl Feature {
    /// Spans at level `INFO`.
    pub fn new() -> Self {
        Feature { level: Level::INFO }
    }

    /// Sets the level of the `miruken.handle` spans (Go's `logs.Verbosity`).
    pub fn level(mut self, level: Level) -> Self {
        self.level = level;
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
        setup.filter_spec(FilterSpec::instance(Emit::new(self.level)))
    }
}
