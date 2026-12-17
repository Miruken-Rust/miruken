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

    struct NeedBoth;

    #[miruken::handles]
    fn need_both(_cmd: &NeedBoth, _a: Arc<SingleA>, _b: Arc<SingleB>) {}

    /// One method's dependencies overlap, so they can wait for each other in one task.
    #[tokio::test]
    async fn dependencies_of_a_method_that_need_each_other_are_a_cycle() {
        let ctx = Setup::new()
            .handler::<Gate>()
            .handler::<SingleA>()
            .handler::<SingleB>()
            .handler::<need_both>()
            .build();
        let result = timeout(LIMIT, ctx.command(&NeedBoth))
            .await
            .expect("the dependencies should not wait for each other");
        assert_cycles(&[result.unwrap_err()]);
    }

    struct NeedEither;

    #[miruken::handles]
    fn need_a(_cmd: &NeedEither, _a: Arc<SingleA>) {}

    #[miruken::handles]
    fn need_b(_cmd: &NeedEither, _b: Arc<SingleB>) {}

    /// So can the handlers of a greedy call.
    #[tokio::test]
    async fn handlers_of_a_greedy_call_that_need_each_other_are_a_cycle() {
        let ctx = Setup::new()
            .handler::<Gate>()
            .handler::<SingleA>()
            .handler::<SingleB>()
            .handler::<need_a>()
            .handler::<need_b>()
            .build();
        let result = timeout(LIMIT, ctx.command_all(&NeedEither))
            .await
            .expect("the handlers should not wait for each other");
        assert!(result.unwrap_err().to_string().contains("cycl"));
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

// --- overlapping dependencies -----------------------------------------------------------

mod dependencies {
    use super::*;
    use miruken::{handles, provides, DepSpec, Resolver};
    use tokio::sync::Barrier;
    use tokio::time::timeout;

    const LIMIT: Duration = Duration::from_secs(10);

    struct Both(Barrier);

    #[handler(single)]
    impl Both {
        #[constructor]
        fn new() -> Self {
            Both(Barrier::new(2))
        }
    }

    struct One;
    struct Two;

    /// Finishes only while `two` (or `Meeting`) is running.
    #[provides]
    async fn one(both: Arc<Both>) -> One {
        both.0.wait().await;
        One
    }

    #[provides]
    async fn two(both: Arc<Both>) -> Two {
        both.0.wait().await;
        Two
    }

    fn setup() -> Setup {
        Setup::new()
            .handler::<Both>()
            .handler::<one>()
            .handler::<two>()
    }

    struct Run;

    #[handles]
    fn method(_run: &Run, _one: Arc<One>, _two: Arc<Two>) -> &'static str {
        "ran"
    }

    #[tokio::test]
    async fn of_a_method_overlap() {
        let ctx = setup().handler::<method>().build();
        let ran: &str = timeout(LIMIT, ctx.request(&Run))
            .await
            .expect("the dependencies should overlap")
            .unwrap();
        assert_eq!(ran, "ran");
    }

    struct Constructed;

    #[handler]
    impl Constructed {
        #[constructor]
        fn new(_one: Arc<One>, _two: Arc<Two>) -> Self {
            Constructed
        }
    }

    #[tokio::test]
    async fn of_a_constructor_overlap() {
        let ctx = setup().handler::<Constructed>().build();
        timeout(LIMIT, ctx.require::<Constructed>())
            .await
            .expect("the dependencies should overlap")
            .unwrap();
    }

    #[derive(Default)]
    struct Initialized(bool);

    #[handler]
    impl Initialized {
        #[init]
        fn init(&mut self, _one: Arc<One>, _two: Arc<Two>) {
            self.0 = true;
        }
    }

    #[tokio::test]
    async fn of_an_init_overlap() {
        let ctx = setup().handler::<Initialized>().build();
        let initialized = timeout(LIMIT, ctx.require::<Initialized>())
            .await
            .expect("the dependencies should overlap")
            .unwrap();
        assert!(initialized.0);
    }

    /// Meets the ordinary dependency next to it.
    #[derive(Default)]
    struct Meeting;

    impl Resolver<u32> for Meeting {
        async fn resolve(&self, composer: &Composer, _: &DepSpec) -> Result<u32, Error> {
            composer.require::<Both>().await?.0.wait().await;
            Ok(7)
        }
    }

    /// The parameters that aren't awaited keep their places between those that are.
    #[handles]
    fn mixed(
        _run: &Run,
        _composer: Composer,
        #[resolver(Meeting)] number: u32,
        ctx: &miruken::HandleContext<'_>,
        _one: Arc<One>,
        missing: Option<Arc<Two>>,
    ) -> String {
        format!("{number} {} {}", ctx.greedy(), missing.is_none())
    }

    #[tokio::test]
    async fn with_a_resolver_overlap() {
        let ctx = Setup::new()
            .handler::<Both>()
            .handler::<one>()
            .handler::<mixed>()
            .build();
        let mixed: String = timeout(LIMIT, ctx.request(&Run))
            .await
            .expect("the dependencies should overlap")
            .unwrap();
        assert_eq!(mixed, "7 false true");
    }

    #[derive(Debug)]
    struct Slow;
    struct Quick;
    struct Never;

    #[derive(Default)]
    struct Started(AtomicUsize);

    #[handler(single)]
    impl Started {}

    #[provides]
    async fn slow() -> Result<Slow, std::io::Error> {
        sleep(Duration::from_millis(20)).await;
        Err(std::io::Error::other("slow"))
    }

    #[provides]
    fn quick() -> Result<Quick, std::io::Error> {
        Err(std::io::Error::other("quick"))
    }

    #[provides]
    fn never(started: Arc<Started>) -> Never {
        started.0.fetch_add(1, Ordering::SeqCst);
        Never
    }

    #[handles]
    fn fails(_run: &Run, _slow: Arc<Slow>, _quick: Arc<Quick>, _never: Arc<Never>) {}

    #[tokio::test]
    async fn fail_with_the_first_failure_in_parameter_order() {
        let ctx = Setup::new()
            .handler::<slow>()
            .handler::<quick>()
            .handler::<never>()
            .handler::<Started>()
            .handler::<fails>()
            .build();
        let error = ctx.command(&Run).await.unwrap_err();
        // `quick` fails first in time.
        assert!(error.to_string().contains("slow"), "{error}");
        // It did so without waiting, so what follows it isn't resolved.
        let started = ctx.require::<Started>().await.unwrap();
        assert_eq!(started.0.load(Ordering::SeqCst), 0);
    }
}

// --- overlapping handlers of a greedy call -------------------------------------------------

mod greedy {
    use super::*;
    use miruken::{
        maps, provides, Callback, Context, HandleResult, Handler, Instance, TraversingAxis,
    };
    use tokio::sync::Barrier;
    use tokio::time::timeout;

    const LIMIT: Duration = Duration::from_secs(10);

    /// Each handler waits for another one: none finishes alone.
    struct Meet(Barrier);

    impl Meet {
        fn new() -> Self {
            Meet(Barrier::new(2))
        }
    }

    struct Guest(i32);

    #[handler(no_constructor)]
    impl Guest {
        #[handles]
        async fn meet(&self, meet: &Meet) -> i32 {
            meet.0.wait().await;
            self.0
        }
    }

    struct RawGuest(i32);

    impl Handler for RawGuest {
        async fn handle(
            &self,
            cb: &mut Callback<'_>,
            _greedy: bool,
            _composer: &Composer,
        ) -> HandleResult {
            let Some(meet) = cb.input::<Meet>() else {
                return HandleResult::NOT_HANDLED;
            };
            meet.0.wait().await;
            cb.respond(Instance::new(self.0));
            HandleResult::HANDLED
        }
    }

    async fn all_meet(composer: &Composer) -> Vec<i32> {
        timeout(LIMIT, composer.request_all(&Meet::new()))
            .await
            .expect("the handlers should overlap")
            .unwrap()
    }

    #[tokio::test]
    async fn commands_and_events_overlap() {
        let ctx = Setup::new().instance(Guest(1)).raw(RawGuest(2)).build();
        assert_eq!(all_meet(&ctx).await, [1, 2]);

        let meet = Meet::new();
        timeout(LIMIT, ctx.command_all(&meet))
            .await
            .expect("command_all should overlap")
            .unwrap();
        timeout(LIMIT, ctx.publish(&meet))
            .await
            .expect("publish should overlap")
            .unwrap();
        timeout(LIMIT, ctx.broadcast().command(&meet))
            .await
            .expect("broadcast should overlap")
            .unwrap();
    }

    /// Two methods of one type.
    #[derive(Default)]
    struct TwoMethods;

    #[handler]
    impl TwoMethods {
        #[handles]
        async fn one(meet: &Meet) -> i32 {
            meet.0.wait().await;
            1
        }

        #[handles]
        async fn two(meet: &Meet) -> i32 {
            meet.0.wait().await;
            2
        }
    }

    #[tokio::test]
    async fn methods_of_one_handler_overlap() {
        let ctx = Setup::new().handler::<TwoMethods>().build();
        assert_eq!(all_meet(&ctx).await, [1, 2]);
    }

    #[tokio::test]
    async fn handlers_in_two_contexts_overlap() {
        let root = Setup::new().build();
        root.add_handler(Guest(2));
        let child = root.child();
        child.add_handler(Guest(1));
        assert_eq!(all_meet(&child).await, [1, 2]);

        // The same along another axis.
        let grandchild = child.child();
        grandchild.add_handler(Guest(3));
        let axis = child.axis(TraversingAxis::SelfOrChild);
        assert_eq!(all_meet(&axis).await, [1, 3]);
    }

    #[tokio::test]
    async fn a_context_handler_overlaps_a_registered_one() {
        let ctx = Setup::new().instance(Guest(2)).build();
        ctx.add_handler(Guest(1));
        assert_eq!(all_meet(&ctx).await, [1, 2]);
    }

    #[tokio::test]
    async fn a_layer_overlaps_what_is_below_it() {
        let ctx = Setup::new().instance(Guest(2)).build();
        assert_eq!(all_meet(&ctx.with_handler(Guest(1))).await, [1, 2]);
        let bare = Setup::new().build();
        let layers = bare.with_handler(Guest(2)).with_handler(Guest(1));
        assert_eq!(all_meet(&layers).await, [1, 2]);
    }

    /// Provided twice, so inference finds two instances of it.
    struct Twin(i32);

    #[handler(no_constructor)]
    impl Twin {
        #[handles]
        async fn meet(&self, meet: &Meet) -> i32 {
            meet.0.wait().await;
            self.0
        }
    }

    #[provides]
    fn second_twin() -> Twin {
        Twin(2)
    }

    #[provides]
    fn first_twin() -> Twin {
        Twin(1)
    }

    #[tokio::test]
    async fn instances_of_an_inferred_type_overlap() {
        let ctx = Setup::new()
            .handler::<Twin>()
            .handler::<first_twin>()
            .handler::<second_twin>()
            .build();
        assert_eq!(all_meet(&ctx).await, [1, 2]);
    }

    struct Table(Barrier);

    #[handler(single)]
    impl Table {
        #[constructor]
        fn new() -> Self {
            Table(Barrier::new(2))
        }
    }

    #[provides]
    async fn one(table: Arc<Table>) -> i32 {
        table.0.wait().await;
        1
    }

    #[provides]
    async fn two(table: Arc<Table>) -> i32 {
        table.0.wait().await;
        2
    }

    #[tokio::test]
    async fn providers_overlap() {
        let ctx = Setup::new()
            .handler::<Table>()
            .handler::<one>()
            .handler::<two>()
            .build();
        let all = timeout(LIMIT, ctx.resolve_all::<i32>())
            .await
            .expect("the providers should overlap")
            .unwrap();
        assert_eq!(all.iter().map(|i| **i).collect::<Vec<_>>(), [1, 2]);
    }

    #[maps]
    async fn to_text(number: &i32, table: Arc<Table>) -> String {
        table.0.wait().await;
        number.to_string()
    }

    #[tokio::test]
    async fn elements_of_map_all_overlap() {
        let ctx = Setup::new().handler::<Table>().handler::<to_text>().build();
        let texts: Vec<String> = timeout(LIMIT, ctx.map_all(&[1, 2]))
            .await
            .expect("the elements should overlap")
            .unwrap();
        assert_eq!(texts, ["1", "2"]);
    }

    /// What ran, in order.
    #[derive(Default)]
    struct Steps(Mutex<Vec<String>>);

    impl Steps {
        fn push(&self, step: impl Into<String>) {
            self.0.lock().unwrap().push(step.into());
        }

        fn take(&self) -> Vec<String> {
            std::mem::take(&mut self.0.lock().unwrap())
        }
    }

    /// Logs its start and end, waits for the milliseconds given, if any, then returns the
    /// result.
    struct Step(&'static str, u64, fn() -> HandleResult);

    impl Handler for Step {
        async fn handle(
            &self,
            cb: &mut Callback<'_>,
            _greedy: bool,
            _composer: &Composer,
        ) -> HandleResult {
            let Some(steps) = cb.input::<Steps>() else {
                return HandleResult::NOT_HANDLED;
            };
            steps.push(format!("{} start", self.0));
            if self.1 > 0 {
                sleep(Duration::from_millis(self.1)).await;
            }
            steps.push(format!("{} end", self.0));
            (self.2)()
        }
    }

    fn handled() -> HandleResult {
        HandleResult::HANDLED
    }

    fn stopped() -> HandleResult {
        HandleResult::HANDLED_AND_STOP
    }

    fn failed(message: &'static str) -> HandleResult {
        HandleResult::NOT_HANDLED.with_error(Error::failed(std::io::Error::other(message)))
    }

    fn steps(first: Step, second: Step) -> Context {
        Setup::new().raw(first).raw(second).build()
    }

    #[tokio::test]
    async fn a_stop_without_waiting_keeps_later_handlers_from_starting() {
        let ctx = steps(Step("a", 0, stopped), Step("b", 0, handled));
        let seen = Steps::default();
        ctx.command_all(&seen).await.unwrap();
        assert_eq!(seen.take(), ["a start", "a end"]);
    }

    #[tokio::test]
    async fn a_stop_after_waiting_does_not() {
        let ctx = steps(Step("a", 20, stopped), Step("b", 0, handled));
        let seen = Steps::default();
        ctx.command_all(&seen).await.unwrap();
        assert_eq!(seen.take(), ["a start", "b start", "b end", "a end"]);
    }

    #[tokio::test]
    async fn a_failure_after_waiting_lets_the_others_finish() {
        let ctx = steps(Step("a", 5, || failed("a")), Step("b", 40, handled));
        let seen = Steps::default();
        let error = ctx.command_all(&seen).await.unwrap_err();
        assert!(error.to_string().contains('a'), "{error}");
        assert_eq!(seen.take(), ["a start", "b start", "a end", "b end"]);
    }

    #[tokio::test]
    async fn a_ready_failure_lets_the_started_ones_finish() {
        let ctx = Setup::new()
            .raw(Step("a", 20, handled))
            .raw(Step("b", 0, || failed("b")))
            .raw(Step("c", 0, handled))
            .build();
        let seen = Steps::default();
        ctx.command_all(&seen).await.unwrap_err();
        assert_eq!(seen.take(), ["a start", "b start", "b end", "a end"]);
    }

    #[tokio::test]
    async fn failures_combine_in_dispatch_order() {
        // The second fails first in time.
        let ctx = steps(
            Step("a", 30, || failed("first")),
            Step("b", 5, || failed("second")),
        );
        let error = ctx.command_all(&Steps::default()).await.unwrap_err();
        let Error::Multiple(errors) = &error else {
            panic!("expected both failures: {error}");
        };
        let errors: Vec<String> = errors.iter().map(ToString::to_string).collect();
        assert!(errors[0].contains("first"), "{errors:?}");
        assert!(errors[1].contains("second"), "{errors:?}");
    }

    /// A call that isn't greedy knows the answer of one handler before it tries the next.
    #[tokio::test]
    async fn other_calls_stay_one_at_a_time() {
        let ctx = steps(
            Step("a", 20, || HandleResult::NOT_HANDLED),
            Step("b", 0, handled),
        );
        let seen = Steps::default();
        ctx.command(&seen).await.unwrap();
        assert_eq!(seen.take(), ["a start", "a end", "b start", "b end"]);

        let ctx = steps(Step("a", 20, handled), Step("b", 0, handled));
        ctx.command(&seen).await.unwrap();
        assert_eq!(seen.take(), ["a start", "a end"]);
    }

    #[maps]
    async fn checked(number: &i64, steps: Arc<Steps>) -> Result<String, std::io::Error> {
        steps.push(format!("{number} start"));
        match number {
            n if *n < 0 => Err(std::io::Error::other(format!("negative {n}"))),
            n => {
                sleep(Duration::from_millis(20)).await;
                steps.push(format!("{n} end"));
                Ok(n.to_string())
            }
        }
    }

    #[tokio::test]
    async fn an_element_that_fails_at_once_ends_map_all() {
        let ctx = Setup::new().handler::<checked>().build();
        ctx.store(Steps::default());
        let error = ctx.map_all::<String, _>(&[1_i64, -2, 3]).await.unwrap_err();
        assert!(error.to_string().contains("negative -2"), "{error}");
        let seen = ctx.require::<Steps>().await.unwrap();
        assert_eq!(seen.take(), ["1 start", "-2 start", "1 end"]);
    }
}

// --- async and detached effects on `rt::TokioSpawn` ----------------------------------

#[cfg(feature = "tokio")]
mod spawn {
    use super::*;
    use miruken::effect::{Async, Detached};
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
        Effects::none().effect(Detached::new(Signal {
            start: cmd.0.clone(),
            done: cmd.1.clone(),
            count: cmd.2.clone(),
        }))
    }

    #[tokio::test]
    async fn detached_effects_run_on_tokio() {
        let ctx = Setup::new().install(rt::TokioSpawn).handler::<go>().build();
        let cmd = Go(Arc::default(), Arc::default(), Arc::default());
        // The effect waits for `start`, so this would hang if the call awaited it.
        ctx.command(&cmd).await.unwrap();
        assert_eq!(cmd.2.load(Ordering::SeqCst), 0);
        cmd.0.notify_one();
        cmd.1.notified().await;
        assert_eq!(cmd.2.load(Ordering::SeqCst), 1);
    }

    /// Blocks its thread until every effect sharing the barrier does, then counts.
    struct Meet(Arc<std::sync::Barrier>, Arc<AtomicUsize>);

    impl Effect for Meet {
        async fn apply(&self, _ctx: &HandleContext<'_>) -> Result<(), Error> {
            self.0.wait();
            self.1.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    struct MeetUp(Arc<AtomicUsize>);

    #[handles]
    fn meet_up(cmd: &MeetUp) -> Effects {
        let barrier = Arc::new(std::sync::Barrier::new(2));
        Effects::none()
            .effect(Async::new(Meet(barrier.clone(), cmd.0.clone())))
            .effect(Async::new(Meet(barrier, cmd.0.clone())))
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn async_effects_that_block_overlap_on_tokio() {
        let ctx = Setup::new()
            .install(rt::TokioSpawn)
            .handler::<meet_up>()
            .build();
        let cmd = MeetUp(Arc::default());
        // Without a thread for each, the first effect would block the second forever.
        ctx.command(&cmd).await.unwrap();
        assert_eq!(cmd.0.load(Ordering::SeqCst), 2);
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
