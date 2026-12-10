//! Async handlers, providers, constructors, filters and lazy dependencies
//! (Go returns `*promise.Promise[T]` for these).

#![allow(clippy::disallowed_names)]

mod common;

use std::future::Future;
use std::pin::{pin, Pin};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::Duration;

use common::*;
use miruken::{
    block_on, handler, BoxFuture, Error, Filter, HandleContext, Lazy, Next, Outcome, Setup,
};

/// Suspends once, like awaiting I/O that is not ready yet.
fn yield_now() -> impl Future<Output = ()> {
    let mut yielded = false;
    std::future::poll_fn(move |cx| {
        if yielded {
            Poll::Ready(())
        } else {
            yielded = true;
            cx.waker().wake_by_ref();
            Poll::Pending
        }
    })
}

/// Suspends for `duration` without blocking the executor thread. A helper thread wakes
/// the task once the time has passed, so it works with any runtime (or `block_on`).
fn sleep(duration: Duration) -> impl Future<Output = ()> {
    let shared = Arc::new(Mutex::new((false, None::<Waker>)));
    let mut started = false;
    std::future::poll_fn(move |cx| {
        let mut state = shared.lock().unwrap_or_else(PoisonError::into_inner);
        if state.0 {
            return Poll::Ready(());
        }
        state.1 = Some(cx.waker().clone());
        drop(state);
        if !started {
            started = true;
            let shared = Arc::clone(&shared);
            std::thread::spawn(move || {
                std::thread::sleep(duration);
                let mut state = shared.lock().unwrap_or_else(PoisonError::into_inner);
                state.0 = true;
                if let Some(waker) = state.1.take() {
                    waker.wake();
                }
            });
        }
        Poll::Pending
    })
}

// --- async methods everywhere ------------------------------------------------

struct Greeting(&'static str);

struct Greet(&'static str);

struct Database {
    greeting: Arc<Greeting>,
    connected: bool,
}

#[handler(single)]
impl Database {
    #[constructor]
    async fn connect(greeting: Arc<Greeting>) -> Result<Self, std::io::Error> {
        yield_now().await;
        Ok(Database {
            greeting,
            connected: false,
        })
    }

    #[init]
    async fn warm_up(&mut self, _foo: Option<Arc<Foo>>) {
        yield_now().await;
        self.connected = true;
    }
}

#[derive(Default)]
struct GreetingProvider;

#[handler]
impl GreetingProvider {
    #[provides]
    async fn greeting(&self) -> Greeting {
        yield_now().await;
        Greeting("Hello")
    }
}

#[derive(Default)]
struct GreetHandler;

#[handler]
impl GreetHandler {
    #[handles]
    async fn greet(&self, cmd: &Greet, db: Arc<Database>) -> Option<String> {
        yield_now().await;
        db.connected
            .then(|| format!("{}, {}!", db.greeting.0, cmd.0))
    }

    #[handles]
    async fn count(&self, bar: &Bar) {
        yield_now().await;
        bar.inc();
    }
}

fn greet_ctx() -> miruken::Context {
    Setup::new()
        .handler::<GreetHandler>()
        .handler::<Database>()
        .handler::<GreetingProvider>()
        .build()
}

#[test]
fn async_handlers_providers_constructors_and_inits() {
    block_on(async {
        let ctx = greet_ctx();
        let reply: String = ctx.request(&Greet("async")).await.unwrap();
        assert_eq!(reply, "Hello, async!");
        let bar = Bar::default();
        ctx.command(&bar).await.unwrap();
        assert_eq!(bar.count(), 1);
    })
}

#[test]
fn composer_futures_are_send() {
    fn assert_send<T: Send>(_: &T) {}
    let ctx = greet_ctx();
    let greet = Greet("send");
    let request = ctx.request::<String>(&greet);
    assert_send(&request);
    assert_send(&ctx.resolve::<Database>());
    assert_eq!(block_on(request).unwrap(), "Hello, send!");
}

// --- async filter -------------------------------------------------------------

#[derive(Default)]
struct Timing(Mutex<Vec<String>>);

#[derive(Default)]
struct TimingFilter;

#[handler]
impl TimingFilter {}

impl Filter for TimingFilter {
    fn next<'a>(
        &'a self,
        ctx: &'a HandleContext<'a>,
        next: Next<'a>,
    ) -> BoxFuture<'a, Result<Outcome, Error>> {
        Box::pin(async move {
            let timing = ctx.composer.require::<Timing>().await?;
            timing
                .0
                .lock()
                .unwrap()
                .push(format!("enter {}", ctx.binding.name()));
            yield_now().await;
            let out = next.pipe().await;
            timing
                .0
                .lock()
                .unwrap()
                .push(format!("exit {}", ctx.binding.name()));
            out
        })
    }
}

#[derive(Default)]
struct TimedHandler;

#[handler(filter(TimingFilter))]
impl TimedHandler {
    #[handles]
    async fn handle_foo(&self, foo: &Foo) -> usize {
        yield_now().await;
        foo.inc()
    }
}

#[derive(Default)]
struct TimingProvider(Arc<Timing>);

#[handler]
impl TimingProvider {
    #[provides]
    fn timing(&self) -> Arc<Timing> {
        self.0.clone()
    }
}

#[test]
fn async_filters_wrap_async_handlers() {
    let timing = Arc::new(Timing::default());
    let ctx = Setup::new()
        .handler::<TimedHandler>()
        .handler::<TimingFilter>()
        .instance(TimingProvider(timing.clone()))
        .build();
    assert_eq!(block_on(ctx.request::<usize>(&Foo::default())).unwrap(), 1);
    assert_eq!(
        *timing.0.lock().unwrap(),
        ["enter handle_foo", "exit handle_foo"]
    );
}

// --- Lazy dependencies ----------------------------------------------------------

struct Chicken {
    egg: Lazy<Egg>,
}

#[handler(single)]
impl Chicken {
    #[constructor]
    fn new(egg: Lazy<Egg>) -> Self {
        Chicken { egg }
    }
}

struct Egg {
    chicken: Arc<Chicken>,
}

#[handler]
impl Egg {
    #[constructor]
    fn new(chicken: Arc<Chicken>) -> Self {
        Egg { chicken }
    }
}

#[test]
fn lazy_dependencies_break_cycles() {
    block_on(async {
        let ctx = Setup::new().handler::<Chicken>().handler::<Egg>().build();
        let chicken = ctx.require::<Chicken>().await.unwrap();
        let egg = chicken.egg.get().await.unwrap();
        assert!(Arc::ptr_eq(&egg.chicken, &chicken));
    })
}

#[derive(Default)]
struct LazyMissing;

#[handler]
impl LazyMissing {
    #[handles]
    async fn handle_foo(&self, _foo: &Foo, bam: Lazy<Bam>) -> String {
        match bam.get().await {
            Ok(_) => "found".into(),
            Err(e) => e.to_string(),
        }
    }
}

#[test]
fn lazy_reports_missing_dependency_on_get() {
    let ctx = Setup::new().handler::<LazyMissing>().build();
    let reply = block_on(ctx.request::<String>(&Foo::default())).unwrap();
    assert!(reply.starts_with("unable to resolve bam"), "{reply}");
}

// --- single lifestyle under concurrency -------------------------------------------

static CONSTRUCTED: AtomicUsize = AtomicUsize::new(0);

struct Slow;

#[handler(single)]
impl Slow {
    #[constructor]
    async fn new() -> Self {
        CONSTRUCTED.fetch_add(1, Ordering::SeqCst);
        for _ in 0..5 {
            sleep(Duration::from_millis(5)).await;
        }
        Slow
    }
}

#[test]
fn single_is_constructed_once_across_threads() {
    let ctx = Setup::new().handler::<Slow>().build();
    let all: Vec<Arc<Slow>> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..8)
            .map(|_| s.spawn(|| block_on(ctx.require::<Slow>()).unwrap()))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    assert_eq!(CONSTRUCTED.load(Ordering::SeqCst), 1);
    assert!(all.iter().all(|s| Arc::ptr_eq(s, &all[0])));
}

static CANCEL_CONSTRUCTED: AtomicUsize = AtomicUsize::new(0);

struct Cancellable;

#[handler(single)]
impl Cancellable {
    #[constructor]
    async fn new() -> Self {
        CANCEL_CONSTRUCTED.fetch_add(1, Ordering::SeqCst);
        yield_now().await;
        Cancellable
    }
}

#[test]
fn cancelled_single_construction_releases_the_slot() {
    let ctx = Setup::new().handler::<Cancellable>().build();
    {
        // Start resolving, suspend inside the constructor, then drop the future.
        let mut first: Pin<&mut _> = pin!(ctx.require::<Cancellable>());
        let mut cx = Context::from_waker(Waker::noop());
        assert!(first.as_mut().poll(&mut cx).is_pending());
    }
    block_on(ctx.require::<Cancellable>()).unwrap();
    assert_eq!(CANCEL_CONSTRUCTED.load(Ordering::SeqCst), 2);
}
