//! Ports of miruken-go `test/handles_test.go`. Some of its cases are elsewhere:
//! Contravariant in `variance.rs`, HandleResult in `results.rs`, Metadata in
//! `metadata.rs`, CallSemantics and Intercept in `builders.rs`, Command in `inference.rs`
//! and Execute/All in `request_all.rs`.
//!
//! Not applicable:
//! - "PointerIndirect": a message is always passed by reference, so there is no value and
//!   pointer form of it to convert between.
//! - "EverythingSpec": a second way to declare the same binding in Go (a spec struct); there
//!   is one here.
//! - "Metadata/Invalid": `#[meta(expr)]` takes a typed value, so a bad one doesn't compile.
//! - "Execute/Mixed": a method has one role, so nothing handles and maps at once.
//! - "Invalid": handlers with a bad shape don't compile (`tests/ui`).
//!
//! "Execute/BestEffort" differs: Go returns a zero value, the port's `request_optional`
//! `None`.

#![allow(clippy::disallowed_names)]

mod common;

use std::any::Any;
use std::sync::{Arc, Mutex, OnceLock};

use common::*;
use miruken::api::Message;
use miruken::{
    block_on, handler, handles, upcast, Callback, Composer, DepSpec, Error, HandleContext,
    HandleResult, Handler, Instance, Lazy, Resolver, Setup,
};

// --- simple handles -------------------------------------------------------

#[derive(Default)]
struct BarHandler;

#[handler]
impl BarHandler {
    #[handles]
    fn handle_bar(bar: &Bar) {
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
    fn handle_foo(foo: &Foo) -> HandleResult {
        match foo.inc() {
            c if c % 3 == 0 => HandleResult::NOT_HANDLED
                .with_error(Error::Invalid(format!("{c} is divisible by 3"))),
            c if c % 2 == 0 => HandleResult::NOT_HANDLED,
            _ => HandleResult::HANDLED,
        }
    }
}

/// Go's Execute/BestEffort.
#[test]
fn best_effort_request_without_a_handler() {
    let ctx = Setup::new().handler::<BarHandler>().build();
    let foo = block_on(ctx.request_optional::<Arc<Foo>>(&Foo::default())).unwrap();
    assert!(foo.is_none());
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
    fn pong(ping: &Ping) -> Option<String> {
        (ping.0 % 2 == 1).then(|| format!("odd {}", ping.0))
    }
}

#[derive(Default)]
struct AnyPong;

#[handler]
impl AnyPong {
    #[handles]
    fn pong(ping: &Ping) -> Result<String, std::fmt::Error> {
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
            Err(Error::TypeMismatch { ref context, .. }) if context == "response"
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
    fn everything(cb: &dyn Any) -> HandleResult {
        if let Some(foo) = cb.downcast_ref::<Foo>() {
            foo.inc();
            HandleResult::HANDLED
        } else {
            HandleResult::NOT_HANDLED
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
        // CounterHandler's `Foo` comes before `any`, though registered after it.
        let foo = Foo::default();
        ctx.command(&foo).await.unwrap();
        assert_eq!(foo.count(), 1);
        // Greedy: both handlers run. CounterHandler sees 2 and declines.
        ctx.command_all(&foo).await.unwrap();
        assert_eq!(foo.count(), 3);
        // CounterHandler sees 3 and fails, which stops the call.
        let foo = Foo(Counted::new(2));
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
    fn strict_bars() -> Vec<Arc<Bar>> {
        vec![Arc::new(Bar(Counted::new(100)))]
    }
}

#[derive(Default)]
struct DependencyHandler;

#[handler]
impl DependencyHandler {
    /// Go: `RequiredDependency(_ *handles.It, foo *Foo, bar *Bar)`
    #[handles]
    fn required(boo: &Boo, foo: Arc<Foo>) -> usize {
        boo.inc();
        foo.count()
    }

    /// Go: `OptionalDependency(_ *handles.It, bar *Bar, _ *struct{ args.Optional }, foo *Foo)`
    #[handles]
    fn optional(baz: &Baz, missing: Option<Arc<Bam>>) -> bool {
        baz.inc();
        missing.is_some()
    }

    /// Go: `RequiredSliceDependency(_ *handles.It, boo *Boo, bars []*Bar)`
    #[handles]
    fn slice(_bam: &Bam, bars: Vec<Arc<Bar>>, #[strict] strict: Vec<Arc<Bar>>) -> (usize, usize) {
        (bars.len(), strict.len())
    }

    #[handles]
    fn unresolvable(_foo: &Foo, _bam: Arc<Bam>) {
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
    fn keyed() -> Arc<Foo> {
        Arc::new(Foo(Counted::new(42)))
    }
}

#[derive(Default)]
struct KeyConsumer;

#[handler]
impl KeyConsumer {
    /// Go: `_ *struct{ args.Key `of:"Foo"` }, foo *Foo`
    #[handles]
    fn handle_bar(_bar: &Bar, #[key("Foo")] foo: Arc<Foo>) -> usize {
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
    async fn resolve(&self, _: &Composer, spec: &DepSpec) -> Result<Arc<Config>, Error> {
        let config = self.0.get_or_init(|| {
            Arc::new(Config {
                base_url: "https://server/api",
                layout: spec.metadata::<DateFormat>().map_or("RFC1123", |f| f.0),
            })
        });
        Ok(config.clone())
    }
}

#[derive(Default)]
struct DependencyResolverHandler;

#[handler]
impl DependencyResolverHandler {
    #[handles]
    fn use_resolver(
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
    async fn handle(
        &self,
        cb: &mut Callback<'_>,
        _greedy: bool,
        composer: &Composer,
    ) -> HandleResult {
        match cb.input::<Foo>() {
            Some(foo) => {
                foo.inc();
                cb.respond(Instance::new("raw"));
                let bar = Bar::default();
                composer.handle(&mut Callback::handles(&bar), false).await
            }
            None => HandleResult::NOT_HANDLED,
        }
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

// --- several methods, some failing (Go's "Multiple") --------------------------

#[derive(Default)]
struct FailingMulti {
    foo: Foo,
    bar: Bar,
}

#[handler]
impl FailingMulti {
    #[handles]
    async fn handle_foo(&self, foo: &Foo, composer: Composer) -> Result<(), Error> {
        self.foo.inc();
        if foo.inc() == 5 {
            return Err(Error::Invalid("count reached 5".into()));
        }
        // Not handled, which doesn't matter to this method.
        let nested = composer.command(&Bar::default()).await;
        assert!(matches!(nested, Err(Error::NotHandled { .. })));
        Ok(())
    }

    #[handles]
    fn handle_bar(&self, bar: &Bar) -> HandleResult {
        self.bar.inc();
        if bar.inc().is_multiple_of(2) {
            HandleResult::HANDLED
        } else {
            HandleResult::NOT_HANDLED
        }
    }
}

#[test]
fn multiple_methods_of_one_handler() {
    block_on(async {
        let multi = Arc::new(FailingMulti::default());
        let ctx = Setup::new().shared(multi.clone()).build();
        let foo = Foo::default();
        for i in 1..=4 {
            ctx.command(&foo).await.unwrap();
            assert_eq!(foo.count(), i);
        }
        assert_eq!((multi.foo.count(), multi.bar.count()), (4, 4));

        let err = ctx.command(&foo).await.unwrap_err();
        assert_eq!(err.to_string(), "count reached 5");
        assert_eq!((multi.foo.count(), multi.bar.count()), (5, 4));
    })
}

// --- everything (Go's "Everything" and "EverythingImplicit") -------------------

/// Counts a `Foo` once and any other `Counter` twice.
#[handles]
fn everything(message: &dyn Any) -> HandleResult {
    if let Some(foo) = message.downcast_ref::<Foo>() {
        foo.inc();
    } else if let Some(bar) = message.downcast_ref::<Bar>() {
        bar.inc();
        bar.inc();
    } else {
        return HandleResult::NOT_HANDLED;
    }
    HandleResult::HANDLED
}

/// Reads the message from the callback.
#[handles]
fn everything_implicit(_message: &dyn Any, ctx: &HandleContext<'_>) -> HandleResult {
    let Some(bar) = ctx.callback().input::<Bar>() else {
        return HandleResult::NOT_HANDLED;
    };
    bar.inc();
    HandleResult::HANDLED
}

#[test]
fn everything_by_type() {
    block_on(async {
        let ctx = Setup::new().handler::<everything>().build();
        let foo = Foo::default();
        ctx.command(&foo).await.unwrap();
        assert_eq!(foo.count(), 1);
        ctx.command(&foo).await.unwrap();
        assert_eq!(foo.count(), 2);
        let bar = Bar::default();
        ctx.command(&bar).await.unwrap();
        assert_eq!(bar.count(), 2);

        let ctx = Setup::new().handler::<everything_implicit>().build();
        ctx.command(&bar).await.unwrap();
        assert_eq!(bar.count(), 3);
        assert!(ctx.command(&foo).await.is_err());
    })
}

// --- dependencies from the call (Go's "Dependencies" with `provides.With`) -----

#[derive(Default)]
struct CountDependencies;

#[handler]
impl CountDependencies {
    #[handles]
    fn required_slice(boo: &Boo, bars: Vec<Arc<Bar>>) {
        boo.inc();
        bars.iter().for_each(|bar| {
            bar.inc();
        });
    }

    #[handles]
    fn optional(bar: &Bar, foo: Option<Arc<Foo>>) {
        bar.inc();
        if let Some(foo) = foo {
            foo.inc();
        }
    }

    #[handles]
    fn optional_slice(baz: &Baz, bars: Option<Vec<Arc<Bar>>>) {
        baz.inc();
        // Not strict, so every provider: never `None`.
        for bar in bars.unwrap() {
            bar.inc();
        }
    }

    #[handles]
    fn strict_slice(bam: &Bam, #[strict] bars: Vec<Arc<Bar>>) {
        bam.inc();
        bars.iter().for_each(|bar| {
            bar.inc();
        });
    }

    #[handles]
    fn optional_strict_slice(_foo: &Foo, #[strict] bars: Option<Vec<Arc<Bar>>>) -> Option<usize> {
        Some(bars.map_or(0, |bars| bars.len()))
    }
}

#[test]
fn dependencies_from_the_call() {
    block_on(async {
        let ctx = Setup::new().handler::<CountDependencies>().build();
        let bars = [Arc::new(Bar::default()), Arc::new(Bar::default())];
        let counts = || bars.iter().map(|b| b.count()).collect::<Vec<_>>();
        let each = ctx
            .with_shared(bars[0].clone())
            .with_shared(bars[1].clone());
        let whole = ctx.with(bars.to_vec());

        // RequiredSlice
        let boo = Boo::default();
        each.command(&boo).await.unwrap();
        assert_eq!(boo.count(), 1);
        assert_eq!(counts(), [1, 1]);

        // Optional and OptionalWithValue
        let (bar, foo) = (Bar::default(), Arc::new(Foo::default()));
        ctx.command(&bar).await.unwrap();
        ctx.with_shared(foo.clone()).command(&bar).await.unwrap();
        assert_eq!((bar.count(), foo.count()), (2, 1));

        // OptionalSlice
        let baz = Baz::default();
        ctx.command(&baz).await.unwrap();
        each.command(&baz).await.unwrap();
        assert_eq!(baz.count(), 2);
        assert_eq!(counts(), [2, 2]);

        // StrictSlice: single values don't make up a slice.
        let bam = Bam::default();
        let err = each.command(&bam).await.unwrap_err();
        assert!(matches!(err, Error::NotHandled { .. }), "{err}");
        assert_eq!(bam.count(), 0);
        whole.command(&bam).await.unwrap();
        assert_eq!(bam.count(), 1);
        assert_eq!(counts(), [3, 3]);

        // `args.Optional` with `args.Strict`
        let foo = Foo::default();
        assert_eq!(each.request::<usize>(&foo).await.unwrap(), 0);
        assert_eq!(whole.request::<usize>(&foo).await.unwrap(), 2);
    })
}

// --- untyped and repeated answers (Go's "Execute") ------------------------------

#[derive(Default)]
struct CountByTwo;

#[handler]
impl CountByTwo {
    #[handles]
    fn count(foo: &Foo) -> usize {
        foo.inc();
        foo.inc()
    }
}

/// Go's `Execute[any]`.
#[test]
fn a_response_of_any_type() {
    block_on(async {
        let ctx = Setup::new().handler::<CountByTwo>().build();
        let foo = Foo::default();
        let mut cb = Callback::handles(&foo);
        assert_eq!(ctx.handle(&mut cb, false).await, HandleResult::HANDLED);
        assert_eq!(*cb.result::<usize>().unwrap(), 2);
        let message = Message::new(Foo::default());
        let response = ctx.send_message(&message).await.unwrap();
        assert_eq!(*response.get::<usize>().unwrap(), 2);
    })
}

/// Go's `ExecuteAll` "Invariant": the registered instance and the inferred one answer.
#[test]
fn every_instance_answers_a_greedy_request() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<CountByTwo>()
            .instance(CountByTwo)
            .build();
        let foo = Foo(Counted::new(1));
        assert_eq!(ctx.request_all::<usize>(&foo).await.unwrap(), [3, 5]);
    })
}

// --- functions (Go's "Function Binding") ---------------------------------------

trait Counter: Send + Sync {
    fn add(&self);
}

impl Counter for Bar {
    fn add(&self) {
        self.inc();
    }
}

#[handles]
fn handle_foo(foo: &Foo) {
    foo.inc();
}

#[handles]
fn handle_counted(counter: &dyn Counter) {
    counter.add();
    counter.add();
}

#[test]
fn function_bindings() {
    block_on(async {
        let ctx = Setup::new()
            .assignable(upcast!(Bar => dyn Counter))
            .handler::<handle_foo>()
            .handler::<handle_counted>()
            .build();
        let foo = Foo::default();
        ctx.command(&foo).await.unwrap();
        assert_eq!(foo.count(), 1);
        let bar = Bar(Counted::new(1));
        ctx.command(&bar).await.unwrap();
        assert_eq!(bar.count(), 3);

        // "Explicit": the instance and the inferred one.
        let ctx = Setup::new()
            .assignable(upcast!(Bar => dyn Counter))
            .handler::<handle_foo>()
            .handler::<handle_counted>()
            .instance(handle_foo {})
            .instance(handle_counted {})
            .build();
        let foo = Foo::default();
        ctx.command_all(&foo).await.unwrap();
        assert_eq!(foo.count(), 2);
        let bar = Bar(Counted::new(1));
        ctx.command_all(&bar).await.unwrap();
        assert_eq!(bar.count(), 5);
    })
}

// --- async (Go's `TestHandlesAsync`) ---------------------------------------------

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
struct SimpleAsyncHandler;

#[handler]
impl SimpleAsyncHandler {
    #[handles]
    async fn bar(bar: &Bar) -> usize {
        pause().await;
        bar.inc()
    }

    #[handles]
    async fn boo(boo: &Boo, baz: Arc<Baz>) -> Arc<Baz> {
        boo.inc();
        baz.inc();
        baz
    }

    /// Go takes a `*promise.Promise[*Baz]`, whose provider is async.
    #[handles]
    async fn bam(bam: &Bam, baz: Lazy<Baz>) -> Result<Arc<Baz>, Error> {
        bam.inc();
        bam.inc();
        let baz = baz.get().await?;
        baz.inc();
        Ok(baz)
    }

    /// The same for a provider that isn't async.
    #[handles]
    async fn foo(foo: &Foo, boo: Lazy<Boo>) -> Result<Arc<Boo>, Error> {
        foo.inc();
        foo.inc();
        let boo = boo.get().await?;
        boo.inc();
        Ok(boo)
    }

    #[provides]
    async fn baz() -> Baz {
        pause().await;
        Baz::default()
    }

    #[provides]
    fn provide_boo() -> Boo {
        Boo(Counted::new(5))
    }
}

#[test]
fn async_simple() {
    block_on(async {
        let ctx = Setup::new().handler::<SimpleAsyncHandler>().build();
        // Promise command, then query
        let bar = Bar(Counted::new(2));
        ctx.command(&bar).await.unwrap();
        assert_eq!(ctx.request::<usize>(&bar).await.unwrap(), 4);
        // Promise dependency
        let boo = Boo(Counted::new(4));
        let baz: Arc<Baz> = ctx.request(&boo).await.unwrap();
        assert_eq!((boo.count(), baz.count()), (5, 1));
        // Promise dependency arg
        let bam = Bam(Counted::new(2));
        let baz: Arc<Baz> = ctx.request(&bam).await.unwrap();
        assert_eq!((bam.count(), baz.count()), (4, 1));
        // Promise dependency arg lift
        let foo = Foo(Counted::new(3));
        let boo: Arc<Boo> = ctx.request(&foo).await.unwrap();
        assert_eq!((foo.count(), boo.count()), (5, 6));
    })
}

#[derive(Default)]
struct ComplexAsyncHandler;

#[handler]
impl ComplexAsyncHandler {
    /// The `Vec` is one response, as for a `handles.Strict` method in Go.
    #[handles]
    fn foo(foo: &Foo, baz: Vec<Arc<Baz>>) -> Vec<Arc<Baz>> {
        foo.inc();
        baz
    }

    #[provides]
    fn baz() -> Baz {
        Baz::default()
    }

    #[provides]
    async fn baz_async() -> Baz {
        pause().await;
        Baz::default()
    }

    #[handles]
    async fn fail(_bar: &Bar) -> Result<usize, Error> {
        pause().await;
        Err(Error::Invalid("bad Bar".into()))
    }
}

#[test]
fn async_complex_and_errors() {
    block_on(async {
        let ctx = Setup::new().handler::<ComplexAsyncHandler>().build();
        // Promise strict many dependency
        let foo = Foo(Counted::new(4));
        let baz: Vec<Arc<Baz>> = ctx.request(&foo).await.unwrap();
        assert_eq!((foo.count(), baz.len()), (5, 2));
        // Reject promise
        let err = ctx.request::<usize>(&Bar::default()).await.unwrap_err();
        assert_eq!(err.to_string(), "bad Bar");
    })
}
