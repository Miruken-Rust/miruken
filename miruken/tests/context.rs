//! Context state, end reasons, unwinding, children and root (port of Go's
//! `context/test/context_test.go`), and context observers.

#![allow(clippy::disallowed_names)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use miruken::{
    block_on, handler, handles, provides, Context, ContextObserver, ContextState, EndReason, Error,
    Setup, TraversingAxis,
};

fn new_context() -> Context {
    Setup::new().build()
}

#[test]
fn initially_active() {
    let ctx = new_context();
    assert_eq!(ctx.state(), ContextState::Active);
    assert!(ctx.end_reason().is_none());
    assert!(!ctx.is_ended());
}

/// Answers with the context it was handled in.
struct WhoAmI;

#[handles]
fn who_am_i(_: &WhoAmI, ctx: Context) -> Context {
    ctx
}

/// Go's GetSelf: the context a callback is handled in is injected as `Context`.
#[test]
fn get_self() {
    let ctx = Setup::new().handler::<who_am_i>().build();
    let child = ctx.child();
    assert_eq!(block_on(ctx.request::<Context>(&WhoAmI)).unwrap(), ctx);
    let injected = block_on(child.request::<Context>(&WhoAmI)).unwrap();
    assert_eq!(injected, child);
    assert_ne!(injected, ctx);
}

#[test]
fn root_no_parent() {
    assert!(new_context().parent().is_none());
}

#[test]
fn get_root_context() {
    let ctx = new_context();
    let child = ctx.child();
    let grand_child = child.child();
    assert_eq!(ctx.root(), ctx);
    assert_eq!(child.root(), ctx);
    assert_eq!(grand_child.root(), ctx);
}

#[test]
fn get_parent_context() {
    let ctx = new_context();
    let child = ctx.child();
    assert_eq!(child.parent(), Some(ctx));
}

#[test]
fn no_children_by_default() {
    let ctx = new_context();
    assert!(ctx.children().is_empty());
    assert!(!ctx.has_children());
}

#[test]
fn children_available() {
    let ctx = new_context();
    let child1 = ctx.child();
    let child2 = ctx.child();
    assert!(ctx.has_children());
    assert_eq!(ctx.children(), vec![child1, child2]);
}

#[test]
fn dropped_and_ended_children_are_not_listed() {
    let ctx = new_context();
    let child1 = ctx.child();
    let child2 = ctx.child();
    drop(ctx.child());
    assert_eq!(ctx.children(), vec![child1.clone(), child2.clone()]);
    child1.end();
    assert_eq!(ctx.children(), vec![child2.clone()]);
    child2.end();
    assert!(!ctx.has_children());
}

// --- handlers and stored values ------------------------------------------------------

#[derive(Default)]
struct Foo(AtomicUsize);

#[derive(Default)]
struct Service;

#[handler]
impl Service {
    #[handles]
    fn count(&self, foo: &Foo) {
        foo.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn handlers() {
    let ctx = new_context();
    ctx.add_handler(Service);
    let foo = Foo::default();
    block_on(ctx.command(&foo)).unwrap();
    assert_eq!(foo.0.load(Ordering::SeqCst), 1);
}

struct Data;

#[test]
fn store() {
    let ctx = new_context();
    let data = Arc::new(Data);
    ctx.store_shared(data.clone());
    let resolved = block_on(ctx.resolve::<Data>()).unwrap().unwrap();
    assert!(Arc::ptr_eq(&resolved, &data));
}

// --- ending --------------------------------------------------------------------------

#[test]
fn end() {
    let ctx = new_context();
    ctx.end();
    assert_eq!(ctx.state(), ContextState::Ended);
    assert_eq!(ctx.end_reason(), Some(EndReason::Ended));
    assert!(matches!(
        block_on(ctx.resolve::<Data>()),
        Err(Error::ContextEnded { .. })
    ));
}

#[test]
fn end_child() {
    let ctx = new_context();
    let child = ctx.child();
    ctx.end();
    assert_eq!(child.state(), ContextState::Ended);
    assert_eq!(child.end_reason(), Some(EndReason::Unwound));
}

#[test]
fn end_when_disposed() {
    let ctx = new_context();
    ctx.end_with(EndReason::Disposed);
    assert_eq!(ctx.state(), ContextState::Ended);
    assert_eq!(ctx.end_reason(), Some(EndReason::Disposed));
}

#[test]
fn end_twice_keeps_the_first_reason() {
    let ctx = new_context();
    ctx.end_with(EndReason::Disposed);
    ctx.end();
    assert_eq!(ctx.end_reason(), Some(EndReason::Disposed));
}

#[test]
fn custom_end_reason() {
    struct Timeout(u32);
    let ctx = new_context();
    let reason = EndReason::custom(Timeout(30));
    ctx.end_with(reason.clone());
    let ended = ctx.end_reason().unwrap();
    assert_eq!(ended, reason);
    assert_ne!(ended, EndReason::custom(Timeout(30)));
    assert_eq!(ended.downcast_ref::<Timeout>().map(|t| t.0), Some(30));
    assert!(ended.downcast_ref::<u32>().is_none());
    assert_eq!(format!("{ended:?}"), "Custom(..)");
}

#[test]
fn child_of_ended_context_starts_ended() {
    let ctx = new_context();
    ctx.end();
    let child = ctx.child();
    assert_eq!(child.state(), ContextState::Ended);
    assert_eq!(child.end_reason(), Some(EndReason::AlreadyEnded));
    assert!(!ctx.has_children());
}

/// Counts its drops.
struct Probe(Arc<AtomicUsize>);

impl Drop for Probe {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[test]
fn end_releases_after_ending_children() {
    let dropped = Arc::new(AtomicUsize::new(0));
    let ctx = new_context();
    let child = ctx.child();
    child.store(Probe(dropped.clone()));
    ctx.store(Probe(dropped.clone()));
    ctx.end();
    assert_eq!(dropped.load(Ordering::SeqCst), 2);
    assert!(child.is_ended());
}

// --- unwinding -----------------------------------------------------------------------

#[test]
fn unwind() {
    let ctx = new_context();
    let child1 = ctx.child();
    let child2 = ctx.child();
    let unwound = ctx.unwind();
    assert_eq!(unwound, ctx);
    assert_eq!(ctx.state(), ContextState::Active);
    assert_eq!(child1.state(), ContextState::Ended);
    assert_eq!(child2.state(), ContextState::Ended);
    assert_eq!(child1.end_reason(), Some(EndReason::Unwound));
    assert!(!ctx.has_children());
    // The unwound context still handles callbacks and creates children.
    ctx.store(Data);
    assert!(block_on(ctx.resolve::<Data>()).unwrap().is_some());
    assert_eq!(ctx.child().state(), ContextState::Active);
}

#[test]
fn unwind_root() {
    let ctx = new_context();
    let child1 = ctx.child();
    let child2 = ctx.child();
    let grand_child = child1.child();
    let root = child2.unwind_to_root();
    assert_eq!(root, ctx);
    assert_eq!(ctx.state(), ContextState::Active);
    assert_eq!(child1.state(), ContextState::Ended);
    assert_eq!(child2.state(), ContextState::Ended);
    assert_eq!(grand_child.state(), ContextState::Ended);
}

// --- observers -----------------------------------------------------------------------

/// Go's test ContextObserver: records each event, its context and reason.
#[derive(Default)]
struct Recorder {
    ending: Mutex<Option<(Context, EndReason)>>,
    ended: Mutex<Option<(Context, EndReason)>>,
    child_ending: Mutex<Option<(Context, EndReason)>>,
    child_ended: Mutex<Option<(Context, EndReason)>>,
}

impl ContextObserver for Recorder {
    fn ending(&self, ctx: &Context, reason: &EndReason) {
        *self.ending.lock().unwrap() = Some((ctx.clone(), reason.clone()));
    }

    fn ended(&self, ctx: &Context, reason: &EndReason) {
        *self.ended.lock().unwrap() = Some((ctx.clone(), reason.clone()));
    }

    fn child_ending(&self, child: &Context, reason: &EndReason) {
        *self.child_ending.lock().unwrap() = Some((child.clone(), reason.clone()));
    }

    fn child_ended(&self, child: &Context, reason: &EndReason) {
        *self.child_ended.lock().unwrap() = Some((child.clone(), reason.clone()));
    }
}

fn seen(event: &Mutex<Option<(Context, EndReason)>>) -> Option<(Context, EndReason)> {
    event.lock().unwrap().clone()
}

#[test]
fn observe_state_ending() {
    let reason = EndReason::custom("ending");
    let observer = Arc::new(Recorder::default());
    let ctx = new_context();
    ctx.observe_shared(observer.clone()).detach();
    ctx.end_with(reason.clone());
    assert_eq!(seen(&observer.ending), Some((ctx, reason)));
}

#[test]
fn observe_state_ended() {
    let reason = EndReason::custom("ended");
    let observer = Arc::new(Recorder::default());
    let ctx = new_context();
    ctx.observe_shared(observer.clone()).detach();
    ctx.end_with(reason.clone());
    assert_eq!(seen(&observer.ended), Some((ctx, reason)));
}

#[test]
fn observe_child_context_ending() {
    let reason = EndReason::custom("childEnding");
    let observer = Arc::new(Recorder::default());
    let ctx = new_context();
    let _subscription = ctx.observe_shared(observer.clone());
    let child = ctx.child();
    child.end_with(reason.clone());
    assert!(seen(&observer.ending).is_none());
    assert_eq!(seen(&observer.child_ending), Some((child, reason)));
}

#[test]
fn observe_child_context_ended() {
    let reason = EndReason::custom("childEnded");
    let observer = Arc::new(Recorder::default());
    let ctx = new_context();
    let _subscription = ctx.observe_shared(observer.clone());
    let child = ctx.child();
    child.end_with(reason.clone());
    assert!(seen(&observer.ended).is_none());
    assert_eq!(seen(&observer.child_ended), Some((child, reason)));
}

type Log = Arc<Mutex<Vec<String>>>;

fn logger(log: &Log, what: &'static str) -> impl Fn(&Context, &EndReason) + Send + Sync {
    let log = log.clone();
    move |ctx, reason| {
        log.lock()
            .unwrap()
            .push(format!("{what} {:?} {reason:?}", ctx.state()));
    }
}

#[test]
fn observers_are_told_in_order() {
    let log = Log::default();
    let ctx = new_context();
    let child = ctx.child();
    let grand_child = child.child();
    let _subs = [
        ctx.on_child_ending(logger(&log, "root child_ending")),
        ctx.on_child_ended(logger(&log, "root child_ended")),
        child.on_ending(logger(&log, "child ending")),
        child.on_ended(logger(&log, "child ended")),
        child.on_child_ending(logger(&log, "child child_ending")),
        child.on_child_ended(logger(&log, "child child_ended")),
        grand_child.on_ending(logger(&log, "grand ending")),
        grand_child.on_ended(logger(&log, "grand ended")),
    ];
    child.end();
    assert_eq!(
        *log.lock().unwrap(),
        [
            "root child_ending Ending Ended",
            "child ending Ending Ended",
            "child child_ending Ending Unwound",
            "grand ending Ending Unwound",
            "child child_ended Ended Unwound",
            "grand ended Ended Unwound",
            "root child_ended Ended Ended",
            "child ended Ended Ended",
        ]
    );
}

#[test]
fn dropping_the_subscription_unsubscribes() {
    let log = Log::default();
    let ctx = new_context();
    let kept = ctx.on_ended(logger(&log, "kept"));
    drop(ctx.on_ended(logger(&log, "dropped")));
    ctx.on_ending(logger(&log, "unsubscribed")).unsubscribe();
    ctx.end();
    assert_eq!(*log.lock().unwrap(), ["kept Ended Ended"]);
    drop(kept); // after the end: nothing left to remove
}

#[test]
fn observing_an_ended_context_reports_already_ended() {
    let observer = Arc::new(Recorder::default());
    let ctx = new_context();
    ctx.end();
    let subscription = ctx.observe_shared(observer.clone());
    assert_eq!(
        seen(&observer.ended),
        Some((ctx.clone(), EndReason::AlreadyEnded))
    );
    assert!(seen(&observer.ending).is_none());
    assert_eq!(
        format!("{subscription:?}"),
        "Subscription { active: false }"
    );
}

#[test]
fn observing_an_ending_context_reports_already_ended_then_ended() {
    let log = Log::default();
    let ctx = new_context();
    let log2 = log.clone();
    ctx.on_ending(move |ctx, _| {
        ctx.on_ending(logger(&log2, "late ending")).detach();
        ctx.on_ended(logger(&log2, "late ended")).detach();
    })
    .detach();
    ctx.end();
    assert_eq!(
        *log.lock().unwrap(),
        ["late ending Ending AlreadyEnded", "late ended Ended Ended"]
    );
}

#[test]
fn ending_from_an_observer_does_nothing() {
    let log = Log::default();
    let ctx = new_context();
    ctx.on_ending(|ctx, _| ctx.end_with(EndReason::Disposed))
        .detach();
    ctx.on_ended(logger(&log, "ended")).detach();
    ctx.end();
    assert_eq!(ctx.end_reason(), Some(EndReason::Ended));
    assert_eq!(*log.lock().unwrap(), ["ended Ended Ended"]);
}

#[test]
fn observers_are_released_when_the_context_ends() {
    let dropped = Arc::new(AtomicUsize::new(0));
    let ctx = new_context();
    let probe = Probe(dropped.clone());
    // The observer holds its own context: a cycle that ending breaks.
    let me = ctx.clone();
    ctx.on_ended(move |_, _| {
        let _ = (&probe, &me);
    })
    .detach();
    assert_eq!(dropped.load(Ordering::SeqCst), 0);
    ctx.end();
    assert_eq!(dropped.load(Ordering::SeqCst), 1);
}

#[test]
fn an_ending_context_still_handles_callbacks() {
    let handled = Arc::new(AtomicUsize::new(0));
    let ctx = Setup::new().handler::<Service>().build();
    let counted = handled.clone();
    ctx.on_ending(move |ctx, _| {
        if block_on(ctx.command(&Foo::default())).is_ok() {
            counted.fetch_add(1, Ordering::SeqCst);
        }
    })
    .detach();
    ctx.end();
    assert_eq!(handled.load(Ordering::SeqCst), 1);
}

// --- dispatch order ---------------------------------------------------------------------

struct Roll;

/// Answers with its name, and provides a `Badge` with it.
struct Named(&'static str);

#[derive(Debug, PartialEq)]
struct Badge(&'static str);

#[handler(no_constructor)]
impl Named {
    #[handles]
    fn roll(&self, _: &Roll) -> &'static str {
        self.0
    }

    #[provides]
    fn badge(&self) -> Badge {
        Badge(self.0)
    }
}

#[handles]
fn registered(_: &Roll) -> &'static str {
    "type"
}

#[provides]
fn registered_badge() -> Badge {
    Badge("type")
}

fn registered_types() -> Setup {
    Setup::new()
        .handler::<registered>()
        .handler::<registered_badge>()
}

fn roll(ctx: &Context) -> Vec<&'static str> {
    block_on(ctx.request_all(&Roll)).unwrap()
}

fn badge(ctx: &Context) -> &'static str {
    block_on(ctx.require::<Badge>()).unwrap().0
}

fn badges(ctx: &Context) -> Vec<&'static str> {
    let badges = block_on(ctx.resolve_all::<Badge>()).unwrap();
    badges.iter().map(|b| b.0).collect()
}

/// Go's `Handlers(..)` come before its `Specs(..)`.
#[test]
fn instances_come_before_types() {
    let types_first = registered_types().instance(Named("instance")).build();
    let instance_first = Setup::new()
        .instance(Named("instance"))
        .handler::<registered>()
        .handler::<registered_badge>()
        .build();
    for ctx in [types_first, instance_first] {
        assert_eq!(roll(&ctx), ["instance", "type"]);
        assert_eq!(block_on(ctx.request::<&str>(&Roll)).unwrap(), "instance");
        assert_eq!(badges(&ctx), ["instance", "type"]);
        assert_eq!(badge(&ctx), "instance");
    }
}

#[test]
fn registered_handlers_are_the_first_of_the_root() {
    let root = registered_types().build();
    root.add_handler(Named("root"));
    assert_eq!(roll(&root), ["type", "root"]);
    assert_eq!(block_on(root.request::<&str>(&Roll)).unwrap(), "type");

    let child = root.child();
    child.add_handler(Named("child"));
    let grandchild = child.child();
    grandchild.add_handler(Named("grandchild"));
    assert_eq!(roll(&child), ["child", "type", "root"]);
    assert_eq!(roll(&grandchild), ["grandchild", "child", "type", "root"]);
    assert_eq!(block_on(child.request::<&str>(&Roll)).unwrap(), "child");
}

#[test]
fn registered_providers_come_before_values_of_the_root() {
    let root = registered_types().build();
    root.store(Badge("stored"));
    root.add_handler(Named("added"));
    assert_eq!(badge(&root), "type");
    assert_eq!(badges(&root), ["type", "stored", "added"]);
    // Inserting at 0 is how to override them.
    root.insert_handler(0, Named("inserted"));
    assert_eq!(badge(&root), "inserted");
    assert_eq!(badges(&root), ["inserted", "type", "stored", "added"]);

    // Nothing registered provides it.
    let root = new_context();
    root.store(Badge("stored"));
    assert_eq!(badge(&root), "stored");
    assert_eq!(badge(&root.child()), "stored");
}

#[test]
fn values_of_a_child_come_before_registered_providers() {
    let root = registered_types().build();
    root.store(Badge("root"));
    let child = root.child();
    assert_eq!(badge(&child), "type");
    child.store(Badge("child"));
    assert_eq!(badge(&child), "child");
    // Each context's own, nearest first: a child's handler before its parent's value.
    let grandchild = child.child();
    grandchild.add_handler(Named("grandchild"));
    assert_eq!(badge(&grandchild), "grandchild");
    assert_eq!(badges(&grandchild), ["grandchild", "child", "type", "root"]);
}

#[test]
fn along_another_axis_registered_handlers_come_last_once() {
    let root = registered_types().build();
    root.add_handler(Named("root"));
    root.insert_handler(0, Named("first"));
    let child = root.child();
    child.add_handler(Named("child"));
    let axis = root.axis(TraversingAxis::SelfOrChild);
    let all: Vec<&str> = block_on(axis.request_all(&Roll)).unwrap();
    assert_eq!(all, ["first", "root", "child", "type"]);
}
