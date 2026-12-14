//! Context state, end reasons, unwinding, children and root (port of Go's
//! `context/test/context_test.go`).

#![allow(clippy::disallowed_names)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use miruken::{block_on, handler, handles, Context, ContextState, EndReason, Error, Setup};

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
