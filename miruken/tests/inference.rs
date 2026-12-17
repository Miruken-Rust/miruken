//! Inference: handler types registered with `Setup::handler` (Go's `setup.Specs`) are
//! dispatched like Go's `inferenceHandler` (`infer.go`): the registry's bindings are
//! indexed by policy and key, and a matching method resolves every instance of the
//! handler type, once per dispatch, and hands the callback to each.

#![allow(clippy::disallowed_names)]

mod common;

use std::any::Any;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use miruken::{
    block_on, handler, handles, Callback, Composer, Error, HandleResult, Handler, Handles,
    Instance, Key, Policy, PolicyRef, Setup, Variance,
};

// --- I1: dispatch order through the index ---------------------------------------------

/// A message recording which bindings saw it.
#[derive(Default)]
struct Trace(Mutex<Vec<&'static str>>);

impl Trace {
    fn push(&self, step: &'static str) {
        self.0.lock().unwrap().push(step);
    }
    fn take(&self) -> Vec<&'static str> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

#[derive(Default)]
struct ExactFirst;

#[handler]
impl ExactFirst {
    #[handles]
    fn trace(t: &Trace) {
        t.push("exact-first");
    }
}

#[derive(Default)]
struct AnyThenExact;

#[handler]
impl AnyThenExact {
    #[handles]
    fn any(cb: &dyn Any) -> HandleResult {
        match cb.downcast_ref::<Trace>() {
            Some(t) => {
                t.push("any");
                HandleResult::HANDLED
            }
            None => HandleResult::NOT_HANDLED,
        }
    }

    #[handles]
    fn exact(t: &Trace) {
        t.push("exact-after-any");
    }
}

/// A hand-written handler, registered between typed ones.
struct RawTrace;

impl Handler for RawTrace {
    async fn handle(&self, cb: &mut Callback<'_>, _greedy: bool, _c: &Composer) -> HandleResult {
        match cb.input::<Trace>() {
            Some(t) => {
                t.push("raw");
                HandleResult::HANDLED
            }
            None => HandleResult::NOT_HANDLED,
        }
    }
}

#[derive(Default)]
struct ExactLast;

#[handler]
impl ExactLast {
    #[handles]
    fn trace(t: &Trace) {
        t.push("exact-last");
    }
}

/// The types come together, where the first matching one was registered, most specific
/// binding first; a type's methods go together, where its first binding stands. Instances
/// and raw handlers keep their place.
#[test]
fn index_orders_types_by_specificity() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<ExactFirst>()
            .handler::<AnyThenExact>()
            .raw(RawTrace)
            .instance(ExactLast)
            .build();
        let trace = Trace::default();
        ctx.command_all(&trace).await.unwrap();
        assert_eq!(
            trace.take(),
            ["exact-first", "exact-after-any", "any", "raw", "exact-last"]
        );
        ctx.command(&trace).await.unwrap();
        assert_eq!(trace.take(), ["exact-first"]);

        // A raw handler keeps its place when it comes first.
        let ctx = Setup::new()
            .raw(RawTrace)
            .handler::<AnyThenExact>()
            .handler::<ExactFirst>()
            .build();
        ctx.command_all(&trace).await.unwrap();
        assert_eq!(
            trace.take(),
            ["raw", "exact-after-any", "any", "exact-first"]
        );
        let ctx = Setup::new()
            .handler::<AnyThenExact>()
            .handler::<ExactFirst>()
            .build();
        ctx.command(&trace).await.unwrap();
        assert_eq!(trace.take(), ["exact-after-any"]);
    })
}

/// A contravariant policy for group constraints.
struct Checks;

impl Policy for Checks {
    const VARIANCE: Variance = Variance::Contravariant;
}

#[derive(Default)]
struct Grouped;

#[handler]
impl Grouped {
    #[policy(Checks, group = "strict")]
    fn strict(t: &Trace) {
        t.push("strict");
    }

    #[policy(Checks)]
    fn always(t: &Trace) {
        t.push("always");
    }

    #[provides(named = "primary")]
    fn primary() -> String {
        "primary".into()
    }

    #[provides(named = "backup")]
    fn backup() -> String {
        "backup".into()
    }

    #[maps(to = "debug")]
    fn debug(_any: &dyn Any) -> String {
        "anything".into()
    }

    #[maps(to = "debug")]
    fn debug_foo(foo: &Foo) -> String {
        format!("foo {}", foo.count())
    }
}

#[test]
fn index_honors_groups_names_and_any_pairs() {
    block_on(async {
        let ctx = Setup::new().handler::<Grouped>().build();
        let trace = Trace::default();
        ctx.policy::<Checks>().command_all(&trace).await.unwrap();
        assert_eq!(trace.take(), ["always"]);

        let mut cb = Callback::with_input(PolicyRef::of::<Checks>(), Key::of::<Trace>(), &trace)
            .group("strict");
        assert!(ctx.handle(&mut cb, true).await.is_handled());
        assert_eq!(trace.take(), ["strict"]);

        let backup = ctx
            .resolve_named::<String>("backup")
            .await
            .unwrap()
            .unwrap();
        assert_eq!(*backup, "backup");
        assert!(ctx
            .resolve_named::<String>("other")
            .await
            .unwrap()
            .is_none());

        // `maps` keys with an `Any` part match any source, after an exact one.
        assert_eq!(
            ctx.map_to::<String>(&Bar::default(), "debug")
                .await
                .unwrap(),
            "anything"
        );
        assert_eq!(
            ctx.map_to::<String>(&Foo::default(), "debug")
                .await
                .unwrap(),
            "foo 0"
        );
    })
}

// --- I2: dispatch through resolved instances ------------------------------------------

static TWICE_BUILT: AtomicUsize = AtomicUsize::new(0);

/// A transient handler with two bindings matching one `Foo`.
struct Twice {
    id: usize,
}

#[handler]
impl Twice {
    #[constructor]
    fn new() -> Self {
        Twice {
            id: TWICE_BUILT.fetch_add(1, Ordering::SeqCst) + 1,
        }
    }

    #[handles]
    fn foo(&self, foo: &Foo) {
        foo.inc();
        assert_eq!(self.id, TWICE_BUILT.load(Ordering::SeqCst));
    }

    #[handles]
    fn any(&self, cb: &dyn Any) -> HandleResult {
        match cb.downcast_ref::<Foo>() {
            Some(foo) => {
                foo.inc();
                assert_eq!(self.id, TWICE_BUILT.load(Ordering::SeqCst));
                HandleResult::HANDLED
            }
            None => HandleResult::NOT_HANDLED,
        }
    }
}

#[test]
fn a_transient_is_constructed_once_per_dispatch() {
    block_on(async {
        let ctx = Setup::new().handler::<Twice>().build();
        let foo = Foo::default();
        ctx.command_all(&foo).await.unwrap();
        assert_eq!(foo.count(), 2, "both methods ran");
        assert_eq!(TWICE_BUILT.load(Ordering::SeqCst), 1, "on one instance");
        ctx.command(&foo).await.unwrap();
        assert_eq!(foo.count(), 3);
        assert_eq!(TWICE_BUILT.load(Ordering::SeqCst), 2);
    })
}

/// Counts the `Foo` commands it sees.
#[derive(Default)]
struct Tally(Counted);

#[handler]
impl Tally {
    #[handles]
    fn foo(&self, foo: &Foo) {
        foo.inc();
        self.0.inc();
    }
}

/// Provides a second `Tally`.
#[derive(Default)]
struct TallyFactory;

#[handler]
impl TallyFactory {
    #[provides]
    fn tally() -> Tally {
        Tally(Counted::new(100))
    }
}

#[test]
fn every_resolved_instance_handles_greedy_calls() {
    block_on(async {
        // Its constructor and a #[provides] method.
        let ctx = Setup::new()
            .handler::<Tally>()
            .handler::<TallyFactory>()
            .build();
        let foo = Foo::default();
        ctx.command_all(&foo).await.unwrap();
        assert_eq!(foo.count(), 2);
        ctx.command(&foo).await.unwrap();
        assert_eq!(foo.count(), 3);

        // An explicit instance and the type: the instance isn't inferred again
        // (Go's `provides.Explicit`), so it sees the command once.
        let tally = Arc::new(Tally::default());
        let ctx = Setup::new()
            .shared(tally.clone())
            .handler::<Tally>()
            .build();
        let foo = Foo::default();
        ctx.command_all(&foo).await.unwrap();
        assert_eq!(foo.count(), 2);
        assert_eq!(tally.0.count(), 1);
        ctx.command(&foo).await.unwrap();
        assert_eq!(foo.count(), 3);
        assert_eq!(tally.0.count(), 2, "the instance comes first");
        // Resolution still answers with the instance (and a constructed one).
        assert_eq!(ctx.resolve_all::<Tally>().await.unwrap().len(), 2);
    })
}

#[derive(Default)]
struct Session(Counted);

#[handler(scoped)]
impl Session {
    #[handles]
    fn foo(&self, _foo: &Foo) {
        self.0.inc();
    }
}

#[test]
fn a_scoped_handler_is_the_contexts_instance() {
    block_on(async {
        let root = Setup::new().handler::<Session>().build();
        let child = root.child();
        child.command(&Foo::default()).await.unwrap();
        child.command(&Foo::default()).await.unwrap();
        assert_eq!(child.require::<Session>().await.unwrap().0.count(), 2);
        assert_eq!(root.require::<Session>().await.unwrap().0.count(), 0);
    })
}

struct NeedsBaz;

#[handler]
impl NeedsBaz {
    #[constructor]
    fn new(_baz: Arc<Baz>) -> Self {
        NeedsBaz
    }

    #[handles]
    fn foo(_foo: &Foo) {}
}

#[test]
fn an_unconstructible_handler_does_not_handle() {
    block_on(async {
        let ctx = Setup::new().handler::<NeedsBaz>().build();
        assert!(matches!(
            ctx.command(&Foo::default()).await,
            Err(Error::NotHandled { .. })
        ));
    })
}

#[handles]
fn bump(foo: &Foo) {
    foo.inc();
}

trait Counter: Send + Sync {
    fn total(&self) -> usize;
}

#[derive(Default)]
struct Meter(Counted);

impl Counter for Meter {
    fn total(&self) -> usize {
        self.0.count()
    }
}

#[handler(implements(dyn Counter))]
impl Meter {}

#[derive(Default)]
struct MeterFactory;

#[handler]
impl MeterFactory {
    #[provides]
    fn meter() -> Meter {
        Meter(Counted::new(7))
    }
}

#[test]
fn functions_and_implements_bindings_are_inferred() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<bump>()
            .handler::<Meter>()
            .handler::<MeterFactory>()
            .build();
        let foo = Foo::default();
        ctx.command(&foo).await.unwrap();
        assert_eq!(foo.count(), 1);

        let counters = ctx.resolve_all::<dyn Counter>().await.unwrap();
        let mut totals: Vec<_> = counters.iter().map(|c| c.total()).collect();
        totals.sort_unstable();
        assert_eq!(totals, [0, 7], "every instance of Meter");
        assert!(ctx.resolve::<dyn Counter>().await.unwrap().is_some());
    })
}

// --- I3: Go's inference tests ---------------------------------------------------------

/// Go's `CounterHandler` (`test/handles_test.go`).
#[derive(Default)]
struct CounterHandler;

#[handler]
impl CounterHandler {
    #[handles]
    fn foo(foo: &Foo) -> Result<HandleResult, Error> {
        match foo.inc() {
            c if c % 3 == 0 => Err(Error::Invalid(format!("{c} is divisible by 3"))),
            c if c % 2 == 0 => Ok(HandleResult::NOT_HANDLED),
            _ => Ok(HandleResult::HANDLED),
        }
    }
}

/// Go's `SpecificationHandler`.
#[derive(Default)]
struct SpecificationHandler;

#[handler]
impl SpecificationHandler {
    #[handles]
    fn foo(foo: &Foo) {
        foo.inc();
    }
}

#[test]
fn go_handles_command_through_inference() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<CounterHandler>()
            .handler::<SpecificationHandler>()
            .build();
        // Go: Command / Single / Invariant.
        let foo = Foo::default();
        ctx.command(&foo).await.unwrap();
        assert_eq!(foo.count(), 1);
        // Go: Command / All / Invariant: CounterHandler (1), SpecificationHandler (2).
        let foo = Foo::default();
        ctx.command_all(&foo).await.unwrap();
        assert_eq!(foo.count(), 2);
    })
}

#[test]
fn go_provides_infer_invariant() {
    block_on(async {
        let ctx = Setup::new().handler::<SpecificationHandler>().build();
        let foo = Foo::default();
        let mut cb = Callback::with_input(PolicyRef::of::<Handles>(), Key::of::<Foo>(), &foo);
        assert_eq!(ctx.handle(&mut cb, false).await, HandleResult::HANDLED);
        assert_eq!(foo.count(), 1);
    })
}

/// Go's `FooProvider` (`test/provides_test.go`).
#[derive(Default)]
struct FooProvider {
    foo: Arc<Foo>,
}

#[handler]
impl FooProvider {
    #[provides]
    fn foo(&self) -> Arc<Foo> {
        self.foo.inc();
        self.foo.clone()
    }
}

/// Go's `ListProvider`; `[]*Foo` and `[2]*Bar` both answer `Counter` in Go
/// (covariance). Rust has none, so both methods provide `dyn Counted2`.
#[derive(Default)]
struct ListProvider;

trait Counted2: Send + Sync {}
impl Counted2 for Foo {}
impl Counted2 for Bar {}

#[handler]
impl ListProvider {
    #[provides]
    fn foos() -> Vec<Arc<Foo>> {
        vec![
            Arc::new(Foo(Counted::new(1))),
            Arc::new(Foo(Counted::new(2))),
        ]
    }

    #[provides]
    fn foo_counters() -> Vec<Arc<dyn Counted2>> {
        vec![
            Arc::new(Foo(Counted::new(1))),
            Arc::new(Foo(Counted::new(2))),
        ]
    }

    #[provides]
    fn bar_counters() -> Vec<Arc<dyn Counted2>> {
        vec![
            Arc::new(Bar(Counted::new(3))),
            Arc::new(Bar(Counted::new(4))),
        ]
    }
}

/// Go's `MultiProvider`: a single, counting its construction in `foo`.
struct MultiProvider {
    foo: Arc<Foo>,
}

#[handler]
impl MultiProvider {
    #[constructor(single)]
    fn new() -> Self {
        let foo = Arc::new(Foo::default());
        foo.inc();
        MultiProvider { foo }
    }

    #[provides]
    fn foo(&self) -> Arc<Foo> {
        self.foo.inc();
        self.foo.clone()
    }
}

/// Go's `SpecificationProvider`: depends on a `Baz` nobody provides.
struct SpecificationProvider {
    foo: Arc<Foo>,
}

#[handler]
impl SpecificationProvider {
    #[constructor]
    fn new(baz: Arc<Baz>) -> Self {
        SpecificationProvider {
            foo: Arc::new(Foo(Counted::new(baz.count()))),
        }
    }

    #[provides]
    fn foo(&self) -> Arc<Foo> {
        self.foo.inc();
        self.foo.clone()
    }
}

/// Go's `OpenProvider`, reduced to the `Foo` key.
#[derive(Default)]
struct OpenProvider {
    foo: Arc<Foo>,
}

#[handler]
impl OpenProvider {
    #[provides(any, single)]
    fn provide(&self, key: &Key) -> Option<Instance> {
        key.is::<Foo>().then(|| {
            self.foo.inc();
            Instance::of(self.foo.clone())
        })
    }
}

/// Go's `SimpleAsyncProvider`.
#[derive(Default)]
struct SimpleAsyncProvider;

#[handler]
impl SimpleAsyncProvider {
    #[provides]
    async fn foo() -> Foo {
        Foo(Counted::new(1))
    }
}

#[test]
fn go_provides_infer_open() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<FooProvider>()
            .handler::<ListProvider>()
            .handler::<MultiProvider>()
            .handler::<OpenProvider>()
            .handler::<SimpleAsyncProvider>()
            .handler::<SpecificationProvider>()
            .build();
        let foo = ctx.resolve_all::<Foo>().await.unwrap();
        // 1 from FooProvider.foo
        // 2 from ListProvider.foos
        // 1 from MultiProvider.foo
        // 1 from OpenProvider.provide
        // 1 from SimpleAsyncProvider.foo
        // None from SpecificationProvider.foo since it depends on an unsatisfied Baz
        // 6 total
        assert_eq!(foo.len(), 6);
    })
}

#[test]
fn go_provides_infer_disable() {
    block_on(async {
        // Go: `WithoutInference().Handlers(new(FooProvider))` leaves a `Foo` unhandled.
        let ctx = Setup::new()
            .without_inference()
            .handler::<SpecificationHandler>()
            .handler::<FooProvider>()
            .build();
        let foo = Foo::default();
        assert!(matches!(
            ctx.command(&foo).await,
            Err(Error::NotHandled { .. })
        ));
        assert!(ctx.resolve::<Foo>().await.unwrap().is_none());
        // The types are still constructed for injection ...
        assert!(ctx
            .resolve::<SpecificationHandler>()
            .await
            .unwrap()
            .is_some());
        assert!(ctx.resolve::<FooProvider>().await.unwrap().is_some());

        // ... and their instances still handle.
        let ctx = Setup::new()
            .without_inference()
            .handler::<SpecificationHandler>()
            .instance(SpecificationHandler)
            .build();
        ctx.command(&foo).await.unwrap();
        assert_eq!(foo.count(), 1);
        let child = ctx.child();
        child.add_handler(FooProvider::default());
        assert!(child.resolve::<Foo>().await.unwrap().is_some());
    })
}

#[test]
fn go_provides_resolve_all_invariant() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<FooProvider>()
            .handler::<MultiProvider>()
            .handler::<SpecificationProvider>()
            .instance(FooProvider::default())
            .instance(MultiProvider::new())
            .instance(SpecificationProvider {
                foo: Arc::new(Foo::default()),
            })
            .build();
        let foo = ctx.resolve_all::<Foo>().await.unwrap();
        // 2 for FooProvider: inference (1) and the explicit instance (1)
        // 2 for MultiProvider: inference (1) and the explicit instance (1)
        // 1 for SpecificationProvider: the explicit instance only, the constructed one
        //   has an unsatisfied dependency on Baz
        // 5 total
        assert_eq!(foo.len(), 5);
        assert!(!Arc::ptr_eq(&foo[0], &foo[1]));
    })
}

#[test]
fn go_provides_resolve_all_covariant() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<ListProvider>()
            .instance(ListProvider)
            .build();
        let counted = ctx.resolve_all::<dyn Counted2>().await.unwrap();
        // 8: inference of ListProvider (4) and the explicit instance (4)
        assert_eq!(counted.len(), 8);
    })
}
