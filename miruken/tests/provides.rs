//! Ports of miruken-go `test/provides_test.go`: constructor injection, lifestyles,
//! init methods, trait-object exposure and cycle detection.

#![allow(clippy::disallowed_names)]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use common::*;
use miruken::{block_on, handler, Error, Setup};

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
    fn foos(&self) -> Vec<Arc<Foo>> {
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
        assert_eq!(counts, [1, 2, 1]);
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
    fn primary(&self) -> String {
        "https://primary".into()
    }

    #[provides(named = "backup")]
    fn backup(&self) -> String {
        "https://backup".into()
    }
}

#[derive(Default)]
struct Client;

#[handler]
impl Client {
    #[handles]
    fn call(&self, _bar: &Bar, #[named("backup")] url: Arc<String>) -> String {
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
