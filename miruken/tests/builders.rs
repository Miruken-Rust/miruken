//! Per-call builders: layers (Go's `BuildUp`, `With`, `AddHandlers`), call semantics
//! (`semantics.go`), per-call filters and interceptors (`FilterFunc`, `Reentrant`,
//! `UseFilters`, `DisableFilters`, `EnableFilters`) and mutable handler lists
//! (`MutableHandlers`). Ports the `CallSemantics` and `Intercept` cases of
//! `handles_test.go` and the `Skip Pipeline` cases of `filter_test.go`.

#![allow(clippy::disallowed_names)]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use miruken::{
    block_on, handler, Callback, Composer, Context, Error, Filter, FilterSpec, HandleContext,
    HandleResult, Handler, HandlerInstance, HandlerList, Instance, Interceptor, Next, Outcome,
    Proceed, Semantics, Setup,
};

// ---------------------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------------------

#[derive(Debug, PartialEq)]
#[allow(dead_code)]
struct Name(&'static str);

/// Answers `Foo` with its name, so tests can see who handled it.
struct Named(&'static str);

#[handler(no_constructor)]
impl Named {
    #[handles]
    fn foo(&self, foo: &Foo) -> &'static str {
        foo.inc();
        self.0
    }
}

#[derive(Default)]
struct Registered;

#[handler]
impl Registered {
    #[handles]
    fn foo(foo: &Foo) -> &'static str {
        foo.inc();
        "registered"
    }
}

/// Go's `CountByTwoHandler`, for `Foo`, `Bar` and `Baz`.
#[derive(Default)]
struct CountByTwo;

#[handler]
impl CountByTwo {
    #[handles]
    fn foo(foo: &Foo) {
        foo.inc();
        foo.inc();
    }

    #[handles]
    fn bar(bar: &Bar) {
        bar.inc();
        bar.inc();
    }

    #[handles]
    fn baz(baz: &Baz) {
        baz.inc();
        baz.inc();
    }
}

/// Counts `Baz` by two.
#[derive(Default)]
struct BazCounter;

#[handler]
impl BazCounter {
    #[handles]
    fn baz(baz: &Baz) {
        baz.inc();
        baz.inc();
    }
}

/// Handles `Bar` by resolving a `Name` and asking for `Baz`: what a nested call sees.
#[derive(Default)]
struct Nested;

#[handler]
impl Nested {
    #[handles]
    async fn bar(_bar: &Bar, composer: Composer) -> Result<Option<String>, Error> {
        let name = composer.resolve::<Name>().await?;
        let baz = Baz::default();
        composer.command(&baz).await?;
        Ok(name.map(|n| format!("{}:{}", n.0, baz.count())))
    }
}

#[derive(Default)]
struct Greeting;

#[handler]
impl Greeting {
    #[provides]
    fn name(&self) -> Name {
        Name("greeting")
    }
}

/// A single that takes a `Name`.
#[derive(Debug)]
struct Greeter {
    _name: Arc<Name>,
}

#[handler]
impl Greeter {
    #[constructor(single)]
    fn new(name: Arc<Name>) -> Self {
        Greeter { _name: name }
    }
}

// ---------------------------------------------------------------------------------------
// B1: with, with_handler, with_handlers
// ---------------------------------------------------------------------------------------

#[test]
fn with_overrides_a_stored_value_without_leaking_to_the_context() {
    let ctx = Setup::new().build();
    ctx.store(Name("stored"));
    let layered = ctx.with(Name("layer"));
    let name = block_on(layered.resolve::<Name>()).unwrap().unwrap();
    assert_eq!(*name, Name("layer"));
    let name = block_on(ctx.resolve::<Name>()).unwrap().unwrap();
    assert_eq!(*name, Name("stored"));
}

#[test]
fn with_answers_before_registered_providers() {
    let ctx = Setup::new().handler::<Greeting>().build();
    let all = block_on(ctx.with(Name("layer")).resolve_all::<Name>()).unwrap();
    let names: Vec<&str> = all.iter().map(|n| n.0).collect();
    assert_eq!(names, ["layer", "greeting"]);
}

#[test]
fn with_shared_provides_a_trait_object() {
    trait Speaker: Send + Sync {
        fn speak(&self) -> &'static str;
    }
    struct Dog;
    impl Speaker for Dog {
        fn speak(&self) -> &'static str {
            "woof"
        }
    }
    let ctx = Setup::new().build();
    let speaker: Arc<dyn Speaker> = Arc::new(Dog);
    let layered = ctx.with_shared(speaker);
    let speaker = block_on(layered.require::<dyn Speaker>()).unwrap();
    assert_eq!(speaker.speak(), "woof");
}

#[test]
fn with_handler_answers_before_registered_handlers() {
    let ctx = Setup::new().handler::<Registered>().build();
    let foo = Foo::default();
    let who: &str = block_on(ctx.with_handler(Named("layer")).request(&foo)).unwrap();
    assert_eq!(who, "layer");
    let who: &str = block_on(ctx.request(&foo)).unwrap();
    assert_eq!(who, "registered");
}

#[test]
fn a_later_with_handler_comes_before_an_earlier_one() {
    let ctx = Setup::new().build();
    let composer = ctx
        .with_handler(Named("earlier"))
        .with_handler(Named("later"));
    let who: &str = block_on(composer.request(&Foo::default())).unwrap();
    assert_eq!(who, "later");
}

#[test]
fn with_handlers_are_tried_in_order_and_greedy_calls_reach_them_all() {
    let ctx = Setup::new().handler::<Registered>().build();
    let composer = ctx.with_handlers([
        HandlerInstance::new(Named("first")),
        HandlerInstance::from(Named("second")),
    ]);
    let foo = Foo::default();
    let who: &str = block_on(composer.request(&foo)).unwrap();
    assert_eq!(who, "first");
    block_on(composer.command_all(&foo)).unwrap();
    assert_eq!(foo.count(), 1 + 3);
}

#[test]
fn with_handlers_take_hand_written_handlers() {
    struct Echo;
    impl Handler for Echo {
        async fn handle(
            &self,
            cb: &mut Callback<'_>,
            _greedy: bool,
            _composer: &Composer,
        ) -> HandleResult {
            if cb.input::<Foo>().is_some() {
                cb.respond(Instance::new("echo"));
                HandleResult::HANDLED
            } else {
                HandleResult::NOT_HANDLED
            }
        }
    }
    let ctx = Setup::new().handler::<Registered>().build();
    let composer = ctx.with_handlers([HandlerInstance::raw(Echo)]);
    let who: &str = block_on(composer.request(&Foo::default())).unwrap();
    assert_eq!(who, "echo");
}

#[test]
fn a_nested_call_made_by_a_handler_still_sees_the_layers() {
    let ctx = Setup::new().handler::<Nested>().build();
    let composer = ctx.with(Name("layer")).with_handler(BazCounter);
    let answer: String = block_on(composer.request(&Bar::default())).unwrap();
    assert_eq!(answer, "layer:2");
}

#[test]
fn a_single_rejects_a_layer_value_as_captive() {
    let ctx = Setup::new().handler::<Greeter>().build();
    let err = block_on(ctx.with(Name("layer")).resolve::<Greeter>()).unwrap_err();
    assert!(
        matches!(err, Error::Captive { stored: true, .. }),
        "unexpected {err}"
    );
}

#[test]
fn a_single_rejects_a_value_provided_by_a_layer_handler_as_captive() {
    let ctx = Setup::new().handler::<Greeter>().build();
    let err = block_on(ctx.with_handler(Greeting).resolve::<Greeter>()).unwrap_err();
    assert!(
        matches!(err, Error::Captive { stored: true, .. }),
        "unexpected {err}"
    );
}

#[test]
fn setup_with_is_a_root_layer_seen_by_child_contexts() {
    let ctx = Setup::new().with(Name("root")).handler::<Greeter>().build();
    let child = ctx.child();
    let name = block_on(child.require::<Name>()).unwrap();
    assert_eq!(*name, Name("root"));
    // A root layer is still a stored value as far as a single is concerned.
    assert!(block_on(ctx.resolve::<Greeter>()).is_err());
}

#[test]
fn layers_end_with_the_context() {
    let ctx = Setup::new().build();
    let composer = ctx.with(Name("layer"));
    ctx.end();
    let err = block_on(composer.resolve::<Name>()).unwrap_err();
    assert!(
        matches!(err, Error::ContextEnded { .. }),
        "unexpected {err}"
    );
}

// ---------------------------------------------------------------------------------------
// B2: call semantics
// ---------------------------------------------------------------------------------------

/// Go's `CallSemantics/Broadcast`: a `FooHandler` type plus two instances.
fn broadcast_setup() -> miruken::Context {
    Setup::new()
        .handler::<Registered>()
        .instance(Named("one"))
        .instance(Named("two"))
        .build()
}

#[test]
fn broadcast_makes_a_command_greedy() {
    let ctx = broadcast_setup();
    let foo = Foo::default();
    block_on(ctx.command(&foo)).unwrap();
    assert_eq!(foo.count(), 1);
    block_on(ctx.broadcast().command(&foo)).unwrap();
    assert_eq!(foo.count(), 4);
    assert_eq!(ctx.broadcast().semantics(), Semantics::BROADCAST);
}

#[test]
fn broadcast_does_not_reach_nested_calls() {
    #[derive(Default)]
    struct Relay;

    #[handler]
    impl Relay {
        #[handles]
        async fn foo(_foo: &Foo, bar: Arc<BarHolder>, composer: Composer) -> Result<(), Error> {
            composer.command(&bar.0).await
        }
    }

    #[derive(Default)]
    struct BarHolder(Bar);

    let holder = Arc::new(BarHolder::default());
    let ctx = Setup::new()
        .handler::<Relay>()
        .instance(CountByTwo)
        .instance(CountByTwo)
        .build();
    ctx.store_shared(holder.clone());
    block_on(ctx.broadcast().command(&Foo::default())).unwrap();
    // The Foo went to every handler (Relay and both CountByTwo), but the Bar each
    // Relay sent was not broadcast.
    assert_eq!(holder.0.count(), 2);
}

#[test]
fn best_effort_turns_an_unhandled_command_into_ok() {
    let ctx = Setup::new().handler::<CountByTwo>().build();
    let boo = Boo::default();
    assert!(matches!(
        block_on(ctx.command(&boo)),
        Err(Error::NotHandled { .. })
    ));
    block_on(ctx.best_effort().command(&boo)).unwrap();
    // A handled command is unchanged.
    let foo = Foo::default();
    block_on(ctx.best_effort().command(&foo)).unwrap();
    assert_eq!(foo.count(), 2);
}

#[test]
fn best_effort_requests_still_fail_without_a_response() {
    let ctx = Setup::new().build();
    let err = block_on(ctx.best_effort().request::<String>(&Foo::default())).unwrap_err();
    assert!(matches!(err, Error::NoResponse), "unexpected {err}");
}

/// Accepts `Foo` without a value, declines `Bar`, fails `Baz` with the failure it names.
#[derive(Default)]
struct Unanswered;

#[handler]
impl Unanswered {
    #[handles]
    fn foo(foo: &Foo) {
        foo.inc();
    }

    #[handles]
    fn bar(bar: &Bar) -> Option<String> {
        bar.inc();
        None
    }

    #[handles]
    fn baz(_baz: &Baz) -> Result<String, Error> {
        Err(Error::Invalid("no".into()))
    }

    /// Its own request goes unanswered: a failure, not a missing answer to `Bam`.
    #[handles]
    async fn bam(_bam: &Bam, composer: Composer) -> Result<String, Error> {
        composer.request::<String>(&Foo::default()).await
    }
}

#[test]
fn request_optional_returns_the_answer() {
    let ctx = Setup::new().handler::<Registered>().build();
    let foo = Foo::default();
    let answer = block_on(ctx.request_optional::<&'static str>(&foo)).unwrap();
    assert_eq!(answer, Some("registered"));
    assert_eq!(foo.count(), 1);
}

#[test]
fn request_optional_is_none_without_an_answer() {
    let ctx = Setup::new().handler::<Unanswered>().build();
    block_on(async {
        // Nothing handles it.
        let none = ctx.request_optional::<String>(&Boo::default()).await;
        assert_eq!(none.unwrap(), None);
        // Handled without a value.
        let foo = Foo::default();
        assert_eq!(ctx.request_optional::<String>(&foo).await.unwrap(), None);
        assert_eq!(foo.count(), 1);
        // Declined by its only handler.
        let bar = Bar::default();
        assert_eq!(ctx.request_optional::<String>(&bar).await.unwrap(), None);
        assert_eq!(bar.count(), 1);
        // `request` still fails.
        let err = ctx.request::<String>(&Boo::default()).await.unwrap_err();
        assert!(matches!(err, Error::NotHandled { .. }), "unexpected {err}");
        let err = ctx.request::<String>(&foo).await.unwrap_err();
        assert!(matches!(err, Error::NoResponse), "unexpected {err}");
    });
}

#[test]
fn request_optional_keeps_failures() {
    let ctx = Setup::new()
        .handler::<Registered>()
        .handler::<Unanswered>()
        .build();
    block_on(async {
        let failed = ctx.request_optional::<String>(&Baz::default()).await;
        assert!(matches!(failed, Err(Error::Invalid(_))), "{failed:?}");
        // An answer of another type.
        let wrong = ctx.request_optional::<i32>(&Foo::default()).await;
        assert!(
            matches!(wrong, Err(Error::TypeMismatch { .. })),
            "{wrong:?}"
        );
    });
}

#[test]
fn request_optional_keeps_a_handlers_own_missing_response() {
    let ctx = Setup::new().handler::<Unanswered>().build();
    let failed = block_on(ctx.request_optional::<String>(&Bam::default()));
    assert!(matches!(failed, Err(Error::NoResponse)), "{failed:?}");
}

#[test]
fn request_optional_skips_a_handler_whose_own_message_is_unhandled() {
    #[derive(Default)]
    struct Asks;

    #[handler]
    impl Asks {
        #[handles]
        async fn foo(_foo: &Foo, composer: Composer) -> Result<&'static str, Error> {
            // Best effort doesn't reach this call.
            composer.request(&Boo::default()).await
        }
    }

    let alone = Setup::new().handler::<Asks>().build();
    let none = block_on(alone.request_optional::<&'static str>(&Foo::default()));
    assert_eq!(none.unwrap(), None);
    let ctx = Setup::new()
        .handler::<Asks>()
        .handler::<Registered>()
        .build();
    let next = block_on(ctx.request_optional::<&'static str>(&Foo::default()));
    assert_eq!(next.unwrap(), Some("registered"));
}

#[test]
fn best_effort_keeps_other_failures() {
    #[derive(Default)]
    struct Fails;

    #[handler]
    impl Fails {
        #[handles]
        fn foo(_foo: &Foo) -> Result<(), Error> {
            Err(Error::Invalid("no".into()))
        }
    }

    let ctx = Setup::new().handler::<Fails>().build();
    let err = block_on(ctx.best_effort().command(&Foo::default())).unwrap_err();
    assert!(matches!(err, Error::Invalid(_)), "unexpected {err}");
}

#[test]
fn notify_is_broadcast_and_best_effort() {
    let ctx = broadcast_setup();
    let foo = Foo::default();
    block_on(ctx.notify().command(&foo)).unwrap();
    assert_eq!(foo.count(), 3);
    block_on(ctx.notify().command(&Boo::default())).unwrap();
    assert_eq!(ctx.notify().semantics(), Semantics::NOTIFY);
}

#[test]
fn the_most_recently_added_semantics_win() {
    let ctx = broadcast_setup();
    let quiet = ctx
        .notify()
        .call_with(Semantics::NONE.with_broadcast(false));
    assert_eq!(
        quiet.semantics(),
        Semantics::NONE.with_broadcast(false).with_best_effort(true)
    );
    let foo = Foo::default();
    block_on(quiet.command(&foo)).unwrap();
    assert_eq!(foo.count(), 1);
    // Best effort still comes from the earlier layer.
    block_on(quiet.command(&Boo::default())).unwrap();
}

#[test]
fn publish_is_unchanged() {
    let ctx = broadcast_setup();
    let foo = Foo::default();
    block_on(ctx.publish(&foo)).unwrap();
    assert_eq!(foo.count(), 3);
    block_on(ctx.publish(&Boo::default())).unwrap();
    block_on(ctx.publish_message(&miruken::api::Message::new(Boo::default()))).unwrap();
}

// ---------------------------------------------------------------------------------------
// B5: per-call filters, filter options and interceptors
// ---------------------------------------------------------------------------------------

#[derive(Default)]
struct Trace(Mutex<Vec<&'static str>>);

impl Trace {
    fn take(&self) -> Vec<&'static str> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

struct Tracing {
    name: &'static str,
    trace: Arc<Trace>,
    required: bool,
}

impl Filter for Tracing {
    fn required(&self) -> bool {
        self.required
    }

    async fn next(&self, _ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        self.trace.0.lock().unwrap().push(self.name);
        next.pipe().await
    }
}

fn tracing(name: &'static str, trace: &Arc<Trace>, required: bool) -> FilterSpec {
    FilterSpec::instance(Tracing {
        name,
        trace: trace.clone(),
        required,
    })
}

#[test]
fn use_filters_runs_a_filter_once_per_binding() {
    let trace = Arc::new(Trace::default());
    let ctx = Setup::new()
        .instance(Named("one"))
        .instance(Named("two"))
        .build();
    let foo = Foo::default();
    block_on(ctx.command_all(&foo)).unwrap();
    assert!(trace.take().is_empty());
    let filtered = ctx.use_filters([tracing("call", &trace, false)]);
    block_on(filtered.command_all(&foo)).unwrap();
    assert_eq!(trace.take(), ["call", "call"]);
    block_on(filtered.command(&foo)).unwrap();
    assert_eq!(trace.take(), ["call"]);
}

/// A handler whose `Foo` binding runs the global plain and required filters, and whose `Bar`
/// binding skips filters (Go's `FilteringHandler.HandleBee`).
struct Filtering;

#[handler(no_constructor)]
impl Filtering {
    #[handles]
    fn foo(&self, foo: &Foo) {
        foo.inc();
    }

    #[handles]
    #[skip_filters]
    fn bar(&self, bar: &Bar) {
        bar.inc();
    }
}

fn filtering_setup(trace: &Arc<Trace>) -> miruken::Context {
    Setup::new()
        .instance(Filtering)
        .filter_spec(tracing("plain", trace, false))
        .filter_spec(tracing("required", trace, true))
        .build()
}

#[test]
fn bindings_skip_filters_implicitly() {
    let trace = Arc::new(Trace::default());
    let ctx = filtering_setup(&trace);
    block_on(ctx.command(&Foo::default())).unwrap();
    assert_eq!(trace.take(), ["plain", "required"]);
    block_on(ctx.command(&Bar::default())).unwrap();
    assert_eq!(trace.take(), ["required"]);
}

#[test]
fn skip_filters_skips_filters_that_are_not_required() {
    let trace = Arc::new(Trace::default());
    let ctx = filtering_setup(&trace);
    block_on(ctx.skip_filters().command(&Foo::default())).unwrap();
    assert_eq!(trace.take(), ["required"]);
}

#[test]
fn enable_filters_overrides_skip_filters() {
    let trace = Arc::new(Trace::default());
    let ctx = filtering_setup(&trace);
    // Go's "Override": DisableFilters, then EnableFilters.
    block_on(ctx.skip_filters().enable_filters().command(&Foo::default())).unwrap();
    assert_eq!(trace.take(), ["plain", "required"]);
    // EnableFilters also runs the filters of a `skip_filters` binding.
    block_on(ctx.enable_filters().command(&Bar::default())).unwrap();
    assert_eq!(trace.take(), ["plain", "required"]);
}

#[test]
fn skip_filters_also_skips_per_call_filters() {
    let trace = Arc::new(Trace::default());
    let ctx = filtering_setup(&trace);
    let composer = ctx
        .use_filters([tracing("call", &trace, false)])
        .skip_filters();
    block_on(composer.command(&Foo::default())).unwrap();
    assert_eq!(trace.take(), ["required"]);
}

/// Go's `Intercept/Default`: increments a `Foo`, sends a nested `Baz` (which skips
/// the interceptor) and proceeds.
#[derive(Default)]
struct Bumps {
    calls: AtomicUsize,
}

impl Interceptor for Bumps {
    async fn intercept(
        &self,
        cb: &mut Callback<'_>,
        _greedy: bool,
        composer: &Composer,
        proceed: Proceed<'_>,
    ) -> HandleResult {
        // Interceptors see every callback, including the resolutions inference makes:
        // count and nest only for the messages.
        if cb.input::<Baz>().is_some() {
            self.calls.fetch_add(1, Ordering::SeqCst);
        }
        if cb.input::<Foo>().is_some() || cb.input::<Bar>().is_some() {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if let Some(foo) = cb.input::<Foo>() {
                foo.inc();
            }
            let baz = Baz::default();
            assert!(composer.command(&baz).await.is_ok());
            assert_eq!(baz.count(), 2);
        }
        proceed.proceed(cb).await
    }
}

#[test]
fn intercept_sees_every_call_but_not_nested_ones() {
    let ctx = Setup::new().handler::<CountByTwo>().build();
    let bumps = Arc::new(Bumps::default());
    let composer = ctx.intercept(SharedInterceptor(bumps.clone()));
    let foo = Foo::default();
    block_on(composer.command(&foo)).unwrap();
    assert_eq!(foo.count(), 3);
    let bar = Bar::default();
    block_on(composer.command(&bar)).unwrap();
    assert_eq!(bar.count(), 2);
    // Foo and Bar; the nested Baz calls skipped it.
    assert_eq!(bumps.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn reentrant_interceptors_see_nested_calls_too() {
    let ctx = Setup::new().handler::<CountByTwo>().build();
    let bumps = Arc::new(Bumps::default());
    let composer = ctx.reentrant(SharedInterceptor(bumps.clone()));
    let foo = Foo::default();
    block_on(composer.command(&foo)).unwrap();
    assert_eq!(foo.count(), 3);
    // Foo, and the nested Baz.
    assert_eq!(bumps.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn an_interceptor_can_short_circuit() {
    struct Swallow;
    impl Interceptor for Swallow {
        async fn intercept(
            &self,
            _cb: &mut Callback<'_>,
            _greedy: bool,
            _composer: &Composer,
            _proceed: Proceed<'_>,
        ) -> HandleResult {
            HandleResult::HANDLED
        }
    }
    let ctx = Setup::new().handler::<CountByTwo>().build();
    let foo = Foo::default();
    block_on(ctx.intercept(Swallow).command(&foo)).unwrap();
    assert_eq!(foo.count(), 0);
}

#[test]
fn an_interceptor_added_by_a_handler_runs() {
    #[derive(Default)]
    struct Adds;

    #[handler]
    impl Adds {
        #[handles]
        async fn bar(_bar: &Bar, composer: Composer, bumps: Arc<Bumps>) -> Result<(), Error> {
            let foo = Foo::default();
            composer
                .intercept(SharedInterceptor(bumps))
                .command(&foo)
                .await?;
            assert_eq!(foo.count(), 3);
            Ok(())
        }
    }

    let bumps = Arc::new(Bumps::default());
    let ctx = Setup::new()
        .handler::<Adds>()
        .handler::<CountByTwo>()
        .build();
    ctx.store_shared(bumps.clone());
    block_on(ctx.command(&Bar::default())).unwrap();
    assert_eq!(bumps.calls.load(Ordering::SeqCst), 1);
}

/// Shares an interceptor so tests can read its state afterwards.
struct SharedInterceptor<I>(Arc<I>);

impl<I: Interceptor> Interceptor for SharedInterceptor<I> {
    async fn intercept(
        &self,
        cb: &mut Callback<'_>,
        greedy: bool,
        composer: &Composer,
        proceed: Proceed<'_>,
    ) -> HandleResult {
        self.0.intercept(cb, greedy, composer, proceed).await
    }
}

// ---------------------------------------------------------------------------------------
// B6: mutable handler lists
// ---------------------------------------------------------------------------------------

#[test]
fn a_handler_list_changes_are_seen_by_the_next_call() {
    let ctx = Setup::new().handler::<Registered>().build();
    let list = HandlerList::new();
    let composer = ctx.with_handler_list(list.clone());
    let foo = Foo::default();
    let who = |c: &Composer| -> &'static str { block_on(c.request(&foo)).unwrap() };

    assert_eq!(who(&composer), "registered");
    list.append(Named("appended"));
    assert_eq!(who(&composer), "appended");
    list.insert(0, Named("inserted"));
    assert_eq!(who(&composer), "inserted");
    assert_eq!(list.len(), 2);
    assert!(list.remove::<Named>());
    assert!(!list.remove::<Named>());
    assert_eq!(who(&composer), "registered");
    list.append(Named("again"));
    list.reset([HandlerInstance::new(Named("reset"))]);
    assert_eq!(who(&composer), "reset");
    list.clear();
    assert!(list.is_empty());
    assert_eq!(who(&composer), "registered");
}

#[test]
fn context_handlers_can_be_inserted_and_removed() {
    let ctx = Setup::new().handler::<Registered>().build();
    let child = ctx.child();
    let foo = Foo::default();
    ctx.add_handler(Named("added"));
    ctx.insert_handler(0, Named("first"));
    let who: &str = block_on(child.request(&foo)).unwrap();
    assert_eq!(who, "first");
    // The registered handlers are in the list too.
    assert_eq!(ctx.handlers().len(), 3);
    assert!(ctx.remove_handler::<Named>());
    // Removing them from the parent hides them from the child too.
    let who: &str = block_on(child.request(&foo)).unwrap();
    assert_eq!(who, "registered");
    // The context's list is shared.
    ctx.handlers().insert(0, Named("via list"));
    let who: &str = block_on(child.request(&foo)).unwrap();
    assert_eq!(who, "via list");
}

/// The registered handlers are the first of a root context's list (Go's `context.New`), so
/// indexes count them.
#[test]
fn handlers_are_inserted_around_the_registered_ones() {
    let ctx = Setup::new().handler::<Registered>().build();
    let all = |ctx: &Context| -> Vec<&'static str> {
        block_on(ctx.request_all(&Foo::default())).unwrap()
    };
    let registry_at = || {
        let handlers = ctx.handlers().handlers();
        handlers.iter().position(HandlerInstance::is_registry)
    };
    assert_eq!(registry_at(), Some(0));
    ctx.add_handler(Named("added"));
    ctx.insert_handler(1, Named("second"));
    assert_eq!(all(&ctx), ["registered", "second", "added"]);
    ctx.insert_handler(0, Named("first"));
    assert_eq!(registry_at(), Some(1));
    assert_eq!(all(&ctx), ["first", "registered", "second", "added"]);
    ctx.insert_handler(1, Named("before"));
    ctx.insert_handler(99, Named("last"));
    let order = ["first", "before", "registered", "second", "added", "last"];
    assert_eq!(all(&ctx), order);
    assert_eq!(all(&ctx.child()), order);

    // A child's list has no entry for them.
    let child = ctx.child();
    assert!(child.handlers().is_empty());
    child.add_handler(Named("child"));
    child.insert_handler(0, Named("child first"));
    assert_eq!(all(&child)[..3], ["child first", "child", "first"]);
}

#[test]
fn the_registered_handlers_stay_in_the_list() {
    let ctx = Setup::new().handler::<Registered>().build();
    let all = |ctx: &Context| -> Vec<&'static str> {
        block_on(ctx.request_all(&Foo::default())).unwrap()
    };
    ctx.insert_handler(0, Named("first"));
    ctx.handlers().reset([HandlerInstance::new(Named("reset"))]);
    assert_eq!(all(&ctx), ["registered", "reset"]);
    // `reset` can place them.
    let mut handlers = ctx.handlers().handlers();
    handlers.reverse();
    ctx.handlers().reset(handlers.clone());
    assert_eq!(all(&ctx), ["reset", "registered"]);
    // They answer nothing from another list.
    let child = ctx.child();
    child.handlers().reset(handlers);
    assert_eq!(all(&child), ["reset", "reset", "registered"]);
    ctx.handlers().clear();
    assert_eq!(ctx.handlers().len(), 1);
    assert_eq!(all(&ctx), ["registered"]);
}
