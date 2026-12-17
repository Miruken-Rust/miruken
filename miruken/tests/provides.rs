//! Ports of miruken-go `test/provides_test.go`: constructor injection, lifestyles,
//! init methods, trait-object exposure and cycle detection. Some of its cases are
//! elsewhere: Covariant in `variance.rs`, Infer and ResolveAll in `inference.rs`.
//!
//! Not applicable: "Invalid". Providers with a bad shape don't compile (`tests/ui`).
//! "Lists/Array" is a `Vec` like "Lists/Slice": a provider of several values returns one.

#![allow(clippy::disallowed_names)]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use common::*;
use miruken::{block_on, handler, handles, provides, Error, Instance, Key, Setup};

// --- providers --------------------------------------------------------------

#[derive(Default)]
struct FooProvider {
    foo: Arc<Foo>,
}

#[handler]
impl FooProvider {
    /// Go: `ProvideFoo(*provides.It) *Foo`
    #[provides]
    fn provide_foo(&self) -> Arc<Foo> {
        self.foo.inc();
        self.foo.clone()
    }
}

#[test]
fn provides_from_method() {
    block_on(async {
        let ctx = Setup::new().instance(FooProvider::default()).build();
        let foo = ctx.require::<Foo>().await.unwrap();
        assert_eq!(foo.count(), 1);
        assert_eq!(ctx.require::<Foo>().await.unwrap().count(), 2);
    })
}

#[derive(Default)]
struct ListProvider;

#[handler]
impl ListProvider {
    /// Go: `ProvideFooSlice(*provides.It) []*Foo` provides each element.
    #[provides]
    fn foos() -> Vec<Arc<Foo>> {
        vec![
            Arc::new(Foo(Counted::new(1))),
            Arc::new(Foo(Counted::new(2))),
        ]
    }
}

#[test]
fn provides_many_from_list() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<ListProvider>()
            .instance(FooProvider::default())
            .build();
        assert_eq!(ctx.require::<Foo>().await.unwrap().count(), 1);
        let all = ctx.resolve_all::<Foo>().await.unwrap();
        let counts: Vec<_> = all.iter().map(|f| f.count()).collect();
        // The instance comes before the type: its `Foo`, provided twice, then the list's.
        assert_eq!(counts, [2, 1, 2]);
    })
}

// --- constructor injection & lifestyles -------------------------------------

static CONSTRUCTED: AtomicUsize = AtomicUsize::new(0);

struct Repository {
    foo: Arc<Foo>,
    initialized: bool,
    baz: Option<Arc<Baz>>,
}

#[handler(single)]
impl Repository {
    /// Go: `Constructor(_ *struct{ provides.It; provides.Single }, foo *Foo)`
    #[constructor]
    fn new(foo: Arc<Foo>) -> Self {
        CONSTRUCTED.fetch_add(1, Ordering::SeqCst);
        Repository {
            foo,
            initialized: false,
            baz: None,
        }
    }

    /// Go: `Init()` / `ExplicitInit(_ provides.Init)` — runs after construction and may
    /// take its own dependencies. Rust gets `&mut self` because it runs before sharing.
    #[init]
    fn init(&mut self, baz: Option<Arc<Baz>>) {
        self.initialized = true;
        self.baz = baz;
    }
}

#[derive(Default)]
struct Service {
    id: usize,
}

#[handler]
impl Service {
    #[constructor]
    fn create(repo: Arc<Repository>) -> Self {
        Service { id: repo.foo.inc() }
    }
}

#[test]
fn constructor_injection_with_lifestyles() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<Repository>()
            .handler::<Service>()
            .instance(FooProvider::default())
            .build();

        let a = ctx.require::<Service>().await.unwrap();
        let b = ctx.require::<Service>().await.unwrap();
        assert!(!Arc::ptr_eq(&a, &b), "transient by default");
        assert_ne!(a.id, b.id);

        let r1 = ctx.require::<Repository>().await.unwrap();
        let r2 = ctx.require::<Repository>().await.unwrap();
        assert!(
            Arc::ptr_eq(&r1, &r2),
            "#[handler(single)] caches one instance"
        );
        assert_eq!(CONSTRUCTED.load(Ordering::SeqCst), 1);
        assert!(r1.initialized);
        assert!(r1.baz.is_none());
    })
}

#[test]
fn constructor_fails_without_dependency() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<Service>()
            .handler::<Repository>()
            .build();
        assert!(ctx.resolve::<Service>().await.unwrap().is_none());
    })
}

struct Fallible;

#[handler]
impl Fallible {
    #[constructor]
    fn new() -> Result<Self, std::io::Error> {
        Err(std::io::Error::other("boom"))
    }
}

#[test]
fn constructor_errors_propagate() {
    block_on(async {
        let ctx = Setup::new().handler::<Fallible>().build();
        let err = ctx.resolve::<Fallible>().await.map(|_| ()).unwrap_err();
        assert_eq!(err.to_string(), "boom");
    })
}

// --- trait objects ---------------------------------------------------------

trait Logging: Send + Sync {
    fn log(&self, msg: &str) -> String;
}

#[derive(Default)]
struct ConsoleLogger;

impl Logging for ConsoleLogger {
    fn log(&self, msg: &str) -> String {
        format!("[console] {msg}")
    }
}

/// Go resolves interfaces covariantly at runtime; Rust declares the exposure.
#[handler(single, implements(dyn Logging))]
impl ConsoleLogger {}

struct UsesLogger {
    logger: Arc<dyn Logging>,
}

#[handler]
impl UsesLogger {
    #[constructor]
    fn new(logger: Arc<dyn Logging>) -> Self {
        UsesLogger { logger }
    }
}

#[test]
fn injects_trait_objects() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<ConsoleLogger>()
            .handler::<UsesLogger>()
            .build();
        let user = ctx.require::<UsesLogger>().await.unwrap();
        assert_eq!(user.logger.log("hi"), "[console] hi");
        let direct = ctx.require::<ConsoleLogger>().await.unwrap();
        let as_trait = ctx.require::<dyn Logging>().await.unwrap();
        assert!(std::ptr::addr_eq(
            Arc::as_ptr(&direct),
            Arc::as_ptr(&as_trait)
        ));
    })
}

// --- named constraints -----------------------------------------------------

#[derive(Default)]
struct Endpoints;

#[handler]
impl Endpoints {
    #[provides(named = "primary")]
    fn primary() -> String {
        "https://primary".into()
    }

    #[provides(named = "backup")]
    fn backup() -> String {
        "https://backup".into()
    }
}

#[derive(Default)]
struct Client;

#[handler]
impl Client {
    #[handles]
    fn call(_bar: &Bar, #[named("backup")] url: Arc<String>) -> String {
        (*url).clone()
    }
}

#[test]
fn named_constraints_select_providers() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<Endpoints>()
            .handler::<Client>()
            .build();
        assert_eq!(
            *ctx.resolve_named::<String>("primary")
                .await
                .unwrap()
                .unwrap(),
            "https://primary"
        );
        assert_eq!(
            ctx.request::<String>(&Bar::default()).await.unwrap(),
            "https://backup"
        );
        assert_eq!(ctx.resolve_all::<String>().await.unwrap().len(), 2);
    })
}

// --- cycles -----------------------------------------------------------------

struct Chicken;
struct Egg;

#[handler]
impl Chicken {
    #[constructor]
    fn new(_egg: Arc<Egg>) -> Self {
        Chicken
    }
}

#[handler]
impl Egg {
    #[constructor]
    fn new(_chicken: Arc<Chicken>) -> Self {
        Egg
    }
}

#[test]
fn detects_dependency_cycles() {
    block_on(async {
        let ctx = Setup::new().handler::<Chicken>().handler::<Egg>().build();
        match ctx.resolve::<Chicken>().await {
            Err(Error::Cycle { path }) => {
                assert_eq!(path.len(), 3);
                assert!(
                    path[0].ends_with("Chicken") && path[2].ends_with("Chicken"),
                    "{path:?}"
                );
            }
            other => panic!("expected cycle, got {:?}", other.map(|o| o.is_some())),
        }
    })
}

struct Hatch;

#[handles]
fn hatch(_cmd: &Hatch, _chicken: Arc<Chicken>, _egg: Arc<Egg>) {}

/// The method's dependencies overlap, and each leads to the other.
#[test]
fn detects_cycles_between_the_dependencies_of_a_method() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<Chicken>()
            .handler::<Egg>()
            .handler::<hatch>()
            .build();
        let error = ctx.command(&Hatch).await.unwrap_err();
        assert!(matches!(error, Error::Cycle { .. }), "{error:?}");
    })
}

// --- the remaining cases of Go's test ----------------------------------------

/// "Implied", "NotHandledReturnNil", "ResolveAll/Empty" and "With".
#[test]
fn instances_and_values_answer_for_their_own_type() {
    block_on(async {
        let ctx = Setup::new().instance(FooProvider::default()).build();
        assert!(ctx.resolve::<FooProvider>().await.unwrap().is_some());
        assert!(ctx.resolve_all::<Bar>().await.unwrap().is_empty());

        let ctx = Setup::new().build();
        assert!(ctx.resolve::<Foo>().await.unwrap().is_none());
        assert!(ctx.resolve::<FooProvider>().await.unwrap().is_none());
        let with = ctx.with(FooProvider::default());
        assert!(with.resolve::<FooProvider>().await.unwrap().is_some());
    })
}

#[derive(Default)]
struct KeyProvider {
    foo: Arc<Foo>,
}

#[handler(single)]
impl KeyProvider {
    #[provides(key = "Foo")]
    fn foo(&self) -> Arc<Foo> {
        self.foo.inc();
        self.foo.clone()
    }
}

struct KeyConsumer {
    foo: Arc<Foo>,
}

#[handler]
impl KeyConsumer {
    #[constructor]
    fn new(#[key("Foo")] foo: Arc<Foo>) -> Self {
        foo.inc();
        KeyConsumer { foo }
    }

    #[handles]
    fn bar(_bar: &Bar, #[key("Foo")] foo: Arc<Foo>) -> Arc<Foo> {
        foo.inc();
        foo
    }
}

/// "Key": Provide, Consume/Constructor and Consume/Parameter.
#[test]
fn keys_in_constructors_and_methods() {
    block_on(async {
        let setup = || {
            Setup::new()
                .handler::<KeyProvider>()
                .handler::<KeyConsumer>()
                .build()
        };
        let foo = setup().resolve_key::<Foo>("Foo").await.unwrap().unwrap();
        assert_eq!(foo.count(), 1);
        let consumer = setup().require::<KeyConsumer>().await.unwrap();
        assert_eq!(consumer.foo.count(), 2);
        // Provided and counted for the constructor, then for the method: the provider is a
        // `single`, so the count goes on.
        let foo: Arc<Foo> = setup().request(&Bar::default()).await.unwrap();
        assert_eq!(foo.count(), 4);
    })
}

/// Go's `MultiProvider`.
struct MultiProvider {
    foo: Arc<Foo>,
    bar: Arc<Bar>,
}

#[handler]
impl MultiProvider {
    #[constructor(single)]
    fn new() -> Self {
        MultiProvider {
            foo: Arc::new(Foo(Counted::new(1))),
            bar: Arc::default(),
        }
    }

    #[provides]
    fn foo(&self) -> Arc<Foo> {
        self.foo.inc();
        self.foo.clone()
    }

    #[provides]
    fn bar(&self) -> Result<Option<Arc<Bar>>, Error> {
        match self.bar.inc() {
            n if n % 3 == 0 => Err(Error::Invalid(format!("{n} is divisible by 3"))),
            n if n % 2 == 0 => Ok(None),
            _ => Ok(Some(self.bar.clone())),
        }
    }
}

/// "Multiple" and "Constructor/Constructor".
#[test]
fn several_providers_of_one_handler() {
    block_on(async {
        let ctx = Setup::new().handler::<MultiProvider>().build();
        let provider = ctx.require::<MultiProvider>().await.unwrap();
        assert_eq!(provider.foo.count(), 1);
        assert_eq!(ctx.require::<Foo>().await.unwrap().count(), 2);
        assert_eq!(ctx.require::<Bar>().await.unwrap().count(), 1);
        assert!(ctx.resolve::<Bar>().await.unwrap().is_none());
        let err = ctx.resolve::<Bar>().await.unwrap_err();
        assert_eq!(err.to_string(), "3 is divisible by 3");
    })
}

/// Go's `SpecificationProvider`.
struct SpecificationProvider {
    foo: Arc<Foo>,
    bar: Arc<Bar>,
}

#[handler]
impl SpecificationProvider {
    #[constructor]
    fn new(baz: Arc<Baz>) -> Self {
        SpecificationProvider {
            foo: Arc::new(Foo(Counted::new(baz.count()))),
            bar: Arc::default(),
        }
    }

    #[provides]
    fn foo(&self) -> Arc<Foo> {
        self.foo.inc();
        self.foo.clone()
    }

    #[provides(strict)]
    fn bars(&self) -> Vec<Arc<Bar>> {
        self.bar.inc();
        vec![self.bar.clone(), Arc::default()]
    }
}

/// "Specification" and "Constructor/ConstructorDependencies".
#[test]
fn a_constructor_takes_values_of_the_call() {
    block_on(async {
        let ctx = Setup::new().handler::<SpecificationProvider>().build();
        assert!(ctx.resolve::<Foo>().await.unwrap().is_none());
        let with = ctx.with(Baz(Counted::new(2)));
        assert_eq!(with.require::<Foo>().await.unwrap().count(), 3);
        let provider = with.require::<SpecificationProvider>().await.unwrap();
        assert_eq!((provider.foo.count(), provider.bar.count()), (2, 0));
        // Strict: only the whole `Vec` is provided.
        assert!(with.resolve::<Bar>().await.unwrap().is_none());
        let bars = with.require::<Vec<Arc<Bar>>>().await.unwrap();
        assert_eq!(bars.len(), 2);
    })
}

/// "Constructor/NoConstructor".
#[test]
fn a_handler_without_constructor_is_not_constructed() {
    struct Unmanaged;

    #[handler(no_constructor)]
    impl Unmanaged {}

    block_on(async {
        let ctx = Setup::new().handler::<Unmanaged>().build();
        assert!(ctx.resolve::<Unmanaged>().await.unwrap().is_none());
    })
}

#[provides]
fn provide_bar() -> Bar {
    Bar(Counted::new(2))
}

/// "Function Binding/Implied".
#[test]
fn provides_from_function() {
    let ctx = Setup::new().handler::<provide_bar>().build();
    assert_eq!(block_on(ctx.require::<Bar>()).unwrap().count(), 2);
}

/// Go's `OpenProvider`: each lifestyle has two types and a name. A type and a name share
/// one counter.
#[derive(Default)]
struct OpenProvider {
    foo: Arc<Foo>,
    bar: Arc<Bar>,
    baz: Arc<Baz>,
    bam: Arc<Bam>,
}

#[handler]
impl OpenProvider {
    #[constructor(single)]
    fn new() -> Self {
        OpenProvider::default()
    }

    #[provides(any, single)]
    fn singles(&self, key: &Key) -> Option<Instance> {
        if key.is::<Foo>() || key == &Key::name("Foo") {
            self.foo.inc();
            Some(Instance::of(self.foo.clone()))
        } else if key.is::<Bar>() {
            self.bar.inc();
            self.bar.inc();
            Some(Instance::of(self.bar.clone()))
        } else {
            None
        }
    }

    #[provides(any, scoped)]
    fn scoped(&self, key: &Key) -> Option<Instance> {
        if key.is::<Baz>() || key == &Key::name("Baz") {
            self.baz.inc();
            Some(Instance::of(self.baz.clone()))
        } else if key.is::<Bam>() {
            self.bam.inc();
            self.bam.inc();
            Some(Instance::of(self.bam.clone()))
        } else {
            None
        }
    }
}

/// "Open": called once per key.
#[test]
fn open_singles() {
    block_on(async {
        let ctx = Setup::new().handler::<OpenProvider>().build();
        for _ in 0..2 {
            assert_eq!(ctx.require::<Foo>().await.unwrap().count(), 1);
            assert_eq!(ctx.require::<Bar>().await.unwrap().count(), 2);
        }
        for _ in 0..2 {
            let foo = ctx.resolve_key::<Foo>("Foo").await.unwrap().unwrap();
            assert_eq!(foo.count(), 2);
        }
        assert_eq!(ctx.require::<Foo>().await.unwrap().count(), 2);
    })
}

/// "OpenScoped": called once per key and context.
#[test]
fn open_scoped() {
    block_on(async {
        let root = Setup::new().handler::<OpenProvider>().build();
        // The counts after each of: `Baz`, `Bam` and the name "Baz".
        for (ctx, baz, bam, named) in [(root.clone(), 1, 2, 2), (root.child(), 3, 4, 4)] {
            for _ in 0..2 {
                assert_eq!(ctx.require::<Baz>().await.unwrap().count(), baz);
                assert_eq!(ctx.require::<Bam>().await.unwrap().count(), bam);
            }
            for _ in 0..2 {
                let baz = ctx.resolve_key::<Baz>("Baz").await.unwrap().unwrap();
                assert_eq!(baz.count(), named);
            }
            assert_eq!(ctx.require::<Baz>().await.unwrap().count(), named);
        }
    })
}

// --- async (Go's `TestProvidesAsync`) -------------------------------------------

async fn pause() {
    let mut paused = false;
    std::future::poll_fn(|cx| {
        if std::mem::replace(&mut paused, true) {
            return std::task::Poll::Ready(());
        }
        cx.waker().wake_by_ref();
        std::task::Poll::Pending
    })
    .await
}

#[derive(Default)]
struct SimpleAsyncProvider {
    foo: Arc<Foo>,
}

#[handler(single)]
impl SimpleAsyncProvider {
    #[provides]
    async fn foo(&self) -> Arc<Foo> {
        self.foo.inc();
        pause().await;
        self.foo.clone()
    }
}

struct ComplexAsyncProvider {
    bar: Arc<Bar>,
}

#[handler(single)]
impl ComplexAsyncProvider {
    #[constructor]
    async fn new() -> Self {
        pause().await;
        ComplexAsyncProvider {
            bar: Arc::new(Bar(Counted::new(1))),
        }
    }

    #[init]
    fn init(&mut self) {
        self.bar.inc();
    }

    #[provides]
    fn bar(&self, foo: Arc<Foo>) -> Arc<Bar> {
        self.bar.inc();
        foo.inc();
        self.bar.clone()
    }
}

/// "Simple" and "Complex/Returns Promise".
#[test]
fn async_constructor_init_and_dependencies() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<SimpleAsyncProvider>()
            .handler::<ComplexAsyncProvider>()
            .build();
        // Constructor, init and provider.
        assert_eq!(ctx.require::<Bar>().await.unwrap().count(), 3);
        // Provided for the `Bar`, counted by it, provided again.
        assert_eq!(ctx.require::<Foo>().await.unwrap().count(), 3);
    })
}

struct AsyncArgProvider {
    complex: Arc<ComplexAsyncProvider>,
    foo: Arc<Foo>,
}

#[handler(single)]
impl AsyncArgProvider {
    #[constructor]
    async fn new(complex: Arc<ComplexAsyncProvider>, foo: Arc<Foo>) -> Self {
        pause().await;
        AsyncArgProvider { complex, foo }
    }

    #[init]
    fn init(&mut self) {
        self.foo.inc();
    }

    #[init]
    async fn init_async(&mut self) {
        self.foo.inc();
        pause().await;
    }

    /// Go's `ExplicitInit(_ provides.Init)`.
    #[init]
    async fn init_with(&mut self, _none: Option<Arc<Bam>>) {
        pause().await;
        self.foo.inc();
    }

    #[provides]
    fn baz(&self) -> Baz {
        self.foo.inc();
        Baz(Counted::new(self.complex.bar(self.foo.clone()).count()))
    }
}

/// "Complex/Async Args". Go's provider also answers `Bar`; a `Baz` here keeps the two
/// providers apart.
#[test]
fn async_arguments() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<AsyncArgProvider>()
            .handler::<ComplexAsyncProvider>()
            .handler::<SimpleAsyncProvider>()
            .build();
        assert_eq!(ctx.require::<Baz>().await.unwrap().count(), 3);
        // Provided, three inits, the provider, the `Bar` it asks for, provided again.
        assert_eq!(ctx.require::<Foo>().await.unwrap().count(), 7);
    })
}

// --- the most specific provider first (Go's `Policy.Less`) ------------------------

#[provides(any)]
fn open_foo(key: &Key) -> Option<Instance> {
    key.is::<Foo>()
        .then(|| Instance::new(Foo(Counted::new(100))))
}

#[provides]
fn exact_foo() -> Foo {
    Foo(Counted::new(1))
}

#[test]
fn an_exact_provider_comes_before_an_open_one() {
    block_on(async {
        for ctx in [
            Setup::new()
                .handler::<open_foo>()
                .handler::<exact_foo>()
                .build(),
            Setup::new()
                .handler::<exact_foo>()
                .handler::<open_foo>()
                .build(),
        ] {
            assert_eq!(ctx.require::<Foo>().await.unwrap().count(), 1);
            let all: Vec<_> = (ctx.resolve_all::<Foo>().await.unwrap())
                .iter()
                .map(|f| f.count())
                .collect();
            assert_eq!(all, [1, 100]);
        }
    })
}

/// Injected with the first `Foo`.
struct FooUser(Arc<Foo>);

#[handler]
impl FooUser {
    #[constructor]
    fn new(foo: Arc<Foo>) -> Self {
        FooUser(foo)
    }
}

#[test]
fn injection_takes_the_most_specific_provider() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<open_foo>()
            .handler::<FooUser>()
            .handler::<exact_foo>()
            .build();
        assert_eq!(ctx.require::<FooUser>().await.unwrap().0.count(), 1);
    })
}
