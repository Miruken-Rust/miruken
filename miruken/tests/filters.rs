//! Ports of miruken-go `test/filter_test.go`.

#![allow(clippy::disallowed_names)]

mod common;

use std::sync::{Arc, Mutex};

use common::*;
use miruken::{block_on, handler, BoxFuture, Error, Filter, HandleContext, Next, Outcome, Setup};

/// Records which filters ran, in order.
#[derive(Default)]
struct Trace(Mutex<Vec<&'static str>>);

impl Trace {
    fn push(&self, s: &'static str) {
        self.0.lock().unwrap().push(s);
    }
    fn take(&self) -> Vec<&'static str> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

#[derive(Default)]
struct TraceProvider(Arc<Trace>);

#[handler]
impl TraceProvider {
    #[provides]
    fn trace(&self) -> Arc<Trace> {
        self.0.clone()
    }
}

/// Go's `LogFilter` received `logging Logging` through its `Log` method; here the
/// filter gets its dependencies through constructor injection.
struct LogFilter {
    trace: Arc<Trace>,
}

#[handler]
impl LogFilter {
    #[constructor]
    fn new(trace: Arc<Trace>) -> Self {
        LogFilter { trace }
    }
}

impl Filter for LogFilter {
    fn order(&self) -> i32 {
        1
    }
    fn next<'a>(
        &'a self,
        _ctx: &'a HandleContext<'a>,
        next: Next<'a>,
    ) -> BoxFuture<'a, Result<Outcome, Error>> {
        self.trace.push("log");
        next.pipe()
    }
}

#[derive(Default)]
struct ExceptionFilter {
    trace: Arc<Trace>,
}

#[handler]
impl ExceptionFilter {
    #[constructor]
    fn new(trace: Arc<Trace>) -> Self {
        ExceptionFilter { trace }
    }
}

impl Filter for ExceptionFilter {
    fn order(&self) -> i32 {
        2
    }
    fn next<'a>(
        &'a self,
        ctx: &'a HandleContext<'a>,
        next: Next<'a>,
    ) -> BoxFuture<'a, Result<Outcome, Error>> {
        Box::pin(async move {
            self.trace.push("exception");
            let out = next.pipe().await?;
            if ctx.callback.input::<Boo>().is_some() {
                return Err(Error::Invalid("system shutdown".into()));
            }
            Ok(out)
        })
    }
}

/// Aborts when the counter exceeds 99 (Go's `AbortFilter`).
#[derive(Default)]
struct AbortFilter;

#[handler]
impl AbortFilter {}

impl Filter for AbortFilter {
    fn order(&self) -> i32 {
        0
    }
    fn next<'a>(
        &'a self,
        ctx: &'a HandleContext<'a>,
        next: Next<'a>,
    ) -> BoxFuture<'a, Result<Outcome, Error>> {
        match ctx.callback.input::<Bar>() {
            Some(bar) if bar.count() > 99 => next.abort(),
            _ => next.pipe(),
        }
    }
}

#[derive(Default)]
struct FilteringHandler;

#[handler]
impl FilteringHandler {
    /// Go:
    /// ```go
    /// _ *struct{ handles.It; LogFilter; ExceptionFilter `filter:"required"`; AbortFilter }
    /// ```
    #[handles]
    #[filter(LogFilter)]
    #[filter(ExceptionFilter, required)]
    #[filter(AbortFilter)]
    fn handle_bar(&self, bar: &Bar, trace: Arc<Trace>) {
        trace.push("handler");
        bar.inc();
    }

    /// `#[skip_filters]` drops every filter not marked `required`.
    #[handles]
    #[skip_filters]
    #[filter(LogFilter)]
    #[filter(ExceptionFilter, required)]
    fn handle_boo(&self, boo: &Boo, trace: Arc<Trace>) {
        trace.push("handler");
        boo.inc();
    }

    /// `order = N` overrides `Filter::order`.
    #[handles]
    #[filter(LogFilter, order = 10)]
    #[filter(ExceptionFilter)]
    fn handle_baz(&self, _baz: &Baz, trace: Arc<Trace>) {
        trace.push("handler");
    }
}

fn filter_ctx(trace: Arc<Trace>) -> miruken::Context {
    Setup::new()
        .handler::<FilteringHandler>()
        .handler::<LogFilter>()
        .handler::<ExceptionFilter>()
        .handler::<AbortFilter>()
        .instance(TraceProvider(trace))
        .build()
}

#[test]
fn runs_filters_in_order() {
    block_on(async {
        let trace = Arc::new(Trace::default());
        let ctx = filter_ctx(trace.clone());
        let bar = Bar::default();
        ctx.command(&bar).await.unwrap();
        assert_eq!(bar.count(), 1);
        assert_eq!(trace.take(), ["log", "exception", "handler"]);
    })
}

#[test]
fn filters_can_abort() {
    block_on(async {
        let trace = Arc::new(Trace::default());
        let ctx = filter_ctx(trace.clone());
        let bar = Bar(Counted::new(100));
        assert!(matches!(
            ctx.command(&bar).await,
            Err(Error::NotHandled { .. })
        ));
        assert_eq!(bar.count(), 100);
        assert!(trace.take().is_empty());
    })
}

#[test]
fn skip_filters_keeps_required_ones() {
    block_on(async {
        let trace = Arc::new(Trace::default());
        let ctx = filter_ctx(trace.clone());
        let err = ctx.command(&Boo::default()).await.unwrap_err();
        assert_eq!(err.to_string(), "system shutdown");
        assert_eq!(trace.take(), ["exception", "handler"]);
    })
}

#[test]
fn explicit_order_overrides_filter_order() {
    block_on(async {
        let trace = Arc::new(Trace::default());
        let ctx = filter_ctx(trace.clone());
        ctx.command(&Baz::default()).await.unwrap();
        assert_eq!(trace.take(), ["exception", "log", "handler"]);
    })
}

#[test]
fn unresolvable_filter_means_not_handled() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<FilteringHandler>()
            .instance(TraceProvider::default())
            .build();
        assert!(matches!(
            ctx.command(&Baz::default()).await,
            Err(Error::NotHandled { .. })
        ));
    })
}

// --- handler-level and global filters --------------------------------------

#[derive(Default)]
struct Audited;

#[handler(filter(LogFilter))]
impl Audited {
    #[handles]
    fn handle_foo(&self, _foo: &Foo, trace: Arc<Trace>) {
        trace.push("handler");
    }
}

#[test]
fn handler_and_global_filters() {
    block_on(async {
        let trace = Arc::new(Trace::default());
        let ctx = Setup::new()
            .handler::<Audited>()
            .handler::<LogFilter>()
            .handler::<ExceptionFilter>()
            .filter::<ExceptionFilter>()
            .instance(TraceProvider(trace.clone()))
            .build();
        ctx.command(&Foo::default()).await.unwrap();
        assert_eq!(trace.take(), ["log", "exception", "handler"]);
    })
}
