//! The runtime-agnostic core under tokio's multi-threaded runtime: async handlers that
//! await tokio timers, a `single` built once across spawned tasks, batching across
//! `.await` points (tasks may move between worker threads), and concurrent scheduling.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use miruken::api::{self, Message};
use miruken::{handler, Batcher, Composer, Deferred, Error, Fulfill, Setup};
use tokio::time::sleep;

// --- async handler awaiting a tokio timer ---------------------------------------

struct Ping(u64);

#[derive(Default)]
struct PingHandler;

#[handler]
impl PingHandler {
    #[handles]
    async fn ping(ping: &Ping) -> String {
        sleep(Duration::from_millis(ping.0)).await;
        format!("pong after {}ms", ping.0)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn async_handler_awaits_tokio_sleep() {
    let ctx = Setup::new().handler::<PingHandler>().build();
    let started = Instant::now();
    let reply: String = ctx.request(&Ping(20)).await.unwrap();
    assert_eq!(reply, "pong after 20ms");
    assert!(started.elapsed() >= Duration::from_millis(20));
}

// --- single across spawned tasks --------------------------------------------------

static CONSTRUCTED: AtomicUsize = AtomicUsize::new(0);

struct Pool;

#[handler(single)]
impl Pool {
    #[constructor]
    async fn new() -> Self {
        CONSTRUCTED.fetch_add(1, Ordering::SeqCst);
        sleep(Duration::from_millis(25)).await;
        Pool
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn single_is_constructed_once_across_spawned_tasks() {
    let ctx = Setup::new().handler::<Pool>().build();
    let tasks: Vec<_> = (0..32)
        .map(|_| {
            let composer: Composer = (*ctx).clone();
            tokio::spawn(async move { composer.require::<Pool>().await.unwrap() })
        })
        .collect();
    let mut pools = Vec::new();
    for task in tasks {
        pools.push(task.await.unwrap());
    }
    assert_eq!(CONSTRUCTED.load(Ordering::SeqCst), 1);
    assert!(pools.iter().all(|p| Arc::ptr_eq(p, &pools[0])));
}

// --- cached instances that wait for each other ----------------------------------------

/// Cycles that span resolutions. Each test ends with a timeout instead of hanging.
mod cycles {
    use super::*;
    use miruken::Context;
    use tokio::sync::{Barrier, Notify};
    use tokio::time::timeout;

    const LIMIT: Duration = Duration::from_secs(10);

    /// Holds the first two constructions until both have started, so each has locked its
    /// own instance before it asks for the other's. Later ones pass.
    struct Gate {
        both: Barrier,
        arrived: AtomicUsize,
    }

    #[handler(single)]
    impl Gate {
        #[constructor]
        fn new() -> Self {
            Gate {
                both: Barrier::new(2),
                arrived: AtomicUsize::new(0),
            }
        }
    }

    impl Gate {
        async fn meet(&self) {
            if self.arrived.fetch_add(1, Ordering::SeqCst) < 2 {
                self.both.wait().await;
            }
        }
    }

    /// A type whose construction meets at the gate, then requires another.
    macro_rules! requires {
        ($lifestyle:ident: $($name:ident -> $needs:ident),*) => {$(
            struct $name;

            #[handler($lifestyle)]
            impl $name {
                #[constructor]
                async fn new(gate: Arc<Gate>, composer: Composer) -> Result<Self, Error> {
                    gate.meet().await;
                    composer.require::<$needs>().await?;
                    Ok($name)
                }
            }
        )*};
    }

    requires!(single: SingleA -> SingleB, SingleB -> SingleA);
    requires!(scoped: ScopedA -> ScopedB, ScopedB -> ScopedA);
    requires!(rooted: RootedA -> RootedB, RootedB -> RootedA);

    /// Resolves `A` and `B` at the same time, in two tasks; what failed.
    async fn resolve_both<A, B>(a: &Context, b: &Context) -> Vec<Error>
    where
        A: Send + Sync + 'static,
        B: Send + Sync + 'static,
    {
        let (a, b) = (Composer::clone(a), Composer::clone(b));
        let a = tokio::spawn(async move { a.require::<A>().await.map(|_| ()) });
        let b = tokio::spawn(async move { b.require::<B>().await.map(|_| ()) });
        let (a, b) = timeout(LIMIT, async { tokio::join!(a, b) })
            .await
            .expect("the two resolutions should not wait for each other");
        [a.unwrap(), b.unwrap()]
            .into_iter()
            .filter_map(Result::err)
            .collect()
    }

    fn assert_cycles(errors: &[Error]) {
        assert!(!errors.is_empty());
        for error in errors {
            let Error::Cycle { path } = error else {
                panic!("expected a cycle, got {error:?}");
            };
            // Whichever resolution found it, the path comes back to where it started.
            assert_eq!(path.len(), 3, "{path:?}");
            assert_eq!(path[0], path[2], "{path:?}");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn singles_that_need_each_other_are_a_cycle() {
        let ctx = Setup::new()
            .handler::<Gate>()
            .handler::<SingleA>()
            .handler::<SingleB>()
            .build();
        assert_cycles(&resolve_both::<SingleA, SingleB>(&ctx, &ctx).await);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn scoped_instances_that_need_each_other_are_a_cycle() {
        let ctx = Setup::new()
            .handler::<Gate>()
            .handler::<ScopedA>()
            .handler::<ScopedB>()
            .build();
        let child = ctx.child();
        assert_cycles(&resolve_both::<ScopedA, ScopedB>(&child, &child).await);
    }

    /// Sibling contexts share the root's instances, so they share the waits too.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn rooted_instances_resolved_from_siblings_are_a_cycle() {
        let ctx = Setup::new()
            .handler::<Gate>()
            .handler::<RootedA>()
            .handler::<RootedB>()
            .build();
        let (one, two) = (ctx.child(), ctx.child());
        assert_cycles(&resolve_both::<RootedA, RootedB>(&one, &two).await);
    }

    // `Outer` builds `Inner` itself; only `Inner` waits for `Other`, which needs `Outer`.
    requires!(single: Inner -> Other, Other -> Outer);

    struct Outer;

    #[handler(single)]
    impl Outer {
        #[constructor]
        fn new(_inner: Arc<Inner>) -> Self {
            Outer
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn an_enclosing_construction_waits_too() {
        let ctx = Setup::new()
            .handler::<Gate>()
            .handler::<Outer>()
            .handler::<Inner>()
            .handler::<Other>()
            .build();
        let errors = resolve_both::<Outer, Other>(&ctx, &ctx).await;
        assert!(!errors.is_empty());
        for error in errors {
            assert!(matches!(error, Error::Cycle { .. }), "{error:?}");
        }
    }

    #[derive(Default)]
    struct Built(AtomicUsize);

    #[handler(single)]
    impl Built {}

    struct Shared;

    #[handler(single)]
    impl Shared {
        #[constructor]
        async fn new(built: Arc<Built>) -> Self {
            built.0.fetch_add(1, Ordering::SeqCst);
            sleep(Duration::from_millis(20)).await;
            Shared
        }
    }

    requires!(single: Left -> Shared, Right -> Shared);

    struct Top;

    #[handler(single)]
    impl Top {
        #[constructor]
        async fn new(composer: Composer) -> Result<Self, Error> {
            let (left, right) =
                tokio::join!(composer.require::<Left>(), composer.require::<Right>());
            left?;
            right?;
            Ok(Top)
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_diamond_is_not_a_cycle() {
        let ctx = Setup::new()
            .handler::<Gate>()
            .handler::<Top>()
            .handler::<Left>()
            .handler::<Right>()
            .handler::<Shared>()
            .handler::<Built>()
            .build();
        timeout(LIMIT, ctx.require::<Top>()).await.unwrap().unwrap();
        let built = ctx.require::<Built>().await.unwrap();
        assert_eq!(built.0.load(Ordering::SeqCst), 1);
    }

    #[derive(Default)]
    struct Signals {
        started: Notify,
        finish: Notify,
    }

    #[handler(single)]
    impl Signals {}

    /// Finishes when told to.
    struct Slow;

    #[handler(single)]
    impl Slow {
        #[constructor]
        async fn new(signals: Arc<Signals>) -> Self {
            signals.started.notify_one();
            signals.finish.notified().await;
            Slow
        }
    }

    struct NeedsSlow;

    #[handler(single)]
    impl NeedsSlow {
        #[constructor]
        fn new(_slow: Arc<Slow>) -> Self {
            NeedsSlow
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn a_cancelled_wait_can_be_retried() {
        let ctx = Setup::new()
            .handler::<Slow>()
            .handler::<NeedsSlow>()
            .handler::<Signals>()
            .build();
        let signals = ctx.require::<Signals>().await.unwrap();
        let composer = Composer::clone(&ctx);
        let slow = tokio::spawn(async move { composer.require::<Slow>().await.map(|_| ()) });
        timeout(LIMIT, signals.started.notified()).await.unwrap();
        // `Slow` is being built, so this waits for it, until it is dropped.
        let waiting = timeout(Duration::from_millis(20), ctx.require::<NeedsSlow>()).await;
        assert!(waiting.is_err());

        signals.finish.notify_one();
        timeout(LIMIT, slow).await.unwrap().unwrap().unwrap();
        timeout(LIMIT, ctx.require::<NeedsSlow>())
            .await
            .unwrap()
            .unwrap();
    }
}

// --- batching -------------------------------------------------------------------------

struct Confirm(&'static str);

#[derive(Default)]
struct ConfirmHandler;

#[handler]
impl ConfirmHandler {
    #[handles]
    async fn confirm(confirm: &Confirm, composer: Composer) -> Deferred<String> {
        sleep(Duration::from_millis(5)).await;
        match composer.batcher::<ConfirmBatcher>() {
            Some(batch) => batch.confirm(confirm.0),
            None => Deferred::ready(confirm.0.into()),
        }
    }
}

#[derive(Default)]
struct ConfirmBatcher {
    pending: Mutex<Vec<(Fulfill<String>, String)>>,
}

impl ConfirmBatcher {
    fn confirm(&self, message: &str) -> Deferred<String> {
        let (fulfill, deferred) = Deferred::new();
        self.pending
            .lock()
            .unwrap()
            .push((fulfill, format!("{message} batch")));
        deferred
    }
}

impl Batcher for ConfirmBatcher {
    type Output = ();

    async fn complete(&self, _composer: &Composer) -> Result<(), Error> {
        let pending = std::mem::take(&mut *self.pending.lock().unwrap());
        sleep(Duration::from_millis(5)).await;
        for (fulfill, value) in pending {
            fulfill.resolve(value);
        }
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn batch_deferred_is_awaited_after_the_batch() {
    let ctx = Setup::new().handler::<ConfirmHandler>().build();
    let pending = ctx
        .batch(|batch| async move {
            let mut first: Deferred<String> = batch.request(&Confirm("hello")).await.unwrap();
            sleep(Duration::from_millis(5)).await;
            let second: Deferred<String> = batch.request(&Confirm("world")).await.unwrap();
            assert!(!first.is_settled());
            (first, second)
        })
        .await
        .unwrap();
    assert_eq!(pending.0.await.unwrap(), "hello batch");
    assert_eq!(pending.1.await.unwrap(), "world batch");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn awaiting_inside_the_batch_fails_after_the_task_may_have_moved() {
    let ctx = Setup::new().handler::<ConfirmHandler>().build();
    let inner = ctx
        .batch(|batch| async move {
            // Timers and the handler's own sleep let tokio resume this task on
            // another worker; the guard is set per poll, so it still applies.
            sleep(Duration::from_millis(5)).await;
            let pending: Deferred<String> = batch.request(&Confirm("hello")).await.unwrap();
            sleep(Duration::from_millis(5)).await;
            pending.await
        })
        .await
        .unwrap();
    assert!(matches!(inner, Err(Error::AwaitedInBatch)), "{inner:?}");
}

// --- concurrent scheduling ------------------------------------------------------------

struct Work(u64);

#[derive(Debug, PartialEq)]
struct Done(u64);

#[derive(Default)]
struct Finished(Mutex<Vec<u64>>);

#[handler(single)]
impl Finished {}

#[derive(Default)]
struct WorkHandler;

#[handler]
impl WorkHandler {
    #[handles]
    async fn work(work: &Work, finished: Arc<Finished>) -> Done {
        sleep(Duration::from_millis(work.0)).await;
        finished.0.lock().unwrap().push(work.0);
        Done(work.0)
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn concurrent_requests_overlap() {
    let ctx = Setup::new()
        .install(api::Feature)
        .handler::<WorkHandler>()
        .handler::<Finished>()
        .build();
    let started = Instant::now();
    let responses = ctx
        .concurrent([150, 100, 50].map(|ms| Message::new(Work(ms))))
        .await
        .unwrap();
    let elapsed = started.elapsed();

    let done: Vec<u64> = responses
        .iter()
        .map(|r| r.as_ref().unwrap().get::<Done>().unwrap().0)
        .collect();
    assert_eq!(done, [150, 100, 50], "responses keep request order");
    let finished = ctx.require::<Finished>().await.unwrap();
    assert_eq!(
        *finished.0.lock().unwrap(),
        [50, 100, 150],
        "shorter work finished first"
    );
    // Sequential would take 300ms; overlapping takes about 150ms.
    assert!(elapsed < Duration::from_millis(280), "took {elapsed:?}");
}

// --- overlapping effects and cascades ---------------------------------------------------

mod overlap {
    use super::*;
    use miruken::{handles, Cascade, Effect, Effects, HandleContext};
    use tokio::sync::Barrier;
    use tokio::time::timeout;

    /// Finishes only while another `Meet` of the same barrier is running.
    struct Meet(Arc<Barrier>);

    impl Effect for Meet {
        async fn apply(&self, _ctx: &HandleContext<'_>) -> Result<(), Error> {
            self.0.wait().await;
            Ok(())
        }
    }

    #[handles]
    async fn meet(cmd: &Meet) {
        cmd.0.wait().await;
    }

    struct RunEffects(Arc<Barrier>);

    #[handles]
    fn run_effects(cmd: &RunEffects) -> Effects {
        Effects::none()
            .effect(Meet(cmd.0.clone()))
            .effect(Meet(cmd.0.clone()))
    }

    struct RunCascade(Arc<Barrier>);

    #[handles]
    fn run_cascade(cmd: &RunCascade) -> Effects {
        Effects::none().effect(
            Cascade::new()
                .command(Meet(cmd.0.clone()))
                .command(Meet(cmd.0.clone())),
        )
    }

    #[tokio::test]
    async fn effects_overlap() {
        let ctx = Setup::new().handler::<run_effects>().build();
        let cmd = RunEffects(Arc::new(Barrier::new(2)));
        timeout(Duration::from_secs(10), ctx.command(&cmd))
            .await
            .expect("the effects should overlap")
            .unwrap();
    }

    #[tokio::test]
    async fn cascaded_commands_overlap() {
        let ctx = Setup::new()
            .handler::<run_cascade>()
            .handler::<meet>()
            .build();
        let cmd = RunCascade(Arc::new(Barrier::new(2)));
        timeout(Duration::from_secs(10), ctx.command(&cmd))
            .await
            .expect("the commands should overlap")
            .unwrap();
    }
}

// --- async effects on `rt::TokioSpawn` -----------------------------------------------

#[cfg(feature = "tokio")]
mod spawn {
    use super::*;
    use miruken::effect::Async;
    use miruken::{handles, rt, Effect, Effects, HandleContext};
    use tokio::sync::Notify;

    /// Waits for `start`, counts, then signals `done`.
    struct Signal {
        start: Arc<Notify>,
        done: Arc<Notify>,
        count: Arc<AtomicUsize>,
    }

    impl Effect for Signal {
        async fn apply(&self, _ctx: &HandleContext<'_>) -> Result<(), Error> {
            self.start.notified().await;
            self.count.fetch_add(1, Ordering::SeqCst);
            self.done.notify_one();
            Ok(())
        }
    }

    struct Go(Arc<Notify>, Arc<Notify>, Arc<AtomicUsize>);

    #[handles]
    fn go(cmd: &Go) -> Effects {
        Effects::none().effect(Async::new(Signal {
            start: cmd.0.clone(),
            done: cmd.1.clone(),
            count: cmd.2.clone(),
        }))
    }

    #[tokio::test]
    async fn async_effects_run_on_tokio() {
        let ctx = Setup::new().install(rt::TokioSpawn).handler::<go>().build();
        let cmd = Go(Arc::default(), Arc::default(), Arc::default());
        // The effect waits for `start`, so this would hang if the call awaited it.
        ctx.command(&cmd).await.unwrap();
        assert_eq!(cmd.2.load(Ordering::SeqCst), 0);
        cmd.0.notify_one();
        cmd.1.notified().await;
        assert_eq!(cmd.2.load(Ordering::SeqCst), 1);
    }
}

// --- bootstraps -------------------------------------------------------------------

struct Worker(Arc<Mutex<Vec<&'static str>>>);

impl miruken::Bootstrap for Worker {
    async fn startup(&self, _ctx: &miruken::Context) -> Result<(), Error> {
        sleep(Duration::from_millis(5)).await;
        self.0.lock().unwrap().push("up");
        Ok(())
    }

    async fn shutdown(&self) -> Result<(), Error> {
        sleep(Duration::from_millis(5)).await;
        self.0.lock().unwrap().push("down");
        Ok(())
    }
}

#[tokio::test]
async fn bootstraps_await_tokio_timers() {
    let log = Arc::new(Mutex::new(Vec::new()));
    let options = miruken::BootstrapOptions::new()
        .startup_timeout(Duration::from_secs(60))
        .shutdown_timeout(Duration::from_secs(60));
    let setup = Setup::new()
        .bootstrap(Worker(log.clone()))
        .with_options(options);
    // `start` can be spawned.
    let ctx = tokio::spawn(setup.start()).await.unwrap().unwrap();
    ctx.shutdown().await.unwrap();
    assert_eq!(*log.lock().unwrap(), ["up", "down"]);
}
