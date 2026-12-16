//! Ports of miruken-go `test/filter_test.go`. Its "Skip Pipeline" cases are in
//! `builders.rs`, "Single" Error and Panic in `results.rs`.

#![allow(clippy::disallowed_names)]

mod common;

use std::any::Any;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use common::*;
use miruken::filter::stage;
use miruken::{
    block_on, handler, Composer, Effect, Effects, Error, Filter, FilterOptions, FilterSet,
    FilterSpec, HandleContext, Next, Options, Outcome, Setup,
};

/// Records which filters ran, in order.
#[derive(Default)]
struct Trace(Mutex<Vec<&'static str>>);

impl Trace {
    fn push(&self, s: &'static str) {
        self.0.lock().unwrap().push(s);
    }
    fn take(&self) -> Vec<&'static str> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

#[derive(Default)]
struct TraceProvider(Arc<Trace>);

#[handler]
impl TraceProvider {
    #[provides]
    fn trace(&self) -> Arc<Trace> {
        self.0.clone()
    }
}

/// Go's `LogFilter` received `logging Logging` through its `Log` method; here the
/// filter gets its dependencies through constructor injection.
struct LogFilter {
    trace: Arc<Trace>,
}

#[handler]
impl LogFilter {
    #[constructor]
    fn new(trace: Arc<Trace>) -> Self {
        LogFilter { trace }
    }
}

impl Filter for LogFilter {
    fn order(&self) -> i32 {
        1
    }
    async fn next(&self, _ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        self.trace.push("log");
        next.pipe().await
    }
}

#[derive(Default)]
struct ExceptionFilter {
    trace: Arc<Trace>,
}

#[handler]
impl ExceptionFilter {
    #[constructor]
    fn new(trace: Arc<Trace>) -> Self {
        ExceptionFilter { trace }
    }
}

impl Filter for ExceptionFilter {
    fn order(&self) -> i32 {
        2
    }
    async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        self.trace.push("exception");
        let out = next.pipe().await?;
        if ctx.callback().input::<Boo>().is_some() {
            return Err(Error::Invalid("system shutdown".into()));
        }
        Ok(out)
    }
}

/// Aborts when the counter exceeds 99 (Go's `AbortFilter`).
#[derive(Default)]
struct AbortFilter;

#[handler]
impl AbortFilter {}

impl Filter for AbortFilter {
    fn order(&self) -> i32 {
        0
    }
    async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        match ctx.callback().input::<Bar>() {
            Some(bar) if bar.count() > 99 => next.abort(),
            _ => next.pipe().await,
        }
    }
}

#[derive(Default)]
struct FilteringHandler;

#[handler]
impl FilteringHandler {
    /// Go:
    /// ```go
    /// _ *struct{ handles.It; LogFilter; ExceptionFilter `filter:"required"`; AbortFilter }
    /// ```
    #[handles]
    #[filter(LogFilter)]
    #[filter(ExceptionFilter, required)]
    #[filter(AbortFilter)]
    fn handle_bar(bar: &Bar, trace: Arc<Trace>) {
        trace.push("handler");
        bar.inc();
    }

    /// `#[skip_filters]` drops every filter not marked `required`.
    #[handles]
    #[skip_filters]
    #[filter(LogFilter)]
    #[filter(ExceptionFilter, required)]
    fn handle_boo(boo: &Boo, trace: Arc<Trace>) {
        trace.push("handler");
        boo.inc();
    }

    /// `order = N` overrides `Filter::order`.
    #[handles]
    #[filter(LogFilter, order = 10)]
    #[filter(ExceptionFilter)]
    fn handle_baz(_baz: &Baz, trace: Arc<Trace>) {
        trace.push("handler");
    }
}

fn filter_ctx(trace: Arc<Trace>) -> miruken::Context {
    Setup::new()
        .handler::<FilteringHandler>()
        .handler::<LogFilter>()
        .handler::<ExceptionFilter>()
        .handler::<AbortFilter>()
        .instance(TraceProvider(trace))
        .build()
}

#[test]
fn runs_filters_in_order() {
    block_on(async {
        let trace = Arc::new(Trace::default());
        let ctx = filter_ctx(trace.clone());
        let bar = Bar::default();
        ctx.command(&bar).await.unwrap();
        assert_eq!(bar.count(), 1);
        assert_eq!(trace.take(), ["log", "exception", "handler"]);
    })
}

#[test]
fn filters_can_abort() {
    block_on(async {
        let trace = Arc::new(Trace::default());
        let ctx = filter_ctx(trace.clone());
        let bar = Bar(Counted::new(100));
        assert!(matches!(
            ctx.command(&bar).await,
            Err(Error::NotHandled { .. })
        ));
        assert_eq!(bar.count(), 100);
        assert!(trace.take().is_empty());
    })
}

#[test]
fn skip_filters_keeps_required_ones() {
    block_on(async {
        let trace = Arc::new(Trace::default());
        let ctx = filter_ctx(trace.clone());
        let err = ctx.command(&Boo::default()).await.unwrap_err();
        assert_eq!(err.to_string(), "system shutdown");
        assert_eq!(trace.take(), ["exception", "handler"]);
    })
}

#[test]
fn explicit_order_overrides_filter_order() {
    block_on(async {
        let trace = Arc::new(Trace::default());
        let ctx = filter_ctx(trace.clone());
        ctx.command(&Baz::default()).await.unwrap();
        assert_eq!(trace.take(), ["exception", "log", "handler"]);
    })
}

#[test]
fn unresolvable_filter_means_not_handled() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<FilteringHandler>()
            .instance(TraceProvider::default())
            .build();
        assert!(matches!(
            ctx.command(&Baz::default()).await,
            Err(Error::NotHandled { .. })
        ));
    })
}

// --- handler-level and global filters --------------------------------------

#[derive(Default)]
struct Audited;

#[handler(filter(LogFilter))]
impl Audited {
    #[handles]
    fn handle_foo(_foo: &Foo, trace: Arc<Trace>) {
        trace.push("handler");
    }
}

#[test]
fn handler_and_global_filters() {
    block_on(async {
        let trace = Arc::new(Trace::default());
        let ctx = Setup::new()
            .handler::<Audited>()
            .handler::<LogFilter>()
            .handler::<ExceptionFilter>()
            .filter::<ExceptionFilter>()
            .instance(TraceProvider(trace.clone()))
            .build();
        ctx.command(&Foo::default()).await.unwrap();
        assert_eq!(trace.take(), ["log", "exception", "handler"]);
    })
}

// --- Go's "Create Pipeline" and "Abort Pipeline": a handler that is a filter too ---

type Config = HashMap<&'static str, &'static str>;

/// Go's `NullFilter`: runs last.
struct NullFilter {
    trace: Arc<Trace>,
}

#[handler]
impl NullFilter {
    #[constructor]
    fn new(trace: Arc<Trace>) -> Self {
        NullFilter { trace }
    }
}

impl Filter for NullFilter {
    fn order(&self) -> i32 {
        i32::MAX
    }
    async fn next(&self, _ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        self.trace.push("null");
        next.pipe().await
    }
}

/// Go's `FilteringHandler`: also a filter around its own bindings, which passes a value on
/// to them (`next.Pipe(map[string]any{"foo": "bar"})`).
struct PipelineHandler {
    trace: Arc<Trace>,
}

#[handler(filter(PipelineHandler, order = 10))]
impl PipelineHandler {
    #[constructor]
    fn new(trace: Arc<Trace>) -> Self {
        PipelineHandler { trace }
    }

    #[handles]
    #[filter(NullFilter)]
    #[filter(LogFilter)]
    #[filter(ExceptionFilter, required)]
    #[filter(AbortFilter)]
    fn handle_bar(&self, bar: &Bar, config: Arc<Config>) {
        assert_eq!(config["foo"], "bar");
        self.trace.push("bar");
        bar.inc();
    }

    #[handles]
    fn handle_stuff(&self, _any: &(dyn Any + Send + Sync)) {
        self.trace.push("stuff");
    }
}

impl Filter for PipelineHandler {
    async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        if let Some(bar) = ctx.callback().input::<Bar>() {
            self.trace.push("self");
            bar.inc();
        }
        next.pipe_with(ctx.composer().with(Config::from([("foo", "bar")])))
            .await
    }
}

fn pipeline_ctx(trace: &Arc<Trace>) -> miruken::Context {
    Setup::new()
        .handler::<PipelineHandler>()
        .handler::<NullFilter>()
        .handler::<LogFilter>()
        .handler::<ExceptionFilter>()
        .handler::<AbortFilter>()
        .instance(TraceProvider(trace.clone()))
        .build()
}

#[test]
fn create_pipeline() {
    let trace = Arc::new(Trace::default());
    let ctx = pipeline_ctx(&trace);
    let bar = Bar::default();
    block_on(ctx.command(&bar)).unwrap();
    assert_eq!(bar.count(), 2);
    assert_eq!(trace.take(), ["log", "exception", "self", "null", "bar"]);
}

#[test]
fn an_aborted_pipeline_goes_on_to_the_next_binding() {
    let trace = Arc::new(Trace::default());
    let ctx = pipeline_ctx(&trace);
    let bar = Bar(Counted::new(100));
    block_on(ctx.command(&bar)).unwrap();
    assert_eq!(bar.count(), 101);
    assert_eq!(trace.take(), ["self", "stuff"]);
}

/// Go's `FilterOptions/Merges`.
#[test]
fn filter_options_merge() {
    let spec = FilterSpec::instance(Refuse);
    let mut options = FilterOptions::skip(true);
    options.providers = vec![spec.clone()];

    let mut unset = FilterOptions::default();
    unset.merge(&options);
    assert_eq!(unset.skip_filters, Some(true));
    assert_eq!(unset.providers.len(), 1);

    let mut set = FilterOptions::skip(false);
    set.providers = vec![spec];
    set.merge(&options);
    assert_eq!(set.skip_filters, Some(false));
    assert_eq!(set.providers.len(), 2);
}

// --- Go's "Compound": filters that apply to every message or to one type ------------

type Data = HashMap<&'static str, String>;

/// Go's `SpecialFilteringHandler.Load` and `LoadFoo`, as one filter: each step passes
/// `data` on, the second only for a `Foo`.
#[derive(Default)]
struct LoadFilter;

#[handler]
impl LoadFilter {}

impl Filter for LoadFilter {
    async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        let mut data = Data::from([("foo", "bar".to_string())]);
        if let Some(foo) = ctx.callback().input::<Foo>() {
            data.insert("callback", format!("{foo:p}"));
        }
        next.pipe_with(ctx.composer().with(data)).await
    }
}

#[derive(Default)]
struct SpecialFilteringHandler;

#[handler(filter(LoadFilter))]
impl SpecialFilteringHandler {
    #[handles]
    fn foo(foo: &Foo, data: Arc<Data>) -> Data {
        foo.inc();
        let mut data = (*data).clone();
        data.insert("more", "stuff".into());
        data
    }

    #[handles]
    fn bam(bam: &Bam, data: Arc<Data>) -> Data {
        bam.inc();
        let mut data = (*data).clone();
        data.insert("hello", "world".into());
        data
    }
}

#[test]
fn compound_filters() {
    let ctx = Setup::new()
        .handler::<SpecialFilteringHandler>()
        .handler::<LoadFilter>()
        .build();

    let foo = Foo::default();
    let data: Data = block_on(ctx.request(&foo)).unwrap();
    assert_eq!(foo.count(), 1);
    assert_eq!(data["foo"], "bar");
    assert_eq!(data["more"], "stuff");
    assert_eq!(data["callback"], format!("{:p}", &foo));

    let bam = Bam::default();
    let data: Data = block_on(ctx.request(&bam)).unwrap();
    assert_eq!(bam.count(), 1);
    assert_eq!(data["foo"], "bar");
    assert_eq!(data["hello"], "world");
    assert!(!data.contains_key("callback"));
}

// --- `Next` helpers ------------------------------------------------------------------

/// A value the filters below replace and observe.
struct Tag(&'static str);

/// Replaces the composer's [`Tag`].
struct Label(&'static str);

impl Filter for Label {
    async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        next.pipe_with(ctx.composer().with(Tag(self.0))).await
    }
}

/// Records the composer's [`Tag`].
struct Observe(Arc<Trace>);

impl Filter for Observe {
    async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        self.0.push(ctx.composer().require::<Tag>().await?.0);
        let out = next.pipe().await;
        self.0.push(ctx.composer().require::<Tag>().await?.0);
        out
    }
}

struct ObserveEffect(Arc<Trace>);

impl Effect for ObserveEffect {
    async fn apply(&self, ctx: &HandleContext<'_>) -> Result<(), Error> {
        self.0.push(ctx.composer().require::<Tag>().await?.0);
        Ok(())
    }
}

#[derive(Default)]
struct Labelled;

#[handler]
impl Labelled {
    #[handles]
    async fn foo(_foo: &Foo, tag: Arc<Tag>, composer: Composer) -> String {
        format!("{} {}", tag.0, composer.require::<Tag>().await.unwrap().0)
    }

    #[handles]
    fn bar(_bar: &Bar, trace: Arc<Trace>) -> Effects<()> {
        Effects::new(()).effect(ObserveEffect(trace))
    }
}

#[test]
fn pipe_with_replaces_the_composer_for_the_rest_of_the_pipeline() {
    let trace = Arc::new(Trace::default());
    let ctx = Setup::new()
        .handler::<Labelled>()
        .instance(TraceProvider(trace.clone()))
        .filter_spec(FilterSpec::instance(Observe(trace.clone())).order(1))
        .filter_spec(FilterSpec::instance(Label("inner")).order(2))
        .filter_spec(FilterSpec::instance(Observe(trace.clone())).order(3))
        .build();
    let outer = ctx.with(Tag("outer"));
    let reply: String = block_on(outer.request(&Foo::default())).unwrap();
    assert_eq!(reply, "inner inner");
    // The outer filter and the caller keep their own composer.
    assert_eq!(trace.take(), ["outer", "inner", "inner", "outer"]);
    let tag = block_on(outer.require::<Tag>()).unwrap();
    assert_eq!(tag.0, "outer");

    // Effects see the new composer too.
    block_on(outer.command(&Bar::default())).unwrap();
    assert_eq!(trace.take(), ["outer", "inner", "inner", "inner", "outer"]);
}

#[derive(Debug)]
struct Refuse;

impl Filter for Refuse {
    async fn next(&self, _ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        next.fail(Error::Invalid("refused".into()))
    }
}

#[test]
fn filters_can_fail() {
    let trace = Arc::new(Trace::default());
    let ctx = filter_ctx(trace.clone()).use_filters([FilterSpec::instance(Refuse).order(-1)]);
    let err = block_on(ctx.command(&Bar::default())).unwrap_err();
    assert_eq!(err.to_string(), "refused");
    assert!(trace.take().is_empty());
}

// --- stages ----------------------------------------------------------------------------

#[test]
fn built_in_filters_use_the_stages() {
    // Go's constants.
    assert_eq!(
        [
            stage::FILTER,
            stage::LOGGING,
            stage::AUTHORIZATION,
            stage::VALIDATION
        ],
        [0, 10, 30, 50]
    );
    assert_eq!(miruken::validates::FILTER_ORDER, stage::VALIDATION);
    #[cfg(feature = "logs")]
    assert_eq!(miruken::logs::FILTER_ORDER, stage::LOGGING);
    #[cfg(feature = "security")]
    assert_eq!(miruken::security::FILTER_ORDER, stage::AUTHORIZATION);
    assert_eq!(
        miruken::api::Routes::scheme("x").order(),
        stage::LOGGING - 1
    );
}

// --- filters a handler changes at runtime (Go's `FilteredScope`) -------------------------

/// Pushes a name onto the trace.
struct Step(&'static str, Arc<Trace>);

impl Filter for Step {
    async fn next(&self, _ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        self.1.push(self.0);
        next.pipe().await
    }
}

fn step(name: &'static str, trace: &Arc<Trace>) -> FilterSpec {
    FilterSpec::instance(Step(name, trace.clone()))
}

/// Adds the filter it holds to the handler's own set.
struct Enlist(FilterSpec);

struct Scoped {
    trace: Arc<Trace>,
    filters: FilterSet,
}

#[handler(no_constructor, filters_from = filters)]
impl Scoped {
    #[handles]
    fn foo(&self, _foo: &Foo) {
        self.trace.push("foo");
    }

    #[handles]
    #[skip_filters]
    fn bar(&self, _bar: &Bar) {
        self.trace.push("bar");
    }

    #[handles]
    fn enlist(&self, enlist: &Enlist) -> bool {
        self.filters.add(enlist.0.clone())
    }

    #[provides]
    fn name(&self) -> String {
        self.trace.push("provides");
        "scoped".into()
    }
}

fn scoped(trace: &Arc<Trace>) -> (miruken::Context, FilterSet) {
    let filters = FilterSet::new();
    let ctx = Setup::new()
        .handler::<LogFilter>()
        .instance(TraceProvider(trace.clone()))
        .instance(Scoped {
            trace: trace.clone(),
            filters: filters.clone(),
        })
        .build();
    (ctx, filters)
}

#[test]
fn a_handler_adds_and_removes_filters_at_runtime() {
    block_on(async {
        let trace = Arc::new(Trace::default());
        let (ctx, filters) = scoped(&trace);
        let foo = Foo::default();

        ctx.command(&foo).await.unwrap();
        assert_eq!(trace.take(), ["foo"]);

        // An instance, and a type resolved through the composer, sorted by order.
        let late = step("late", &trace);
        assert!(filters.add(late.clone()));
        assert!(filters.add(FilterSpec::of::<LogFilter>()));
        ctx.command(&foo).await.unwrap();
        assert_eq!(trace.take(), ["log", "late", "foo"]);

        assert!(filters.remove(&late));
        assert!(!filters.remove(&late));
        ctx.command(&foo).await.unwrap();
        assert_eq!(trace.take(), ["log", "foo"]);

        filters.clear();
        ctx.command(&foo).await.unwrap();
        assert_eq!(trace.take(), ["foo"]);
    })
}

#[test]
fn a_filter_added_during_a_call_runs_from_the_next_one() {
    block_on(async {
        let trace = Arc::new(Trace::default());
        let (ctx, _) = scoped(&trace);
        let enlist = Enlist(step("enlisted", &trace));
        assert!(ctx.request::<bool>(&enlist).await.unwrap());
        assert!(trace.take().is_empty());
        // Already in the set.
        assert!(!ctx.request::<bool>(&enlist).await.unwrap());
        assert_eq!(trace.take(), ["enlisted"]);
    })
}

#[test]
fn runtime_filters_follow_the_rules_of_handler_filters() {
    block_on(async {
        let trace = Arc::new(Trace::default());
        let (ctx, filters) = scoped(&trace);
        filters.add(step("plain", &trace));
        filters.add(step("required", &trace).required());

        ctx.command(&Bar::default()).await.unwrap();
        assert_eq!(trace.take(), ["required", "bar"]);
        ctx.skip_filters().command(&Foo::default()).await.unwrap();
        assert_eq!(trace.take(), ["required", "foo"]);
        // Never for `Provides`.
        ctx.require::<String>().await.unwrap();
        assert_eq!(trace.take(), ["provides"]);
    })
}

#[test]
fn filter_sets_hold_each_filter_once() {
    let a = FilterSpec::instance(Refuse);
    let set: FilterSet = [
        a.clone(),
        a.clone().order(3),
        FilterSpec::instance(Refuse),
        FilterSpec::of::<LogFilter>(),
        FilterSpec::of::<LogFilter>().required(),
        FilterSpec::of::<AbortFilter>(),
    ]
    .into_iter()
    .collect();
    assert_eq!(set.specs().len(), 4);
    assert!(set.remove(&FilterSpec::of::<LogFilter>()));
    assert!(set.remove(&a));
    assert_eq!(set.specs().len(), 2);
}

/// A `single` handler, registered by type, with a tuple field.
#[derive(Default)]
struct Gate(FilterSet);

#[handler(single, filters_from = 0)]
impl Gate {
    #[handles]
    fn foo(&self, foo: &Foo) {
        foo.inc();
    }
}

#[test]
fn filters_of_a_single_handler_registered_by_type() {
    block_on(async {
        let ctx = Setup::new().handler::<Gate>().build();
        let foo = Foo::default();
        ctx.command(&foo).await.unwrap();
        ctx.require::<Gate>()
            .await
            .unwrap()
            .0
            .add(FilterSpec::instance(Refuse));
        let err = ctx.command(&foo).await.unwrap_err();
        assert_eq!(err.to_string(), "refused");
        assert_eq!(foo.count(), 1);
    })
}

/// Go's "Single" Implicit and Infer: a `single` handler behind a filter.
#[test]
fn a_single_handler_with_filters() {
    #[derive(Default)]
    struct Once(Counted);

    #[handler(single)]
    impl Once {
        #[handles]
        #[filter(LogFilter)]
        fn bar(&self, bar: &Bar) {
            self.0.inc();
            bar.inc();
        }
    }

    block_on(async {
        let trace = Arc::new(Trace::default());
        let ctx = Setup::new()
            .handler::<Once>()
            .handler::<LogFilter>()
            .instance(TraceProvider(trace.clone()))
            .build();
        let once = ctx.require::<Once>().await.unwrap();
        assert!(Arc::ptr_eq(&once, &ctx.require::<Once>().await.unwrap()));
        let bar = Bar(Counted::new(10));
        ctx.command(&bar).await.unwrap();
        ctx.command(&bar).await.unwrap();
        assert_eq!((bar.count(), once.0.count()), (12, 2));
        assert_eq!(trace.take(), ["log", "log"]);
    })
}
