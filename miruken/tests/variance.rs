//! Declared assignability (Go's `covar.go`, `contravar.go`): contravariant handlers of a
//! trait object, covariant providers answering for a trait, and implied resolution of
//! stored and layered values. Ports the Contravariant and Covariant cases of
//! `handles_test.go`, `provides_test.go` and `context/test/context_test.go`, with the
//! interfaces declared once (`Implements`, `upcast!`, `#[handler(implements(..))]`).

#![allow(clippy::disallowed_names)]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use miruken::{
    block_on, handler, handles, provides, upcast, Error, Implements, Policy, Setup, Upcast,
    Variance,
};

// ---------------------------------------------------------------------------------------
// Messages and traits
// ---------------------------------------------------------------------------------------

/// Go's `Counter` interface, which `*Foo` and `*Bar` satisfy implicitly.
trait Counter: Send + Sync {
    fn inc(&self) -> usize;
    fn count(&self) -> usize;
}

impl Counter for Foo {
    fn inc(&self) -> usize {
        self.0.inc()
    }
    fn count(&self) -> usize {
        self.0.count()
    }
}

impl Counter for Bar {
    fn inc(&self) -> usize {
        self.0.inc()
    }
    fn count(&self) -> usize {
        self.0.count()
    }
}

/// `Foo` and `Bar` live in `common`, so they are declared here.
fn counters() -> Setup {
    Setup::new()
        .assignable(upcast!(Foo => dyn Counter))
        .assignable(upcast!(Bar => dyn Counter))
}

trait Event: Send + Sync {
    fn name(&self) -> String;
}

trait Audited: Send + Sync {
    fn by(&self) -> &str;
}

#[derive(Implements)]
#[implements(dyn Event, dyn Audited)]
struct Created(&'static str);

impl Event for Created {
    fn name(&self) -> String {
        format!("created {}", self.0)
    }
}

impl Audited for Created {
    fn by(&self) -> &str {
        "admin"
    }
}

#[derive(Implements)]
#[implements(dyn Event)]
struct Deleted(&'static str);

impl Event for Deleted {
    fn name(&self) -> String {
        format!("deleted {}", self.0)
    }
}

/// Not declared: never an `Event` to miruken.
struct Renamed;

impl Event for Renamed {
    fn name(&self) -> String {
        "renamed".into()
    }
}

fn events() -> Setup {
    Setup::new().implements::<Created>().implements::<Deleted>()
}

// ---------------------------------------------------------------------------------------
// Contravariance: handlers of a trait object
// ---------------------------------------------------------------------------------------

#[handles]
fn describe(event: &dyn Event) -> String {
    event.name()
}

#[test]
fn trait_handler_receives_declared_messages() {
    block_on(async {
        let ctx = events().handler::<describe>().build();
        assert_eq!(
            ctx.request::<String>(&Created("order")).await.unwrap(),
            "created order"
        );
        assert_eq!(
            ctx.request::<String>(&Deleted("order")).await.unwrap(),
            "deleted order"
        );
        // Implementing the trait isn't enough: it must be declared.
        assert!(matches!(
            ctx.request::<String>(&Renamed).await,
            Err(Error::NotHandled { .. })
        ));
    })
}

#[test]
fn without_declaration_no_match() {
    block_on(async {
        let ctx = Setup::new().handler::<describe>().build();
        assert!(matches!(
            ctx.request::<String>(&Created("order")).await,
            Err(Error::NotHandled { .. })
        ));
    })
}

#[test]
fn several_declared_traits() {
    #[handles]
    fn audit(audited: &dyn Audited) -> String {
        format!("by {}", audited.by())
    }
    block_on(async {
        let ctx = events().handler::<audit>().build();
        assert_eq!(
            ctx.request::<String>(&Created("x")).await.unwrap(),
            "by admin"
        );
        assert!(ctx.command(&Deleted("x")).await.is_err());
    })
}

static ORDER: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());

#[handles]
fn first_concrete(_created: &Created) {
    ORDER.lock().unwrap().push("concrete");
}

#[handles]
fn then_trait(_event: &dyn Event) {
    ORDER.lock().unwrap().push("trait");
}

#[handles]
fn last_concrete(_created: &Created) {
    ORDER.lock().unwrap().push("concrete again");
}

#[test]
fn command_all_reaches_concrete_and_trait_handlers_in_registration_order() {
    block_on(async {
        let ctx = events()
            .handler::<first_concrete>()
            .handler::<then_trait>()
            .handler::<last_concrete>()
            .build();
        ctx.command_all(&Created("x")).await.unwrap();
        assert_eq!(
            *ORDER.lock().unwrap(),
            ["concrete", "trait", "concrete again"]
        );
        // Not greedy: the first only.
        ORDER.lock().unwrap().clear();
        ctx.command(&Created("x")).await.unwrap();
        assert_eq!(*ORDER.lock().unwrap(), ["concrete"]);
    })
}

/// Go's `CounterHandler`: `HandleCounted(_ *handles.It, counter Counter)`.
#[derive(Default)]
struct CounterHandler;

#[handler]
impl CounterHandler {
    #[handles]
    fn counted(counter: &dyn Counter) {
        counter.inc();
    }
}

#[test]
fn go_contravariant() {
    // handles_test.go "Contravariant": Specs + Handlers, not greedy.
    block_on(async {
        let ctx = counters()
            .handler::<CounterHandler>()
            .instance(CounterHandler)
            .build();
        let foo = Foo::default();
        ctx.command(&foo).await.unwrap();
        assert_eq!(foo.count(), 1);
        let bar = Bar::default();
        ctx.command(&bar).await.unwrap();
        assert_eq!(bar.count(), 1);
    })
}

#[test]
fn go_contravariant_explicit() {
    // handles_test.go "Contravariant Explicit": greedy reaches the inferred instance
    // and the registered one, but inference doesn't hand the registered one the
    // callback twice (Go's `provides.Explicit`).
    block_on(async {
        let ctx = counters()
            .handler::<CounterHandler>()
            .instance(CounterHandler)
            .build();
        let bar = Bar::default();
        bar.0.inc();
        ctx.command_all(&bar).await.unwrap();
        assert_eq!(bar.count(), 3);
    })
}

/// A custom contravariant policy with a trait-object input.
struct Audit;

impl Policy for Audit {
    const VARIANCE: Variance = Variance::Contravariant;
}

static AUDITED: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct Auditor;

#[handler]
impl Auditor {
    #[policy(Audit)]
    fn audit(event: &dyn Event) {
        assert!(!event.name().is_empty());
        AUDITED.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn custom_policy_with_trait_input() {
    block_on(async {
        let ctx = events().handler::<Auditor>().build();
        ctx.policy::<Audit>().command(&Created("x")).await.unwrap();
        ctx.policy::<Audit>().command(&Deleted("x")).await.unwrap();
        assert_eq!(AUDITED.load(Ordering::SeqCst), 2);
    })
}

#[test]
fn trait_handler_through_context_and_layer() {
    block_on(async {
        let ctx = events().build();
        ctx.add_handler(CounterHandler);
        let with = ctx.with_handler(describe {});
        assert_eq!(
            with.request::<String>(&Created("x")).await.unwrap(),
            "created x"
        );
        // The context's handler has no `Counter` upcasts: `Foo` isn't declared here.
        assert!(ctx.command(&Foo::default()).await.is_err());
    })
}

// ---------------------------------------------------------------------------------------
// Covariance: providers answering for a trait
// ---------------------------------------------------------------------------------------

/// Go's `FooProvider`: a new `Foo` counted by the provider.
#[derive(Default)]
struct FooProvider(AtomicUsize);

#[handler]
impl FooProvider {
    #[provides]
    fn foo(&self) -> Foo {
        let n = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        Foo(Counted::new(n))
    }
}

#[test]
fn go_covariant() {
    // provides_test.go "Covariant".
    block_on(async {
        let ctx = counters().instance(FooProvider::default()).build();
        let counter = ctx.resolve::<dyn Counter>().await.unwrap().unwrap();
        assert_eq!(counter.count(), 1);
        let counter = ctx.resolve::<dyn Counter>().await.unwrap().unwrap();
        assert_eq!(counter.count(), 2);
        // Without the declaration nothing answers.
        let ctx = Setup::new().instance(FooProvider::default()).build();
        assert!(ctx.resolve::<dyn Counter>().await.unwrap().is_none());
    })
}

#[derive(Default)]
struct ListProvider;

#[handler]
impl ListProvider {
    #[provides]
    fn foos() -> Vec<Foo> {
        vec![Foo::default(), Foo::default()]
    }

    #[provides]
    fn bar() -> Bar {
        Bar::default()
    }
}

#[test]
fn go_covariant_resolve_all() {
    // provides_test.go ResolveAll "Covariant": Specs + Handlers. Go counts 8 (4 from
    // the explicit instance, 4 inferred); here the instance answers 3 and inference 3.
    block_on(async {
        let ctx = counters()
            .handler::<ListProvider>()
            .instance(ListProvider)
            .build();
        let counters = ctx.resolve_all::<dyn Counter>().await.unwrap();
        assert_eq!(counters.len(), 6);
        // Exact keys are unchanged.
        assert_eq!(ctx.resolve_all::<Bar>().await.unwrap().len(), 2);
    })
}

#[derive(Default)]
struct SingleProvider;

#[handler]
impl SingleProvider {
    #[provides(single)]
    fn created() -> Created {
        Created("single")
    }
}

#[test]
fn single_shared_between_exact_and_trait_requests() {
    block_on(async {
        let ctx = events().handler::<SingleProvider>().build();
        let event = ctx.resolve::<dyn Event>().await.unwrap().unwrap();
        let created = ctx.resolve::<Created>().await.unwrap().unwrap();
        let audited = ctx.resolve::<dyn Audited>().await.unwrap().unwrap();
        assert_eq!(event.name(), "created single");
        assert_eq!(audited.by(), "admin");
        let addr = |p: *const ()| p as usize;
        assert_eq!(
            addr(Arc::as_ptr(&event) as *const ()),
            addr(Arc::as_ptr(&created) as *const ())
        );
        assert_eq!(
            addr(Arc::as_ptr(&audited) as *const ()),
            addr(Arc::as_ptr(&created) as *const ())
        );
    })
}

#[derive(Default)]
struct EventFactory;

#[handler]
impl EventFactory {
    #[creates]
    fn deleted() -> Deleted {
        Deleted("made")
    }
}

#[test]
fn covariant_custom_policy() {
    block_on(async {
        let ctx = events().handler::<EventFactory>().build();
        let event = ctx.create::<dyn Event>().await.unwrap();
        assert_eq!(event.name(), "deleted made");
    })
}

// ---------------------------------------------------------------------------------------
// Handlers declaring `implements`
// ---------------------------------------------------------------------------------------

/// Go's `RootedService`-style handler that is itself a `Counter`.
#[derive(Default)]
struct CountingService(Counted);

impl Counter for CountingService {
    fn inc(&self) -> usize {
        self.0.inc()
    }
    fn count(&self) -> usize {
        self.0.count()
    }
}

#[handler(implements(dyn Counter))]
impl CountingService {
    #[handles]
    fn foo(&self, _foo: &Foo) {
        self.0.inc();
    }
}

#[test]
fn go_build_covariant() {
    // context_test.go "Build Covariant": the handler is built for its trait.
    block_on(async {
        let ctx = Setup::new().handler::<CountingService>().build();
        let counter = ctx.resolve::<dyn Counter>().await.unwrap().unwrap();
        assert_eq!(counter.inc(), 1);
        // One answer: the constructor doesn't also answer through the upcast.
        assert_eq!(ctx.resolve_all::<dyn Counter>().await.unwrap().len(), 1);
    })
}

#[test]
fn handler_implements_answers_through_its_instances() {
    block_on(async {
        // `implements` makes every instance of the handler answer for the trait,
        // including a stored one, which inference resolves.
        let ctx = Setup::new().handler::<CountingService>().build();
        let child = ctx.child();
        child.store(CountingService(Counted::new(7)));
        let counters = child.resolve_all::<dyn Counter>().await.unwrap();
        let mut counts: Vec<_> = counters.iter().map(|c| c.count()).collect();
        counts.sort();
        assert_eq!(counts, [0, 7]);

        // It doesn't make the handler a `Counter` message: that is declared.
        let ctx = Setup::new().handler::<CounterHandler>().build();
        assert!(ctx.command(&CountingService::default()).await.is_err());
        let ctx = Setup::new()
            .assignable(upcast!(CountingService => dyn Counter))
            .handler::<CounterHandler>()
            .build();
        let service = CountingService::default();
        ctx.command(&service).await.unwrap();
        assert_eq!(service.count(), 1);
    })
}

// ---------------------------------------------------------------------------------------
// Implied resolution (A2): stored values, layers and instances
// ---------------------------------------------------------------------------------------

#[test]
fn stored_value_answers_for_declared_trait() {
    block_on(async {
        let ctx = events().build();
        ctx.store(Created("stored"));
        let event = ctx.resolve::<dyn Event>().await.unwrap().unwrap();
        assert_eq!(event.name(), "created stored");
        let audited = ctx.resolve::<dyn Audited>().await.unwrap().unwrap();
        assert_eq!(audited.by(), "admin");
        // A child sees its parent's.
        let child = ctx.child();
        child.store(Deleted("child"));
        let all = child.resolve_all::<dyn Event>().await.unwrap();
        let names: Vec<_> = all.iter().map(|e| e.name()).collect();
        assert_eq!(names, ["deleted child", "created stored"]);
        // An undeclared value doesn't.
        let ctx = events().build();
        ctx.store(Renamed);
        assert!(ctx.resolve::<dyn Event>().await.unwrap().is_none());
    })
}

#[test]
fn layer_value_answers_for_declared_trait() {
    block_on(async {
        let ctx = events().build();
        let with = ctx.with(Deleted("layer"));
        let event = with.resolve::<dyn Event>().await.unwrap().unwrap();
        assert_eq!(event.name(), "deleted layer");
        assert!(ctx.resolve::<dyn Event>().await.unwrap().is_none());

        let ctx = events().with(Created("root")).build();
        let event = ctx.resolve::<dyn Event>().await.unwrap().unwrap();
        assert_eq!(event.name(), "created root");
    })
}

#[test]
fn stored_trait_value_injected() {
    #[provides]
    fn describe_event(event: Arc<dyn Event>) -> String {
        event.name()
    }
    block_on(async {
        let ctx = events().handler::<describe_event>().build();
        ctx.store(Created("injected"));
        let name = ctx.resolve::<String>().await.unwrap().unwrap();
        assert_eq!(*name, "created injected");
    })
}

#[test]
fn stored_trait_value_is_captive_for_single() {
    #[derive(Default)]
    struct Holder;

    #[handler]
    impl Holder {
        #[provides(single)]
        fn name(event: Arc<dyn Event>) -> String {
            event.name()
        }
    }
    block_on(async {
        let ctx = events().handler::<Holder>().build();
        ctx.store(Created("captive"));
        assert!(matches!(
            ctx.resolve::<String>().await,
            Err(Error::Captive { stored: true, .. })
        ));
    })
}

#[test]
fn registered_instance_answers_for_declared_trait() {
    block_on(async {
        let ctx = Setup::new()
            .instance(CountingService(Counted::new(4)))
            .build();
        let counter = ctx.resolve::<dyn Counter>().await.unwrap().unwrap();
        assert_eq!(counter.count(), 4);
    })
}

#[test]
fn inference_still_explicit() {
    // The type and an instance of it: inference resolves the type explicitly, so the
    // registered instance handles once and the constructed one once.
    block_on(async {
        let ctx = Setup::new()
            .handler::<CountingService>()
            .instance(CountingService::default())
            .build();
        let foo = Foo::default();
        ctx.command_all(&foo).await.unwrap();
        let counters = ctx.resolve_all::<dyn Counter>().await.unwrap();
        assert_eq!(counters.len(), 2);
    })
}

#[test]
fn upcast_accessors() {
    let upcast = Upcast::new::<Created, dyn Event>(|c| c, |c| c);
    assert!(upcast.from().is::<Created>());
    assert!(upcast.to().is::<dyn Event>());
    assert_eq!(Created::upcasts().len(), 2);
    assert!(format!("{upcast:?}").contains("dyn"));
}

#[cfg(feature = "discover")]
#[test]
fn discover_finds_derived_upcasts() {
    block_on(async {
        let ctx = Setup::discover(Setup::new()).build();
        ctx.store(Deleted("found"));
        let event = ctx.resolve::<dyn Event>().await.unwrap().unwrap();
        assert_eq!(event.name(), "deleted found");
    })
}
