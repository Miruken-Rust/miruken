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
        // In a child, whose values come before the discovered providers.
        let ctx = Setup::discover(Setup::new()).build().child();
        ctx.store(Deleted("found"));
        let event = ctx.resolve::<dyn Event>().await.unwrap().unwrap();
        assert_eq!(event.name(), "deleted found");
    })
}

// ---------------------------------------------------------------------------------------
// The most specific binding first (Go's `Policy.Less`): exact type, trait, `any`
// ---------------------------------------------------------------------------------------

trait Step: Send + Sync {
    fn seen(&self, by: &'static str);
}

/// Records the handlers that saw it. With `decline`, the concrete handlers don't handle it.
#[derive(Default, Implements)]
#[implements(dyn Step)]
struct Made {
    seen: Mutex<Vec<&'static str>>,
    decline: bool,
}

impl Step for Made {
    fn seen(&self, by: &'static str) {
        self.seen.lock().unwrap().push(by);
    }
}

impl Made {
    fn declining() -> Self {
        Made {
            decline: true,
            ..Made::default()
        }
    }
    fn take(&self) -> Vec<&'static str> {
        std::mem::take(&mut self.seen.lock().unwrap())
    }
}

fn seen_by_any(cb: &dyn std::any::Any, by: &'static str) -> miruken::HandleResult {
    match cb.downcast_ref::<Made>() {
        Some(made) => {
            made.seen(by);
            miruken::HandleResult::HANDLED
        }
        None => miruken::HandleResult::NOT_HANDLED,
    }
}

fn seen_by_concrete(made: &Made, by: &'static str) -> miruken::HandleResult {
    made.seen(by);
    if made.decline {
        miruken::HandleResult::NOT_HANDLED
    } else {
        miruken::HandleResult::HANDLED
    }
}

#[handles]
fn made_any(cb: &dyn std::any::Any) -> miruken::HandleResult {
    seen_by_any(cb, "any")
}

#[handles]
fn made_trait(step: &dyn Step) {
    step.seen("trait");
}

#[handles]
fn made_concrete(made: &Made) -> miruken::HandleResult {
    seen_by_concrete(made, "concrete")
}

#[handles]
fn made_concrete_too(made: &Made) -> miruken::HandleResult {
    seen_by_concrete(made, "concrete too")
}

fn made() -> Setup {
    Setup::new().implements::<Made>()
}

#[test]
fn the_most_specific_handler_comes_first() {
    block_on(async {
        let forward = made()
            .handler::<made_any>()
            .handler::<made_trait>()
            .handler::<made_concrete>()
            .build();
        let reverse = made()
            .handler::<made_concrete>()
            .handler::<made_trait>()
            .handler::<made_any>()
            .build();
        for ctx in [forward, reverse] {
            let made = Made::default();
            ctx.command(&made).await.unwrap();
            assert_eq!(made.take(), ["concrete"]);
            ctx.command_all(&made).await.unwrap();
            assert_eq!(made.take(), ["concrete", "trait", "any"]);
        }
    })
}

#[test]
fn command_all_reaches_concrete_and_trait_handlers_most_specific_first() {
    block_on(async {
        // Equals keep their registration order.
        let ctx = events()
            .handler::<first_concrete>()
            .handler::<then_trait>()
            .handler::<last_concrete>()
            .build();
        ctx.command_all(&Created("x")).await.unwrap();
        assert_eq!(
            *ORDER.lock().unwrap(),
            ["concrete", "concrete again", "trait"]
        );
        // Not greedy: the first only.
        ORDER.lock().unwrap().clear();
        ctx.command(&Created("x")).await.unwrap();
        assert_eq!(*ORDER.lock().unwrap(), ["concrete"]);
    })
}

#[test]
fn equals_keep_registration_order() {
    block_on(async {
        let ctx = made()
            .handler::<made_any>()
            .handler::<made_concrete_too>()
            .handler::<made_trait>()
            .handler::<made_concrete>()
            .build();
        let made = Made::default();
        ctx.command(&made).await.unwrap();
        assert_eq!(made.take(), ["concrete too"]);
        ctx.command_all(&made).await.unwrap();
        assert_eq!(made.take(), ["concrete too", "concrete", "trait", "any"]);
    })
}

#[test]
fn a_specific_handler_that_declines_falls_through() {
    block_on(async {
        let ctx = made()
            .handler::<made_any>()
            .handler::<made_trait>()
            .handler::<made_concrete>()
            .build();
        let made = Made::declining();
        ctx.command(&made).await.unwrap();
        assert_eq!(made.take(), ["concrete", "trait"]);
        let ctx = made_setup_without_trait();
        ctx.command(&made).await.unwrap();
        assert_eq!(made.take(), ["concrete", "any"]);
    })
}

fn made_setup_without_trait() -> miruken::Context {
    made()
        .handler::<made_any>()
        .handler::<made_concrete>()
        .build()
}

/// The three as methods of one handler, in the least specific order.
#[derive(Default)]
struct MadeAll;

#[handler]
impl MadeAll {
    #[handles]
    fn any(cb: &dyn std::any::Any) -> miruken::HandleResult {
        seen_by_any(cb, "any")
    }

    #[handles]
    fn step(step: &dyn Step) {
        step.seen("trait");
    }

    #[handles]
    fn concrete(made: &Made) -> miruken::HandleResult {
        seen_by_concrete(made, "concrete")
    }
}

#[test]
fn the_most_specific_method_of_a_handler_comes_first() {
    block_on(async {
        // A type, an instance, a handler added to a context and one in a layer.
        let by_type = made().handler::<MadeAll>().build();
        let instance = made().instance(MadeAll).build();
        let added = made().build();
        added.add_handler(MadeAll);
        let layered = made().build();
        let layered = layered.with_handler(MadeAll);
        for ctx in [&*by_type, &*instance, &*added, &layered] {
            let made = Made::default();
            ctx.command(&made).await.unwrap();
            assert_eq!(made.take(), ["concrete"]);
            ctx.command_all(&made).await.unwrap();
            assert_eq!(made.take(), ["concrete", "trait", "any"]);
            let made = Made::declining();
            ctx.command(&made).await.unwrap();
            assert_eq!(made.take(), ["concrete", "trait"]);
        }
    })
}

/// A handler type whose exact and `any` methods are apart: another type's trait method
/// comes between them.
struct Split;

static SPLIT_BUILT: AtomicUsize = AtomicUsize::new(0);

#[handler]
impl Split {
    #[constructor]
    fn new() -> Self {
        SPLIT_BUILT.fetch_add(1, Ordering::SeqCst);
        Split
    }

    #[handles]
    fn any(cb: &dyn std::any::Any) -> miruken::HandleResult {
        seen_by_any(cb, "split any")
    }

    #[handles]
    fn concrete(made: &Made) -> miruken::HandleResult {
        seen_by_concrete(made, "split concrete")
    }
}

#[test]
fn a_type_is_inferred_once_where_its_first_binding_stands() {
    block_on(async {
        let ctx = made().handler::<made_trait>().handler::<Split>().build();
        let made = Made::default();
        ctx.command_all(&made).await.unwrap();
        // The type's methods go together, in rank order, before the trait.
        assert_eq!(made.take(), ["split concrete", "split any", "trait"]);
        assert_eq!(SPLIT_BUILT.load(Ordering::SeqCst), 1, "built once");
        ctx.command(&Made::declining()).await.unwrap();
        assert_eq!(SPLIT_BUILT.load(Ordering::SeqCst), 2);
    })
}

/// A custom contravariant policy for groups and filters.
struct Checked;

impl Policy for Checked {
    const VARIANCE: Variance = Variance::Contravariant;
}

/// Turns down every callback.
struct Veto;

impl miruken::Filter for Veto {
    async fn next(
        &self,
        _ctx: &miruken::HandleContext<'_>,
        next: miruken::Next<'_>,
    ) -> Result<miruken::Outcome, Error> {
        next.abort()
    }
}

#[derive(Default)]
struct MadeChecks;

#[handler]
impl MadeChecks {
    #[policy(Checked)]
    fn step(step: &dyn Step) {
        step.seen("trait");
    }

    #[policy(Checked, group = "strict")]
    fn strict(made: &Made) {
        made.seen("strict");
    }

    #[policy(Checked)]
    #[filter(instance = Veto)]
    fn vetoed(made: &Made) {
        made.seen("vetoed");
    }
}

#[test]
fn groups_and_filters_still_apply() {
    block_on(async {
        let ctx = made().handler::<MadeChecks>().build();
        let made = Made::default();
        // `strict` needs its group and `vetoed` is turned down, so the trait answers.
        ctx.policy::<Checked>().command(&made).await.unwrap();
        assert_eq!(made.take(), ["trait"]);
        let mut cb = miruken::Callback::with_input(
            miruken::PolicyRef::of::<Checked>(),
            miruken::Key::of::<Made>(),
            &made,
        )
        .group("strict");
        assert!(ctx.handle(&mut cb, false).await.is_handled());
        assert_eq!(made.take(), ["strict"]);
    })
}

// --- covariance: providers --------------------------------------------------------------

trait Shape: Send + Sync {
    fn name(&self) -> &'static str;
}

struct Sq(&'static str);

impl Shape for Sq {
    fn name(&self) -> &'static str {
        self.0
    }
}

#[provides(any)]
fn open_shape(key: &miruken::Key) -> Option<miruken::Instance> {
    if key.is::<Sq>() {
        Some(miruken::Instance::new(Sq("open")))
    } else if key.is::<dyn Shape>() {
        let shape: Arc<dyn Shape> = Arc::new(Sq("open"));
        Some(miruken::Instance::of(shape))
    } else {
        None
    }
}

#[provides]
fn any_shape() -> Arc<dyn Shape> {
    Arc::new(Sq("shape"))
}

#[provides]
fn square() -> Sq {
    Sq("square")
}

fn shapes() -> Setup {
    Setup::new().assignable(upcast!(Sq => dyn Shape))
}

#[test]
fn the_most_specific_provider_comes_first() {
    block_on(async {
        let forward = shapes()
            .handler::<open_shape>()
            .handler::<any_shape>()
            .handler::<square>()
            .build();
        let reverse = shapes()
            .handler::<square>()
            .handler::<any_shape>()
            .handler::<open_shape>()
            .build();
        for ctx in [forward, reverse] {
            let sq = ctx.resolve::<Sq>().await.unwrap().unwrap();
            assert_eq!(sq.name(), "square");
            let shape = ctx.resolve::<dyn Shape>().await.unwrap().unwrap();
            assert_eq!(shape.name(), "shape");
            let names: Vec<_> = (ctx.resolve_all::<dyn Shape>().await.unwrap())
                .iter()
                .map(|s| s.name())
                .collect();
            assert_eq!(names, ["shape", "square", "open"]);
            let names: Vec<_> = (ctx.resolve_all::<Sq>().await.unwrap())
                .iter()
                .map(|s| s.name())
                .collect();
            assert_eq!(names, ["square", "open"]);
        }
        // Order the M12 scenario gave: open, `Sq`, `dyn Shape`.
        let ctx = shapes()
            .handler::<open_shape>()
            .handler::<square>()
            .handler::<any_shape>()
            .build();
        let shape = ctx.resolve::<dyn Shape>().await.unwrap().unwrap();
        assert_eq!(shape.name(), "shape");
    })
}
