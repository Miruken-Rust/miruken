//! Ports of miruken-go `test/handles_test.go`.

#![allow(clippy::disallowed_names)]

mod common;

use std::any::Any;
use std::sync::{Arc, Mutex, OnceLock};

use common::*;
use miruken::{
    block_on, handler, BoxFuture, Callback, Composer, DepSpec, Error, HandleResult, Handler,
    Instance, Resolver, Setup,
};

// --- simple handles -------------------------------------------------------

#[derive(Default)]
struct BarHandler;

#[handler]
impl BarHandler {
    #[handles]
    fn handle_bar(&self, bar: &Bar) {
        bar.inc();
    }
}

#[test]
fn handles_command() {
    block_on(async {
        let ctx = Setup::new().handler::<BarHandler>().build();
        let bar = Bar::default();
        ctx.command(&bar).await.unwrap();
        assert_eq!(bar.count(), 1);
    })
}

#[test]
fn unhandled_command_fails() {
    block_on(async {
        let ctx = Setup::new().handler::<BarHandler>().build();
        let err = ctx.command(&Foo::default()).await.unwrap_err();
        assert!(matches!(err, Error::NotHandled { .. }), "{err}");
    })
}

// --- HandleResult / Option / Result returns -------------------------------

#[derive(Default)]
struct CounterHandler;

#[handler]
impl CounterHandler {
    /// Go: `HandleCounted(_ *handles.It, counter Counter) (Counter, HandleResult)`
    #[handles]
    fn handle_foo(&self, foo: &Foo) -> HandleResult {
        match foo.inc() {
            c if c % 3 == 0 => {
                HandleResult::failed(Error::Invalid(format!("{c} is divisible by 3")))
            }
            c if c % 2 == 0 => HandleResult::not_handled(),
            _ => HandleResult::handled(),
        }
    }
}

#[test]
fn handle_result_controls_dispatch() {
    block_on(async {
        let ctx = Setup::new().handler::<CounterHandler>().build();
        let foo = Foo::default();
        assert!(ctx.command(&foo).await.is_ok()); // 1
        assert!(matches!(
            ctx.command(&foo).await,
            Err(Error::NotHandled { .. })
        )); // 2
        assert!(matches!(ctx.command(&foo).await, Err(Error::Invalid(_)))); // 3
    })
}

struct Ping(u32);

#[derive(Default)]
struct OddPong;

#[handler]
impl OddPong {
    #[handles]
    fn pong(&self, ping: &Ping) -> Option<String> {
        (ping.0 % 2 == 1).then(|| format!("odd {}", ping.0))
    }
}

#[derive(Default)]
struct AnyPong;

#[handler]
impl AnyPong {
    #[handles]
    fn pong(&self, ping: &Ping) -> Result<String, std::fmt::Error> {
        if ping.0 == 0 {
            Err(std::fmt::Error)
        } else {
            Ok(format!("any {}", ping.0))
        }
    }
}

#[test]
fn request_falls_through_until_handled() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<OddPong>()
            .handler::<AnyPong>()
            .build();
        assert_eq!(ctx.request::<String>(&Ping(3)).await.unwrap(), "odd 3");
        assert_eq!(ctx.request::<String>(&Ping(4)).await.unwrap(), "any 4");
        assert!(matches!(
            ctx.request::<String>(&Ping(0)).await,
            Err(Error::Failed(_))
        ));
        assert!(matches!(
            ctx.request::<u32>(&Ping(3)).await,
            Err(Error::Invalid(_))
        ));
    })
}

// --- greedy + handle everything --------------------------------------------

#[derive(Default)]
struct EverythingHandler;

#[handler]
impl EverythingHandler {
    /// Go: `HandleEverything(_ *handles.It, callback any)`
    #[handles]
    fn everything(&self, cb: &dyn Any) -> HandleResult {
        if let Some(foo) = cb.downcast_ref::<Foo>() {
            foo.inc();
            HandleResult::handled()
        } else {
            HandleResult::not_handled()
        }
    }
}

#[test]
fn handles_everything_and_broadcasts() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<EverythingHandler>()
            .handler::<CounterHandler>()
            .build();
        let foo = Foo::default();
        ctx.command(&foo).await.unwrap();
        assert_eq!(foo.count(), 1);
        // Greedy: both handlers run. CounterHandler sees 3 and fails.
        assert!(matches!(
            ctx.command_all(&foo).await,
            Err(Error::Invalid(_))
        ));
        assert_eq!(foo.count(), 3);
        assert!(ctx.command(&Bar::default()).await.is_err());
    })
}

// --- dependencies -----------------------------------------------------------

struct Shared {
    foo: Foo,
    bars: Vec<Arc<Bar>>,
}

#[handler(no_constructor)]
impl Shared {
    #[provides]
    fn foo(&self) -> Arc<Foo> {
        Arc::new(Foo(Counted::new(self.foo.inc())))
    }

    #[provides]
    fn bars(&self) -> Vec<Arc<Bar>> {
        self.bars.clone()
    }

    #[provides(strict)]
    fn strict_bars(&self) -> Vec<Arc<Bar>> {
        vec![Arc::new(Bar(Counted::new(100)))]
    }
}

#[derive(Default)]
struct DependencyHandler;

#[handler]
impl DependencyHandler {
    /// Go: `RequiredDependency(_ *handles.It, foo *Foo, bar *Bar)`
    #[handles]
    fn required(&self, boo: &Boo, foo: Arc<Foo>) -> usize {
        boo.inc();
        foo.count()
    }

    /// Go: `OptionalDependency(_ *handles.It, bar *Bar, _ *struct{ args.Optional }, foo *Foo)`
    #[handles]
    fn optional(&self, baz: &Baz, missing: Option<Arc<Bam>>) -> bool {
        baz.inc();
        missing.is_some()
    }

    /// Go: `RequiredSliceDependency(_ *handles.It, boo *Boo, bars []*Bar)`
    #[handles]
    fn slice(
        &self,
        _bam: &Bam,
        bars: Vec<Arc<Bar>>,
        #[strict] strict: Vec<Arc<Bar>>,
    ) -> (usize, usize) {
        (bars.len(), strict.len())
    }

    #[handles]
    fn unresolvable(&self, _foo: &Foo, _bam: Arc<Bam>) {
        unreachable!("Bam is never provided");
    }
}

fn dependency_ctx() -> miruken::Context {
    Setup::new()
        .handler::<DependencyHandler>()
        .instance(Shared {
            foo: Foo::default(),
            bars: vec![Arc::new(Bar::default()), Arc::new(Bar::default())],
        })
        .build()
}

#[test]
fn injects_required_dependencies() {
    block_on(async {
        let ctx = dependency_ctx();
        let boo = Boo::default();
        assert_eq!(ctx.request::<usize>(&boo).await.unwrap(), 1);
        assert_eq!(boo.count(), 1);
    })
}

#[test]
fn injects_optional_dependencies() {
    block_on(async {
        let ctx = dependency_ctx();
        assert!(!ctx.request::<bool>(&Baz::default()).await.unwrap());
    })
}

#[test]
fn injects_many_and_strict_dependencies() {
    block_on(async {
        let ctx = dependency_ctx();
        assert_eq!(
            ctx.request::<(usize, usize)>(&Bam::default())
                .await
                .unwrap(),
            (2, 1)
        );
    })
}

#[test]
fn unresolved_dependency_means_not_handled() {
    block_on(async {
        let ctx = dependency_ctx();
        assert!(matches!(
            ctx.command(&Foo::default()).await,
            Err(Error::NotHandled { .. })
        ));
    })
}

// --- keyed dependencies -----------------------------------------------------

#[derive(Default)]
struct KeyProvider;

#[handler]
impl KeyProvider {
    /// Go: `ProvideKey(_ *struct{ provides.It `key:"Foo"` }) *Foo`
    #[provides(key = "Foo")]
    fn keyed(&self) -> Arc<Foo> {
        Arc::new(Foo(Counted::new(42)))
    }
}

#[derive(Default)]
struct KeyConsumer;

#[handler]
impl KeyConsumer {
    /// Go: `_ *struct{ args.Key `of:"Foo"` }, foo *Foo`
    #[handles]
    fn handle_bar(&self, _bar: &Bar, #[key("Foo")] foo: Arc<Foo>) -> usize {
        foo.count()
    }
}

#[test]
fn resolves_string_keys() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<KeyProvider>()
            .handler::<KeyConsumer>()
            .build();
        assert_eq!(ctx.request::<usize>(&Bar::default()).await.unwrap(), 42);
        assert!(ctx.resolve::<Foo>().await.unwrap().is_none());
        assert_eq!(
            ctx.resolve_key::<Foo>("Foo")
                .await
                .unwrap()
                .unwrap()
                .count(),
            42
        );
    })
}

// --- custom resolver + metadata --------------------------------------------

#[derive(Debug)]
struct Config {
    base_url: &'static str,
    layout: &'static str,
}

struct DateFormat(&'static str);

/// Go's `Configuration` resolver selected by `_ *struct{ DefaultConfiguration }`
/// with a `layout:"..."` tag turned into `DateFormat` metadata.
#[derive(Default)]
struct Configuration(OnceLock<Arc<Config>>);

impl Resolver<Arc<Config>> for Configuration {
    fn resolve<'a>(
        &'a self,
        _: &'a Composer,
        spec: &'a DepSpec,
    ) -> BoxFuture<'a, Result<Arc<Config>, Error>> {
        let config = self.0.get_or_init(|| {
            Arc::new(Config {
                base_url: "https://server/api",
                layout: spec.metadata::<DateFormat>().map_or("RFC1123", |f| f.0),
            })
        });
        Box::pin(std::future::ready(Ok(config.clone())))
    }
}

#[derive(Default)]
struct DependencyResolverHandler;

#[handler]
impl DependencyResolverHandler {
    #[handles]
    fn use_resolver(
        &self,
        _foo: &Foo,
        #[resolver(Configuration)]
        #[meta(DateFormat("02 Jan 06 15:04 MST"))]
        config: Arc<Config>,
    ) -> Arc<Config> {
        config
    }
}

#[test]
fn uses_custom_dependency_resolver() {
    block_on(async {
        let ctx = Setup::new().handler::<DependencyResolverHandler>().build();
        let a = ctx.request::<Arc<Config>>(&Foo::default()).await.unwrap();
        let b = ctx.request::<Arc<Config>>(&Foo::default()).await.unwrap();
        assert_eq!(a.base_url, "https://server/api");
        assert_eq!(a.layout, "02 Jan 06 15:04 MST");
        assert!(Arc::ptr_eq(&a, &b), "resolver instance caches per binding");
    })
}

// --- composer injection -----------------------------------------------------

#[derive(Default)]
struct MultiHandler {
    seen: Mutex<Vec<&'static str>>,
}

#[handler(single)]
impl MultiHandler {
    /// Go: `HandleFoo(_ *handles.It, foo *Foo, composer miruken.Handler)`
    #[handles]
    async fn handle_foo(&self, foo: &Foo, composer: Composer) -> Result<(), Error> {
        self.seen.lock().unwrap().push("foo");
        if foo.inc() == 5 {
            return Err(Error::Invalid("count reached 5".into()));
        }
        composer.command(&Bar::default()).await
    }

    #[handles]
    fn handle_bar(&self, _bar: &Bar) {
        self.seen.lock().unwrap().push("bar");
    }
}

#[test]
fn injects_composer_for_nested_calls() {
    block_on(async {
        let ctx = Setup::new().handler::<MultiHandler>().build();
        ctx.command(&Foo::default()).await.unwrap();
        let handler = ctx.require::<MultiHandler>().await.unwrap();
        assert_eq!(*handler.seen.lock().unwrap(), ["foo", "bar"]);
    })
}

// --- hand-written Handler ---------------------------------------------------

/// Go: `FooHandler` implementing `Handle(callback, greedy, composer)` directly.
struct RawFooHandler;

impl Handler for RawFooHandler {
    fn handle<'a>(
        &'a self,
        cb: &'a mut Callback<'_>,
        _greedy: bool,
        composer: &'a Composer,
    ) -> BoxFuture<'a, HandleResult> {
        Box::pin(async move {
            match cb.input::<Foo>() {
                Some(foo) => {
                    foo.inc();
                    cb.respond(Instance::new("raw"));
                    let bar = Bar::default();
                    composer.handle(&mut Callback::handles(&bar), false).await
                }
                None => HandleResult::not_handled(),
            }
        })
    }
}

#[test]
fn raw_handlers_participate() {
    block_on(async {
        let ctx = Setup::new()
            .raw(RawFooHandler)
            .handler::<BarHandler>()
            .build();
        let foo = Foo::default();
        assert_eq!(ctx.request::<&str>(&foo).await.unwrap(), "raw");
        assert_eq!(foo.count(), 1);
    })
}
