//! Ports of miruken-go `test/result_test.go`, and stopping dispatch with a
//! `HandleResult` (Go's `result.stop || (result.handled && !greedy)`).

#![allow(clippy::disallowed_names)]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use common::*;
use miruken::{
    block_on, handler, Callback, Error, Filter, HandleContext, HandleResult, Next, Outcome, Setup,
};

const HANDLED: HandleResult = HandleResult::HANDLED;
const HANDLED_AND_STOP: HandleResult = HandleResult::HANDLED_AND_STOP;
const NOT_HANDLED: HandleResult = HandleResult::NOT_HANDLED;
const NOT_HANDLED_AND_STOP: HandleResult = HandleResult::NOT_HANDLED_AND_STOP;

fn bad(msg: &str) -> Error {
    Error::Invalid(msg.into())
}

/// Checks `result.or(other)` (or `and`) against the expected table, in Go's order:
/// `Handled`, `HandledAndStop`, `NotHandled`, `NotHandledAndStop`.
fn check(
    result: HandleResult,
    op: fn(HandleResult, HandleResult) -> HandleResult,
    expected: [HandleResult; 4],
) {
    let others = [HANDLED, HANDLED_AND_STOP, NOT_HANDLED, NOT_HANDLED_AND_STOP];
    for (other, expected) in others.into_iter().zip(expected) {
        let actual = op(result.clone(), other.clone()).without_error();
        assert_eq!(actual, expected, "{result:?} with {other:?}");
    }
}

// --- Or ----------------------------------------------------------------------

#[test]
fn handled_or() {
    check(
        HANDLED,
        HandleResult::or,
        [HANDLED, HANDLED_AND_STOP, HANDLED, HANDLED_AND_STOP],
    );
}

#[test]
fn handled_error_or() {
    check(
        HANDLED.with_error(bad("bad")),
        HandleResult::or,
        [
            HANDLED_AND_STOP,
            HANDLED_AND_STOP,
            HANDLED_AND_STOP,
            HANDLED_AND_STOP,
        ],
    );
}

#[test]
fn handled_and_stop_or() {
    check(
        HANDLED_AND_STOP,
        HandleResult::or,
        [
            HANDLED_AND_STOP,
            HANDLED_AND_STOP,
            HANDLED_AND_STOP,
            HANDLED_AND_STOP,
        ],
    );
}

#[test]
fn not_handled_or() {
    check(
        NOT_HANDLED,
        HandleResult::or,
        [HANDLED, HANDLED_AND_STOP, NOT_HANDLED, NOT_HANDLED_AND_STOP],
    );
}

#[test]
fn not_handled_and_stop_or() {
    check(
        NOT_HANDLED_AND_STOP,
        HandleResult::or,
        [
            HANDLED_AND_STOP,
            HANDLED_AND_STOP,
            NOT_HANDLED_AND_STOP,
            NOT_HANDLED_AND_STOP,
        ],
    );
}

// --- And ---------------------------------------------------------------------

#[test]
fn handled_and() {
    check(
        HANDLED,
        HandleResult::and,
        [HANDLED, HANDLED_AND_STOP, NOT_HANDLED, NOT_HANDLED_AND_STOP],
    );
}

#[test]
fn handled_and_stop_and() {
    check(
        HANDLED_AND_STOP,
        HandleResult::and,
        [
            HANDLED_AND_STOP,
            HANDLED_AND_STOP,
            NOT_HANDLED_AND_STOP,
            NOT_HANDLED_AND_STOP,
        ],
    );
}

#[test]
fn not_handled_and() {
    check(
        NOT_HANDLED,
        HandleResult::and,
        [
            NOT_HANDLED,
            NOT_HANDLED_AND_STOP,
            NOT_HANDLED,
            NOT_HANDLED_AND_STOP,
        ],
    );
}

#[test]
fn not_handled_and_stop_and() {
    check(
        NOT_HANDLED_AND_STOP,
        HandleResult::and,
        [
            NOT_HANDLED_AND_STOP,
            NOT_HANDLED_AND_STOP,
            NOT_HANDLED_AND_STOP,
            NOT_HANDLED_AND_STOP,
        ],
    );
}

// --- errors ------------------------------------------------------------------

#[test]
fn errors_combine() {
    let result = HANDLED
        .with_error(bad("bad"))
        .or(NOT_HANDLED.with_error(bad("argument")));
    assert!(result.is_error());
    assert!(result.is_handled());
    assert!(result.is_stop());
    let Some(Error::Multiple(errors)) = result.error() else {
        panic!("expected multiple errors: {result:?}");
    };
    let messages: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
    assert_eq!(messages, ["bad", "argument"]);
    assert_eq!(result.error().unwrap().to_string(), "bad\nargument");
}

#[test]
fn errors_flatten_when_combined_again() {
    let result = NOT_HANDLED
        .with_error(bad("a"))
        .or(NOT_HANDLED.with_error(bad("b")))
        .and(NOT_HANDLED.with_error(bad("c")));
    let Some(Error::Multiple(errors)) = result.into_error() else {
        panic!("expected multiple errors");
    };
    assert_eq!(errors.len(), 3);
}

#[test]
fn with_error_stops_and_without_error_keeps_stop() {
    let result = HANDLED.with_error(bad("bad"));
    assert!(result.is_stop() && result.is_handled() && result.is_error());
    assert_eq!(result.error().unwrap().to_string(), "bad");
    assert_eq!(result.without_error(), HANDLED_AND_STOP);
    assert_eq!(NOT_HANDLED.without_error(), NOT_HANDLED);
}

// --- blocks ------------------------------------------------------------------

#[test]
fn then_runs_unless_stopped() {
    assert_eq!(NOT_HANDLED.then(|| HANDLED), HANDLED);
    assert_eq!(HANDLED.then(|| NOT_HANDLED_AND_STOP), HANDLED_AND_STOP);
    assert_eq!(
        NOT_HANDLED_AND_STOP.then(|| panic!("not called")),
        NOT_HANDLED_AND_STOP
    );
    assert_eq!(NOT_HANDLED.then_if(false, || HANDLED), NOT_HANDLED);
    assert_eq!(NOT_HANDLED.then_if(true, || HANDLED), HANDLED);
    assert_eq!(
        HANDLED_AND_STOP.then_if(true, || panic!("not called")),
        HANDLED_AND_STOP
    );
}

#[test]
fn otherwise_runs_unless_handled_or_stopped() {
    assert_eq!(NOT_HANDLED.otherwise(|| HANDLED_AND_STOP), HANDLED_AND_STOP);
    assert_eq!(HANDLED.otherwise(|| panic!("not called")), HANDLED);
    assert_eq!(
        NOT_HANDLED_AND_STOP.otherwise(|| panic!("not called")),
        NOT_HANDLED_AND_STOP
    );
    // `otherwise` replaces the result; it doesn't combine.
    let failed = NOT_HANDLED.otherwise(|| NOT_HANDLED.with_error(bad("x")));
    assert_eq!(failed.without_error(), NOT_HANDLED_AND_STOP);

    assert_eq!(
        HANDLED.otherwise_if(false, || panic!("not called")),
        HANDLED
    );
    assert_eq!(
        HANDLED.otherwise_if(true, || NOT_HANDLED_AND_STOP),
        HANDLED_AND_STOP
    );
    assert_eq!(NOT_HANDLED.otherwise_if(false, || HANDLED), HANDLED);
    assert_eq!(
        NOT_HANDLED_AND_STOP.otherwise_if(true, || panic!("not called")),
        NOT_HANDLED_AND_STOP
    );
}

#[test]
fn otherwise_handled_if() {
    assert_eq!(NOT_HANDLED.otherwise_handled_if(true), HANDLED);
    assert_eq!(NOT_HANDLED.otherwise_handled_if(false), NOT_HANDLED);
    assert_eq!(
        NOT_HANDLED_AND_STOP.otherwise_handled_if(true),
        HANDLED_AND_STOP
    );
    assert_eq!(HANDLED.otherwise_handled_if(false), HANDLED);
    let failed = NOT_HANDLED.with_error(bad("x")).otherwise_handled_if(true);
    assert!(failed.is_error());
    assert_eq!(failed.without_error(), HANDLED_AND_STOP);
}

#[test]
fn or_else_evaluates_only_when_not_handled() {
    assert_eq!(HANDLED.or_else(|| panic!("not called")), HANDLED);
    assert_eq!(
        HANDLED_AND_STOP
            .with_error(bad("dropped"))
            .or_else(|| panic!("not called")),
        HANDLED_AND_STOP
    );
    assert_eq!(
        NOT_HANDLED.or_else(|| NOT_HANDLED_AND_STOP),
        NOT_HANDLED_AND_STOP
    );
    // Like Go's `OrBlock`, the other result's handled flag is not taken.
    assert_eq!(NOT_HANDLED.or_else(|| HANDLED), NOT_HANDLED);
}

#[test]
fn from_bool() {
    assert_eq!(HandleResult::from(true), HANDLED);
    assert_eq!(HandleResult::from(false), NOT_HANDLED);
    assert_eq!(HandleResult::default(), NOT_HANDLED);
}

// --- stopping dispatch -------------------------------------------------------

/// Handles a `Foo` and stops a greedy dispatch after itself.
#[derive(Default)]
struct StopFoo;

#[handler]
impl StopFoo {
    #[handles]
    fn foo(&self, foo: &Foo) -> HandleResult {
        foo.inc();
        HandleResult::HANDLED_AND_STOP
    }
}

/// Vetoes a `Bar` without handling it.
#[derive(Default)]
struct VetoBar;

#[handler]
impl VetoBar {
    #[handles]
    fn bar(&self, _bar: &Bar) -> HandleResult {
        HandleResult::NOT_HANDLED_AND_STOP
    }
}

/// Counts every `Foo` and `Bar`.
#[derive(Default)]
struct CountAll;

#[handler]
impl CountAll {
    #[handles]
    fn foo(&self, foo: &Foo) {
        foo.inc();
    }

    #[handles]
    fn bar(&self, bar: &Bar) {
        bar.inc();
    }
}

#[test]
fn handled_and_stop_ends_a_greedy_dispatch() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<StopFoo>()
            .handler::<CountAll>()
            .build();
        let foo = Foo::default();
        ctx.command_all(&foo).await.unwrap();
        assert_eq!(foo.count(), 1);

        // Registered after another handler, it stops only what follows it.
        let ctx = Setup::new()
            .handler::<CountAll>()
            .handler::<StopFoo>()
            .build();
        let foo = Foo::default();
        ctx.command_all(&foo).await.unwrap();
        assert_eq!(foo.count(), 2);
    })
}

#[test]
fn handled_and_stop_reports_the_result() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<StopFoo>()
            .handler::<CountAll>()
            .build();
        let foo = Foo::default();
        let result = ctx.handle(&mut Callback::handles(&foo), true).await;
        assert_eq!(result, HANDLED_AND_STOP);
        assert_eq!(foo.count(), 1);
    })
}

#[test]
fn not_handled_and_stop_vetoes_a_command() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<VetoBar>()
            .handler::<CountAll>()
            .build();
        let bar = Bar::default();
        let err = ctx.command(&bar).await.unwrap_err();
        assert!(matches!(err, Error::NotHandled { .. }), "{err}");
        assert_eq!(bar.count(), 0);
        let result = ctx.handle(&mut Callback::handles(&bar), false).await;
        assert_eq!(result, NOT_HANDLED_AND_STOP);
        // Greedy too.
        assert!(ctx.command_all(&bar).await.is_err());
        assert_eq!(bar.count(), 0);
    })
}

#[test]
fn stops_through_registered_instances() {
    block_on(async {
        let ctx = Setup::new()
            .instance(VetoBar)
            .instance(StopFoo)
            .instance(CountAll)
            .build();
        let (foo, bar) = (Foo::default(), Bar::default());
        ctx.command_all(&foo).await.unwrap();
        assert!(ctx.command(&bar).await.is_err());
        assert_eq!((foo.count(), bar.count()), (1, 0));
    })
}

/// Passes every outcome through, stop included.
#[derive(Default)]
struct PassFilter(AtomicUsize);

#[handler]
impl PassFilter {}

impl Filter for PassFilter {
    async fn next(&self, _ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        self.0.fetch_add(1, Ordering::SeqCst);
        next.pipe().await
    }
}

#[derive(Default)]
struct FilteredStop;

#[handler]
impl FilteredStop {
    #[handles]
    #[filter(PassFilter)]
    fn foo(&self, foo: &Foo) -> HandleResult {
        foo.inc();
        HandleResult::HANDLED_AND_STOP
    }

    #[handles]
    #[filter(PassFilter)]
    fn bar(&self, _bar: &Bar) -> HandleResult {
        HandleResult::NOT_HANDLED_AND_STOP
    }
}

#[test]
fn stops_through_filters() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<FilteredStop>()
            .handler::<PassFilter>()
            .handler::<CountAll>()
            .build();
        let (foo, bar) = (Foo::default(), Bar::default());
        ctx.command_all(&foo).await.unwrap();
        assert_eq!(foo.count(), 1);
        assert!(ctx.command(&bar).await.is_err());
        assert_eq!(bar.count(), 0);
    })
}

#[test]
fn stops_through_context_handlers() {
    block_on(async {
        let root = Setup::new().handler::<CountAll>().build();
        let ctx = root.child();
        ctx.add_handler(StopFoo);
        ctx.add_handler(VetoBar);
        let (foo, bar) = (Foo::default(), Bar::default());
        ctx.command_all(&foo).await.unwrap();
        assert_eq!(foo.count(), 1);
        assert!(ctx.command_all(&bar).await.is_err());
        assert_eq!(bar.count(), 0);
        // A child context sees its parent's handlers.
        let child = ctx.child();
        child.command_all(&foo).await.unwrap();
        assert_eq!(foo.count(), 2);
    })
}

/// A batcher that also handles `Foo` and stops there.
#[derive(Default)]
struct StopBatcher(AtomicUsize);

#[handler]
impl StopBatcher {
    #[handles]
    fn foo(&self, foo: &Foo) -> HandleResult {
        self.0.fetch_add(1, Ordering::SeqCst);
        foo.inc();
        HandleResult::HANDLED_AND_STOP
    }
}

impl miruken::Batcher for StopBatcher {
    type Output = ();

    async fn complete(&self, _composer: &miruken::Composer) -> Result<(), Error> {
        Ok(())
    }
}

#[test]
fn stops_through_batcher_handlers() {
    block_on(async {
        let ctx = Setup::new().handler::<CountAll>().build();
        let foo = Arc::new(Foo::default());
        let seen = foo.clone();
        let batcher = ctx
            .batch(|batch| async move {
                let batcher = batch.batch_handler::<StopBatcher>().unwrap();
                batch.command_all(&*seen).await.unwrap();
                batcher
            })
            .await
            .unwrap();
        assert_eq!(foo.count(), 1);
        assert_eq!(batcher.0.load(Ordering::SeqCst), 1);
    })
}

// --- errors stop (Go's handles_test "NotHandled With Error", filter_test
// SingletonErrorHandler) -------------------------------------------------------

#[derive(Default)]
struct CountedFoo;

#[handler]
impl CountedFoo {
    /// Go: `HandleCounted(_ *handles.It, counter Counter) (Counter, HandleResult)`
    #[handles]
    fn foo(&self, foo: &Foo) -> HandleResult {
        match foo.inc() {
            c if c % 3 == 0 => HandleResult::NOT_HANDLED
                .with_error(Error::Invalid(format!("{c} is divisible by 3"))),
            c if c % 2 == 0 => HandleResult::NOT_HANDLED,
            _ => HandleResult::HANDLED,
        }
    }
}

#[test]
fn not_handled_with_error() {
    block_on(async {
        let ctx = Setup::new().handler::<CountedFoo>().build();
        let foo = Foo::default();
        foo.inc();
        foo.inc();
        let result = ctx.handle(&mut Callback::handles(&foo), false).await;
        assert!(result.is_error());
        assert_eq!(result.error().unwrap().to_string(), "3 is divisible by 3");
        assert_eq!(result.without_error(), NOT_HANDLED_AND_STOP);
    })
}

static ERROR_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Go's `SingletonErrorHandler`: its constructor fails the first time.
struct SingletonErrorHandler;

#[handler(single)]
impl SingletonErrorHandler {
    #[constructor]
    fn new() -> Result<Self, Error> {
        match ERROR_COUNT.fetch_add(1, Ordering::SeqCst) {
            0 => Err(Error::Invalid("something bad".into())),
            _ => Ok(SingletonErrorHandler),
        }
    }

    #[handles]
    fn boo(&self, boo: &Boo) {
        boo.inc();
    }
}

#[test]
fn singleton_error() {
    block_on(async {
        let ctx = Setup::new().handler::<SingletonErrorHandler>().build();
        let boo = Boo::default();
        let result = ctx.handle(&mut Callback::handles(&boo), false).await;
        assert!(result.is_error());
        assert_eq!(result.error().unwrap().to_string(), "something bad");
        assert_eq!(result.without_error(), NOT_HANDLED_AND_STOP);
        let result = ctx.handle(&mut Callback::handles(&boo), false).await;
        assert_eq!(result, HANDLED);
        assert_eq!(boo.count(), 1);
    })
}

static PANIC_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Go's `SingletonErrorHandler` "Panic" case: its constructor fails, then panics.
struct SingletonPanicHandler;

#[handler(single)]
impl SingletonPanicHandler {
    #[constructor]
    fn new() -> Result<Self, Error> {
        match PANIC_COUNT.fetch_add(1, Ordering::SeqCst) {
            0 => Err(Error::Invalid("something bad".into())),
            1 => panic!("something bad"),
            _ => Ok(SingletonPanicHandler),
        }
    }

    #[handles]
    fn bam(&self, bam: &Bam) {
        bam.inc();
    }
}

#[test]
fn singleton_panic() {
    block_on(async {
        let ctx = Setup::new().handler::<SingletonPanicHandler>().build();
        let bam = Bam::default();
        let result = ctx.handle(&mut Callback::handles(&bam), false).await;
        assert_eq!(result.error().unwrap().to_string(), "something bad");
        assert_eq!(result.without_error(), NOT_HANDLED_AND_STOP);
        // Panics surface as errors through the api (Go's `single: panic: ..`).
        let err = ctx.post(&bam).await.unwrap_err();
        assert_eq!(err.to_string(), "post: panic: something bad");
        let result = ctx.handle(&mut Callback::handles(&bam), false).await;
        assert_eq!(result, HANDLED);
        assert_eq!(bam.count(), 1);
    })
}
