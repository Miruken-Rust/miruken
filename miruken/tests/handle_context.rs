//! Task D1: handler methods taking a `&HandleContext` parameter (Go's
//! `ctx miruken.HandleContext`).

use std::sync::{Arc, Mutex};

use miruken::{
    block_on, handler, BindingKind, Composer, HandleContext, Handles, Instance, Key, Provides,
    Setup,
};

struct Notice;

/// Records what each handler saw.
#[derive(Default)]
struct Seen(Mutex<Vec<String>>);

impl Seen {
    fn push(&self, s: String) {
        self.0.lock().unwrap().push(s);
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

#[derive(Default)]
struct First;

#[handler]
impl First {
    #[handles]
    fn notice(_n: &Notice, ctx: &HandleContext<'_>, seen: Arc<Seen>) {
        assert!(ctx.policy().is::<Handles>());
        assert_eq!(ctx.key(), &Key::of::<Notice>());
        assert!(ctx.callback().input::<Notice>().is_some());
        seen.push(format!(
            "{} {} greedy={}",
            ctx.handler().rsplit("::").next().unwrap(),
            ctx.binding().name(),
            ctx.greedy()
        ));
    }
}

#[derive(Default)]
struct Second;

#[handler]
impl Second {
    // The context may come before other dependencies, and the method may be async.
    #[handles]
    async fn notice(&self, _n: &Notice, ctx: &HandleContext<'_>, composer: Composer) {
        let seen = composer.require::<Seen>().await.unwrap();
        // `ctx.composer()` reaches the same handlers as the `Composer` parameter.
        assert!(ctx.composer().resolve::<Seen>().await.unwrap().is_some());
        seen.push(format!("Second greedy={}", ctx.greedy()));
    }
}

fn setup() -> (miruken::Context, Arc<Seen>) {
    let seen = Arc::new(Seen::default());
    let ctx = Setup::new().handler::<First>().handler::<Second>().build();
    ctx.store_shared(seen.clone());
    (ctx, seen)
}

#[test]
fn handler_reads_greedy_under_command() {
    block_on(async {
        let (ctx, seen) = setup();
        ctx.command(&Notice).await.unwrap();
        assert_eq!(seen.take(), ["First notice greedy=false"]);
    })
}

#[test]
fn handler_reads_greedy_under_command_all() {
    block_on(async {
        let (ctx, seen) = setup();
        ctx.command_all(&Notice).await.unwrap();
        assert_eq!(
            seen.take(),
            ["First notice greedy=true", "Second greedy=true"]
        );
    })
}

#[test]
fn handler_reads_greedy_under_broadcast() {
    block_on(async {
        let (ctx, seen) = setup();
        ctx.broadcast().command(&Notice).await.unwrap();
        assert_eq!(
            seen.take(),
            ["First notice greedy=true", "Second greedy=true"]
        );
    })
}

// --- providers --------------------------------------------------------------

#[derive(Debug, PartialEq)]
struct Label(String);

#[derive(Default)]
struct Labels;

#[handler]
impl Labels {
    /// A provider reading the requested key.
    #[provides(key = "label")]
    fn named(ctx: &HandleContext<'_>) -> Label {
        assert!(ctx.policy().is::<Provides>());
        Label(format!("for {}", ctx.key()))
    }

    #[provides]
    fn typed(ctx: &HandleContext<'_>) -> Label {
        Label(format!("for {}", ctx.key()))
    }
}

#[test]
fn provider_reads_the_requested_key() {
    block_on(async {
        let ctx = Setup::new().handler::<Labels>().build();
        let label = ctx.resolve_key::<Label>("label").await.unwrap().unwrap();
        assert_eq!(*label, Label("for \"label\"".into()));
        let label = ctx.resolve::<Label>().await.unwrap().unwrap();
        assert_eq!(*label, Label(format!("for {}", Key::of::<Label>())));
    })
}

#[derive(Debug)]
struct Widget(String);

#[derive(Debug)]
struct Gadget(String);

#[derive(Default)]
struct Factory;

#[handler]
impl Factory {
    /// An open provider reading its binding and the requested key.
    #[provides(any)]
    fn anything(key: &Key, ctx: &HandleContext<'_>) -> Option<Instance> {
        assert!(ctx.binding().is_open());
        assert_eq!(ctx.binding().binding_kind(), BindingKind::Method);
        assert_eq!(ctx.key(), key);
        let made = format!("{} by {}", ctx.binding().name(), ctx.binding().key());
        if *key == Key::of::<Widget>() {
            Some(Instance::new(Widget(made)))
        } else if *key == Key::of::<Gadget>() {
            Some(Instance::new(Gadget(made)))
        } else {
            None
        }
    }
}

#[test]
fn open_provider_reads_its_binding() {
    block_on(async {
        let ctx = Setup::new().handler::<Factory>().build();
        let widget = ctx.resolve::<Widget>().await.unwrap().unwrap();
        assert_eq!(widget.0, format!("anything by {}", Key::Any));
        let gadget = ctx.resolve::<Gadget>().await.unwrap().unwrap();
        assert_eq!(gadget.0, format!("anything by {}", Key::Any));
    })
}

// --- constructors and free functions ----------------------------------------

struct Built {
    kind: BindingKind,
}

#[handler]
impl Built {
    #[constructor]
    fn new(ctx: &HandleContext<'_>) -> Self {
        Built {
            kind: ctx.binding().binding_kind(),
        }
    }
}

#[test]
fn constructor_reads_its_binding() {
    block_on(async {
        let ctx = Setup::new().handler::<Built>().build();
        let built = ctx.resolve::<Built>().await.unwrap().unwrap();
        assert_eq!(built.kind, BindingKind::Constructor);
    })
}

struct Echo(&'static str);

#[miruken::handles]
fn echo(echo: &Echo, ctx: &miruken::HandleContext) -> String {
    format!("{} via {}", echo.0, ctx.binding().name())
}

#[test]
fn free_function_takes_the_context() {
    block_on(async {
        let ctx = Setup::new().handler::<echo>().build();
        let reply: String = ctx.request(&Echo("hi")).await.unwrap();
        assert_eq!(reply, "hi via echo");
    })
}
