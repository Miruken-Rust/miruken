//! Custom lifestyles (Go's `LifestyleProvider`) and scoping to an inactive context
//! (Go's `ErrScopeInactiveContext`).

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};

use miruken::{
    block_on, handler, provides, Context, Create, Error, HandleContext, Key, Lifestyle,
    LifestyleProvider, Outcome, Setup,
};

// --- lifestyles -------------------------------------------------------------------------

/// One instance per thread.
#[derive(Default)]
struct PerThread(Mutex<HashMap<ThreadId, Outcome>>);

impl LifestyleProvider for PerThread {
    async fn get(&self, _ctx: &HandleContext<'_>, create: Create<'_>) -> Result<Outcome, Error> {
        let id = thread::current().id();
        if let Some(outcome) = self.0.lock().unwrap().get(&id) {
            return Ok(outcome.clone());
        }
        let outcome = create.create().await?;
        if outcome.is_handled() {
            self.0.lock().unwrap().insert(id, outcome.clone());
        }
        Ok(outcome)
    }
}

/// One instance per requested key.
#[derive(Default)]
struct PerKey {
    cache: Mutex<HashMap<Key, Outcome>>,
}

impl LifestyleProvider for PerKey {
    async fn get(&self, ctx: &HandleContext<'_>, create: Create<'_>) -> Result<Outcome, Error> {
        assert_eq!(ctx.binding().binding_lifestyle(), Lifestyle::Custom);
        assert!(["name", "any"].contains(&ctx.binding().name()));
        if let Some(outcome) = self.cache.lock().unwrap().get(ctx.key()) {
            return Ok(outcome.clone());
        }
        let outcome = create.create().await?;
        if outcome.is_handled() {
            self.cache
                .lock()
                .unwrap()
                .insert(ctx.key().clone(), outcome.clone());
        }
        Ok(outcome)
    }
}

/// Never creates anything: the binding doesn't answer.
#[derive(Default)]
struct Never;

impl LifestyleProvider for Never {
    async fn get(&self, _ctx: &HandleContext<'_>, _create: Create<'_>) -> Result<Outcome, Error> {
        Ok(Outcome::NotHandled)
    }
}

// --- handlers ---------------------------------------------------------------------------

static BUFFERS: AtomicUsize = AtomicUsize::new(0);

/// `#[handler(lifestyle = ..)]`: the constructor binding.
struct Buffer(usize);

impl Default for Buffer {
    fn default() -> Self {
        Buffer(BUFFERS.fetch_add(1, Ordering::SeqCst))
    }
}

#[handler(lifestyle = PerThread)]
impl Buffer {}

/// `#[constructor(lifestyle = ..)]`.
struct Session(usize);

static SESSIONS: AtomicUsize = AtomicUsize::new(0);

#[handler]
impl Session {
    #[constructor(lifestyle = PerThread)]
    fn new() -> Self {
        Session(SESSIONS.fetch_add(1, Ordering::SeqCst))
    }
}

/// `#[provides(lifestyle = ..)]` on methods, including an open provider.
struct Name(String);
struct Port(u16);

#[derive(Default)]
struct Names(AtomicUsize);

#[handler]
impl Names {
    #[provides(lifestyle = PerKey)]
    fn name(&self) -> Name {
        Name(format!("name{}", self.0.fetch_add(1, Ordering::SeqCst)))
    }

    #[provides(any, lifestyle = PerKey)]
    fn any(&self, key: &Key) -> Option<miruken::Instance> {
        (key == &Key::of::<Port>()).then(|| {
            miruken::Instance::new(Port(8000 + self.0.fetch_add(1, Ordering::SeqCst) as u16))
        })
    }
}

/// A free function with a custom lifestyle.
struct Token(usize);

static TOKENS: AtomicUsize = AtomicUsize::new(0);

#[provides(lifestyle = PerThread)]
fn token() -> Token {
    Token(TOKENS.fetch_add(1, Ordering::SeqCst))
}

/// A lifestyle that never creates.
#[derive(Default)]
struct Ghost;

#[handler(lifestyle = Never)]
impl Ghost {}

/// Fails to construct on its first attempt.
struct Flaky(usize);

static FLAKY: AtomicUsize = AtomicUsize::new(0);

#[handler]
impl Flaky {
    #[constructor(lifestyle = PerThread)]
    fn new() -> Result<Self, Error> {
        match FLAKY.fetch_add(1, Ordering::SeqCst) {
            0 => Err(Error::failed(std::io::Error::other("first try"))),
            n => Ok(Flaky(n)),
        }
    }
}

// --- tests ------------------------------------------------------------------------------

#[test]
fn a_custom_lifestyle_decides_reuse() {
    let ctx = Setup::new()
        .handler::<Buffer>()
        .handler::<Session>()
        .handler::<token>()
        .build();
    let a = block_on(ctx.require::<Buffer>()).unwrap();
    let b = block_on(ctx.require::<Buffer>()).unwrap();
    assert!(Arc::ptr_eq(&a, &b));
    let s1 = block_on(ctx.require::<Session>()).unwrap();
    let t1 = block_on(ctx.require::<Token>()).unwrap();

    let other = ctx.clone();
    let (c, s2, t2) = thread::spawn(move || {
        (
            block_on(other.require::<Buffer>()).unwrap(),
            block_on(other.require::<Session>()).unwrap(),
            block_on(other.require::<Token>()).unwrap(),
        )
    })
    .join()
    .unwrap();
    assert!(!Arc::ptr_eq(&a, &c));
    assert_ne!(a.0, c.0);
    assert_ne!(s1.0, s2.0);
    assert_ne!(t1.0, t2.0);

    // Back on this thread: the first ones again, also from a child context.
    let child = ctx.child();
    assert!(Arc::ptr_eq(
        &a,
        &block_on(child.require::<Buffer>()).unwrap()
    ));
    assert!(Arc::ptr_eq(
        &s1,
        &block_on(child.require::<Session>()).unwrap()
    ));
    assert!(Arc::ptr_eq(
        &t1,
        &block_on(child.require::<Token>()).unwrap()
    ));
}

#[test]
fn a_custom_lifestyle_sees_the_binding_and_key() {
    let names = Arc::new(Names::default());
    let ctx = Setup::new().shared(names).build();
    let n1 = block_on(ctx.require::<Name>()).unwrap();
    let n2 = block_on(ctx.require::<Name>()).unwrap();
    assert!(Arc::ptr_eq(&n1, &n2));
    assert_eq!(n1.0, "name0");
    let p1 = block_on(ctx.require::<Port>()).unwrap();
    let p2 = block_on(ctx.require::<Port>()).unwrap();
    assert!(Arc::ptr_eq(&p1, &p2));
    assert_eq!(p1.0, 8001);
}

#[test]
fn a_lifestyle_that_does_not_create_leaves_it_unhandled() {
    let ctx = Setup::new().handler::<Ghost>().build();
    assert!(block_on(ctx.resolve::<Ghost>()).unwrap().is_none());
}

#[test]
fn a_failed_creation_is_not_reused() {
    let ctx = Setup::new().handler::<Flaky>().build();
    let err = block_on(ctx.resolve::<Flaky>()).map(|_| ()).unwrap_err();
    assert!(err.to_string().contains("first try"), "{err}");
    let flaky = block_on(ctx.require::<Flaky>()).unwrap();
    assert_eq!(flaky.0, 1);
    assert!(Arc::ptr_eq(
        &flaky,
        &block_on(ctx.require::<Flaky>()).unwrap()
    ));
}

#[test]
fn a_custom_lifestyle_is_not_captive() {
    // Captive checks treat a custom lifestyle as transient: a single may hold one.
    struct Holder(#[allow(dead_code)] Arc<Buffer>);

    #[handler(single)]
    impl Holder {
        #[constructor]
        fn new(buffer: Arc<Buffer>) -> Self {
            Holder(buffer)
        }
    }

    let ctx = Setup::new().handler::<Buffer>().handler::<Holder>().build();
    assert!(block_on(ctx.resolve::<Holder>()).unwrap().is_some());
}

#[test]
fn bindings_report_a_custom_lifestyle() {
    use miruken::Describe;
    let descriptor = Buffer::describe();
    let ctor = &descriptor.bindings()[0];
    assert_eq!(ctor.binding_lifestyle(), Lifestyle::Custom);
    assert!(format!("{ctor:?}").contains("PerThread"));
}

// --- scoping to an inactive context -----------------------------------------------------

#[derive(Default)]
struct Work;

#[handler(scoped)]
impl Work {}

#[derive(Default)]
struct Shared;

#[handler(rooted)]
impl Shared {}

#[derive(Default)]
struct Plain;

#[handler]
impl Plain {}

type Seen = Arc<Mutex<Vec<Result<(), Error>>>>;

fn record<T: Send + Sync + 'static>(seen: &Seen, ctx: &Context) {
    let result = block_on(ctx.require::<T>()).map(|_| ());
    seen.lock().unwrap().push(result);
}

fn setup() -> Setup {
    Setup::new()
        .handler::<Work>()
        .handler::<Shared>()
        .handler::<Plain>()
}

#[test]
fn scoped_resolution_in_an_ending_context_fails() {
    let root = setup().build();
    let seen: Seen = Arc::default();
    let s = seen.clone();
    let _sub = root.on_ending(move |ctx, _| {
        record::<Work>(&s, ctx);
        record::<Shared>(&s, ctx);
        record::<Plain>(&s, ctx);
    });
    root.end();
    let seen = seen.lock().unwrap();
    assert!(
        matches!(&seen[0], Err(Error::ScopeInactive { dependency }) if dependency.ends_with("Work")),
        "{:?}",
        seen[0]
    );
    assert!(
        matches!(&seen[1], Err(Error::ScopeInactive { dependency }) if dependency.ends_with("Shared")),
        "{:?}",
        seen[1]
    );
    // An ending context still handles everything else.
    assert!(seen[2].is_ok(), "{:?}", seen[2]);
    assert!(seen[0]
        .as_ref()
        .unwrap_err()
        .to_string()
        .contains("inactive context"));
}

#[test]
fn a_cached_scoped_instance_is_inactive_too() {
    // As in Go, the context's state is checked before its cache.
    let root = setup().build();
    let child = root.child();
    block_on(child.require::<Work>()).unwrap();
    let seen: Seen = Arc::default();
    let s = seen.clone();
    let _sub = child.on_ending(move |ctx, _| record::<Work>(&s, ctx));
    child.end();
    assert!(matches!(
        seen.lock().unwrap()[0],
        Err(Error::ScopeInactive { .. })
    ));
}

#[test]
fn rooted_resolution_from_a_child_while_the_root_ends_fails() {
    let root = setup().build();
    let child = root.child();
    let seen: Seen = Arc::default();
    let s = seen.clone();
    // The child ends while the root is ending: the child's own scoped instances
    // and the root's rooted ones are both out of reach.
    let _sub = child.on_ending(move |ctx, _| {
        record::<Shared>(&s, ctx);
        record::<Work>(&s, ctx);
    });
    root.end();
    let seen = seen.lock().unwrap();
    assert!(
        matches!(seen[0], Err(Error::ScopeInactive { .. })),
        "{:?}",
        seen[0]
    );
    assert!(
        matches!(seen[1], Err(Error::ScopeInactive { .. })),
        "{:?}",
        seen[1]
    );
}

#[test]
fn an_ended_context_rejects_every_callback_first() {
    let root = setup().build();
    root.end();
    assert!(matches!(
        block_on(root.resolve::<Work>()),
        Err(Error::ContextEnded { .. })
    ));
}
