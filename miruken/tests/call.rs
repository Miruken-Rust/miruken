//! `Composer::call` (Go's `miruken.MakeCaller`): functions with resolved arguments.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::task::Poll;

use miruken::{block_on, handles, provides, Composer, Context, Error, Lazy, Setup};

#[derive(Debug)]
struct One(i32);
#[derive(Debug)]
struct Two(i32);
#[derive(Debug)]
struct Missing;

fn context() -> Context {
    Setup::new().with(One(1)).with(Two(2)).build()
}

/// The dependency and the reason of an `Error::Unresolved`.
fn unresolved<T: std::fmt::Debug>(result: Result<T, Error>) -> (String, String) {
    match result {
        Err(Error::Unresolved { dependency, reason }) => (dependency, reason),
        other => panic!("expected an unresolved dependency, got {other:?}"),
    }
}

#[test]
fn without_dependencies() {
    assert_eq!(block_on(context().call(|| async { 7 })).unwrap(), 7);
}

#[test]
fn one_dependency() {
    let one = block_on(context().call(|one: Arc<One>| async move { one.0 }));
    assert_eq!(one.unwrap(), 1);
}

#[test]
fn several_dependencies() {
    let all = block_on(context().call(
        |one: Arc<One>, ones: Vec<Arc<One>>, two: Lazy<Two>, composer: Composer| async move {
            let again = composer.require::<One>().await?;
            Ok::<_, Error>((one.0, ones.len(), two.get().await?.0, again.0))
        },
    ));
    assert_eq!(all.unwrap().unwrap(), (1, 1, 2, 1));
}

#[test]
fn eight_dependencies_in_order() {
    type I = Arc<One>;
    type II = Arc<Two>;
    let all = block_on(context().call(
        |a: I, b: II, c: I, d: II, e: II, f: I, g: I, h: II| async move {
            [a.0, b.0, c.0, d.0, e.0, f.0, g.0, h.0]
        },
    ));
    assert_eq!(all.unwrap(), [1, 2, 1, 2, 2, 1, 1, 2]);
}

#[test]
fn an_optional_dependency() {
    let found = block_on(context().call(
        |one: Option<Arc<One>>, missing: Option<Arc<Missing>>| async move {
            (one.is_some(), missing.is_some())
        },
    ));
    assert_eq!(found.unwrap(), (true, false));
}

#[test]
fn a_missing_dependency_is_named_by_its_position() {
    let called = AtomicUsize::new(0);
    let ctx = context();
    let called = &called;

    let only = block_on(ctx.call(|_: Arc<Missing>| async move {
        called.fetch_add(1, Ordering::SeqCst);
    }));
    let (dependency, reason) = unresolved(only);
    assert_eq!(dependency, "parameter 1 (call::Missing)");
    assert_eq!(reason, "no provider found");

    let third = block_on(
        ctx.call(|_: Arc<One>, _: Arc<Two>, _: Arc<Missing>| async move {
            called.fetch_add(1, Ordering::SeqCst);
        }),
    );
    assert_eq!(unresolved(third).0, "parameter 3 (call::Missing)");
    assert_eq!(called.load(Ordering::SeqCst), 0);
}

#[test]
fn a_failed_provider_fails_the_call() {
    #[provides]
    fn broken() -> Result<Missing, Error> {
        Err(Error::Invalid("broken".into()))
    }

    let ctx = Setup::new().handler::<broken>().build();
    let result = block_on(ctx.call(|_: Arc<Missing>| async {}));
    assert!(matches!(result, Err(Error::Invalid(m)) if m == "broken"));
}

#[test]
fn captured_arguments() {
    let ctx = context();
    let borrowed = String::from("borrowed");
    let moved = String::from("moved");
    let text = &borrowed;
    let result = block_on(ctx.call(|one: Arc<One>| async move {
        // `moved` is given away, so the closure can be called only once.
        (moved, text.len(), one.0)
    }));
    assert_eq!(result.unwrap(), ("moved".to_string(), 8, 1));
    assert_eq!(borrowed, "borrowed");
}

#[test]
fn the_result_of_the_function_is_kept_apart() {
    let result = block_on(context().call(|_: Arc<One>| async { Err::<(), _>("no") }));
    assert_eq!(result.unwrap(), Err("no"));
}

#[test]
fn an_async_function() {
    async fn sum(one: Arc<One>, two: Arc<Two>) -> i32 {
        one.0 + two.0
    }

    assert_eq!(block_on(context().call(sum)).unwrap(), 3);
}

#[test]
fn layers_apply_to_the_arguments() {
    let ctx = context();
    let one = |one: Arc<One>| async move { one.0 };
    assert_eq!(block_on(ctx.with(One(10)).call(one)).unwrap(), 10);
    assert_eq!(block_on(ctx.call(one)).unwrap(), 1);

    let missing = |_: Arc<Missing>| async {};
    assert!(block_on(ctx.with(Missing).call(missing)).is_ok());
    unresolved(block_on(ctx.call(missing)));
}

#[test]
fn from_a_handler() {
    struct Add(i32);

    #[handles]
    async fn add(add: &Add, composer: Composer) -> Result<i32, Error> {
        composer
            .call(|two: Arc<Two>| async move { add.0 + two.0 })
            .await
    }

    let ctx = Setup::new().with(Two(2)).handler::<add>().build();
    let sum: i32 = block_on(ctx.request(&Add(3))).unwrap();
    assert_eq!(sum, 5);
}

/// What the providers of `Slow` and `Quick` did, in order.
#[derive(Default)]
struct Events(Mutex<Vec<&'static str>>);

struct Slow;
struct Quick;

/// Pending a few times before it is ready: the first dependency is polled twice before the
/// second starts.
#[provides]
async fn slow(events: Arc<Events>) -> Slow {
    events.0.lock().unwrap().push("slow start");
    let mut yields = 3;
    std::future::poll_fn(|cx| {
        if yields == 0 {
            return Poll::Ready(());
        }
        yields -= 1;
        cx.waker().wake_by_ref();
        Poll::Pending
    })
    .await;
    events.0.lock().unwrap().push("slow end");
    Slow
}

#[provides]
fn quick(events: Arc<Events>) -> Quick {
    events.0.lock().unwrap().push("quick");
    Quick
}

fn overlapping() -> Context {
    Setup::new()
        .with(Events::default())
        .handler::<slow>()
        .handler::<quick>()
        .build()
}

fn events(ctx: &Context) -> Vec<&'static str> {
    let events = block_on(ctx.require::<Events>()).unwrap();
    let events = events.0.lock().unwrap();
    events.clone()
}

#[test]
fn dependencies_overlap() {
    let ctx = overlapping();
    block_on(ctx.call(|_: Arc<Slow>, _: Arc<Quick>| async {})).unwrap();
    assert_eq!(events(&ctx), ["slow start", "quick", "slow end"]);
}

#[test]
fn a_failure_starts_nothing_after_it() {
    let ctx = overlapping();
    let result = block_on(ctx.call(|_: Arc<Slow>, _: Arc<Missing>, _: Arc<Quick>| async {}));
    assert_eq!(unresolved(result).0, "parameter 2 (call::Missing)");
    // The one already started finishes.
    assert_eq!(events(&ctx), ["slow start", "slow end"]);
}

#[test]
fn the_future_is_send() {
    let ctx = context();
    let sum = std::thread::scope(|scope| {
        let future = ctx.call(
            |one: Arc<One>, two: Option<Arc<Two>>, composer: Composer| async move {
                let again = composer.require::<One>().await?;
                Ok::<_, Error>(one.0 + again.0 + two.map_or(0, |two| two.0))
            },
        );
        scope.spawn(|| block_on(future)).join().unwrap()
    });
    assert_eq!(sum.unwrap().unwrap(), 4);
}
