//! The `logs` feature: `tracing` spans and events around handled callbacks. Ports
//! miruken-go `logs/test/log_test.go` (CtorDependency, MethodDependency,
//! MethodDependencyAsync, Suppressed).
//!
//! Not applicable: "Build" and "verbosity" resolve the root logger from the context. The
//! `tracing` subscriber is global; `Logger::named` makes a logger without a context.
#![cfg(feature = "logs")]

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex};

use miruken::logs::{self, Logger};
use miruken::{block_on, handler, handles, Error, Setup};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::filter::LevelFilter;
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::Registry;

type Fields = BTreeMap<String, String>;

/// One recorded event: its level, message, own fields and enclosing spans
/// (innermost first, each with its fields).
#[derive(Debug, Clone)]
struct Record {
    level: Level,
    target: &'static str,
    message: String,
    fields: Fields,
    spans: Vec<(&'static str, Fields)>,
}

impl Record {
    fn span(&self, name: &str) -> Option<&Fields> {
        self.spans
            .iter()
            .find(|(span, _)| *span == name)
            .map(|(_, fields)| fields)
    }
}

#[derive(Default)]
struct Collect(Fields);

impl Visit for Collect {
    fn record_debug(&mut self, field: &Field, value: &dyn fmt::Debug) {
        self.0.insert(field.name().into(), format!("{value:?}"));
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        self.0.insert(field.name().into(), value.into());
    }
}

#[derive(Clone, Default)]
struct Recorder(Arc<Mutex<Vec<Record>>>);

struct SpanFields(Fields);

impl<S> Layer<S> for Recorder
where
    S: Subscriber + for<'a> LookupSpan<'a>,
{
    fn on_new_span(&self, attrs: &Attributes<'_>, id: &Id, ctx: Context<'_, S>) {
        let mut fields = Collect::default();
        attrs.record(&mut fields);
        if let Some(span) = ctx.span(id) {
            span.extensions_mut().insert(SpanFields(fields.0));
        }
    }

    fn on_event(&self, event: &Event<'_>, ctx: Context<'_, S>) {
        let mut fields = Collect::default();
        event.record(&mut fields);
        let message = fields.0.remove("message").unwrap_or_default();
        let spans = ctx
            .event_scope(event)
            .map(|scope| {
                scope
                    .map(|span| {
                        let fields = span
                            .extensions()
                            .get::<SpanFields>()
                            .map(|f| f.0.clone())
                            .unwrap_or_default();
                        (span.name(), fields)
                    })
                    .collect()
            })
            .unwrap_or_default();
        self.0.lock().unwrap().push(Record {
            level: *event.metadata().level(),
            target: event.metadata().target(),
            message,
            fields: fields.0,
            spans,
        });
    }
}

/// Runs `f` with a recording subscriber and returns what it recorded.
fn record<R>(f: impl FnOnce() -> R) -> (R, Vec<Record>) {
    record_at(LevelFilter::TRACE, f)
}

/// Like [`record`], with a subscriber that drops what is more verbose than `level`.
fn record_at<R>(level: LevelFilter, f: impl FnOnce() -> R) -> (R, Vec<Record>) {
    let recorder = Recorder::default();
    let subscriber = Registry::default().with(level).with(recorder.clone());
    let result = tracing::subscriber::with_default(subscriber, f);
    let records = recorder.0.lock().unwrap().clone();
    (result, records)
}

fn find<'a>(records: &'a [Record], message: &str) -> &'a Record {
    records
        .iter()
        .find(|r| r.message == message)
        .unwrap_or_else(|| panic!("no {message:?} event in {records:#?}"))
}

struct Ship(&'static str);
struct Sink;
struct Inside;

#[derive(Debug)]
struct Config(&'static str);

#[derive(Default)]
struct Shipping;

#[handler]
impl Shipping {
    #[handles]
    fn ship(cmd: &Ship) -> String {
        format!("shipped {}", cmd.0)
    }

    #[handles]
    fn sink(_cmd: &Sink) -> Result<(), Error> {
        Err(Error::failed("the ship sank"))
    }

    #[handles]
    fn inside(_cmd: &Inside) {
        tracing::info!(answer = 42, "inside");
    }

    #[provides]
    fn config() -> Config {
        Config("dock")
    }
}

fn setup() -> miruken::Context {
    Setup::new()
        .handler::<Shipping>()
        .install(logs::Feature::new())
        .build()
}

/// Every test runs under a subscriber. `tracing` caches whether a callsite is
/// enabled the first time it is hit: a test hitting the span's callsite with no
/// subscriber, in parallel with one that sets its own, can cache it as disabled
/// and leave the other test's events outside the span.
#[test]
fn smoke_handles_with_feature_installed() {
    let ctx = setup();
    let (reply, _) = record(|| block_on(ctx.request::<String>(&Ship("crate"))));
    let reply = reply.unwrap();
    assert_eq!(reply, "shipped crate");
}

#[test]
fn success_records_handling_and_completed_in_span() {
    let ctx = setup();
    let (reply, records) = record(|| block_on(ctx.request::<String>(&Ship("crate"))));
    assert_eq!(reply.unwrap(), "shipped crate");

    let handling = find(&records, "handling");
    assert_eq!(handling.level, Level::DEBUG);
    let span = handling.span(logs::SPAN_NAME).expect("handling in span");
    assert!(span["handler"].ends_with("Shipping"), "{span:?}");
    assert!(span["callback"].contains("Ship"), "{span:?}");

    let completed = find(&records, "completed");
    assert_eq!(completed.level, Level::INFO);
    assert!(completed.fields.contains_key("duration_us"));
    assert!(completed.span(logs::SPAN_NAME).is_some());
    assert!(records.iter().all(|r| r.message != "failed"));
}

#[test]
fn failure_records_failed_with_error() {
    let ctx = setup();
    let (result, records) = record(|| block_on(ctx.command(&Sink)));
    assert!(matches!(result, Err(Error::Failed(_))));

    let failed = find(&records, "failed");
    assert_eq!(failed.level, Level::ERROR);
    assert!(
        failed.fields["error"].contains("the ship sank"),
        "{failed:?}"
    );
    assert!(failed.fields.contains_key("duration_us"));
    assert!(failed.span(logs::SPAN_NAME).is_some());
    assert!(records.iter().all(|r| r.message != "completed"));
}

#[test]
fn handler_events_nest_inside_the_span() {
    let ctx = setup();
    let (result, records) = record(|| block_on(ctx.command(&Inside)));
    result.unwrap();

    let inside = find(&records, "inside");
    assert_eq!(inside.fields["answer"], "42");
    let span = inside.span(logs::SPAN_NAME).expect("handler event in span");
    assert!(span["handler"].ends_with("Shipping"), "{span:?}");
}

#[test]
fn provides_produces_no_span() {
    let ctx = setup();
    let (config, records) = record(|| block_on(ctx.resolve::<Config>()));
    assert_eq!(config.unwrap().unwrap().0, "dock");
    assert!(
        records
            .iter()
            .all(|r| r.span(logs::SPAN_NAME).is_none() && r.message != "handling"),
        "{records:#?}"
    );
}

#[test]
fn span_level_is_configurable() {
    let ctx = Setup::new()
        .handler::<Shipping>()
        .install(logs::Feature::new().level(Level::TRACE))
        .build();
    let (reply, records) = record(|| block_on(ctx.request::<String>(&Ship("box"))));
    assert_eq!(reply.unwrap(), "shipped box");
    assert!(find(&records, "completed").span(logs::SPAN_NAME).is_some());
}

#[test]
fn without_the_feature_nothing_is_recorded() {
    let ctx = Setup::new().handler::<Shipping>().build();
    let (reply, records) = record(|| block_on(ctx.request::<String>(&Ship("box"))));
    assert_eq!(reply.unwrap(), "shipped box");
    assert!(records.is_empty(), "{records:#?}");
}

// ---------------------------------------------------------------- logger

// Port of the rest of Go's `logs/test/log_test.go`. Its "Build" case resolves a logger
// from the context; here a logger needs no context (`Logger::of`, `Logger::named`).

/// Pending the first time it is polled.
async fn yield_once() {
    let mut yielded = false;
    std::future::poll_fn(|cx| {
        if std::mem::replace(&mut yielded, true) {
            return std::task::Poll::Ready(());
        }
        cx.waker().wake_by_ref();
        std::task::Poll::Pending
    })
    .await;
}

/// Go's `Service`: a logger taken by the constructor and by each method.
struct Service {
    logger: Logger,
}

struct Command(u8);
struct LongCommand(i64);
struct Quiet;
struct QuietFailure;

#[handler]
impl Service {
    #[constructor]
    fn new(logger: Logger) -> Self {
        Service { logger }
    }

    fn run(&self) {
        self.logger.log("starting service");
    }

    #[handles]
    fn command(cmd: &Command, logger: Logger) -> u8 {
        logger
            .v(cmd.0)
            .log(format_args!("executed command {}", cmd.0));
        cmd.0 + 1
    }

    #[handles]
    async fn long_command(cmd: &LongCommand, logger: Logger) -> i64 {
        logger.log("before the await");
        yield_once().await;
        logger.log("after the await");
        cmd.0 + 1
    }

    #[handles]
    #[meta(logs::Verbosity(2))]
    fn quiet(_cmd: &Quiet) {}

    #[handles]
    #[meta(logs::Verbosity(2))]
    fn quiet_failure(_cmd: &QuietFailure) -> Result<(), Error> {
        Err(Error::failed("too quiet"))
    }
}

fn service(feature: logs::Feature) -> miruken::Context {
    Setup::new().handler::<Service>().install(feature).build()
}

#[test]
fn a_constructor_gets_a_logger_named_after_its_type() {
    let ctx = service(logs::Feature::new());
    let (_, records) = record(|| block_on(ctx.require::<Service>()).unwrap().run());
    let starting = find(&records, "starting service");
    assert_eq!(starting.target, std::any::type_name::<Service>());
    assert_eq!(starting.level, Level::INFO);
}

#[test]
fn a_method_gets_a_logger_whose_events_nest_in_the_span() {
    let ctx = service(logs::Feature::new());
    let (next, records) = record_at(LevelFilter::DEBUG, || {
        let next: u8 = block_on(ctx.request(&Command(1))).unwrap();
        block_on(ctx.request::<u8>(&Command(next))).unwrap()
    });
    assert_eq!(next, 3);

    let executed = find(&records, "executed command 1");
    assert_eq!(executed.target, std::any::type_name::<Service>());
    assert_eq!(executed.level, Level::DEBUG);
    assert!(executed.span(logs::SPAN_NAME).is_some());
    // V(2) is TRACE, which the subscriber drops.
    assert!(records.iter().all(|r| r.message != "executed command 2"));
}

#[test]
fn an_async_method_logs_in_the_span_across_awaits() {
    let ctx = service(logs::Feature::new());
    let (next, records) = record(|| {
        let mut request = Box::pin(ctx.request::<i64>(&LongCommand(8)));
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        assert!(request.as_mut().poll(&mut cx).is_pending());
        block_on(request)
    });
    assert_eq!(next.unwrap(), 9);
    for message in ["before the await", "after the await"] {
        assert!(find(&records, message).span(logs::SPAN_NAME).is_some());
    }
}

#[test]
fn a_function_handler_gets_a_logger_named_after_it() {
    struct Greet;

    #[handles]
    fn greet(_greet: &Greet, logger: Logger) {
        logger.log("hello");
    }

    // The logger doesn't need the feature.
    let ctx = Setup::new().handler::<greet>().build();
    let (result, records) = record(|| block_on(ctx.command(&Greet)));
    result.unwrap();
    assert_eq!(
        find(&records, "hello").target,
        std::any::type_name::<greet>()
    );
}

#[test]
fn a_nested_handler_gets_its_own_logger() {
    struct Outer;
    struct Inner;

    #[handles]
    async fn outer(_outer: &Outer, logger: Logger, ctx: miruken::Composer) -> Result<(), Error> {
        ctx.command(&Inner).await?;
        logger.log("outer");
        Ok(())
    }

    #[handles]
    fn inner(_inner: &Inner, logger: Logger) {
        logger.log("inner");
    }

    let ctx = Setup::new().handler::<outer>().handler::<inner>().build();
    let (result, records) = record(|| block_on(ctx.command(&Outer)));
    result.unwrap();
    assert_eq!(
        find(&records, "inner").target,
        std::any::type_name::<inner>()
    );
    assert_eq!(
        find(&records, "outer").target,
        std::any::type_name::<outer>()
    );
}

#[test]
fn logger_verbosity_maps_to_levels() {
    let logger = Logger::named("verbosity");
    let (enabled, records) = record_at(LevelFilter::DEBUG, || {
        for n in 0..4 {
            logger.v(n).log(n);
        }
        (
            logger.enabled(),
            logger.v(1).enabled(),
            logger.v(2).enabled(),
        )
    });
    assert_eq!(enabled, (true, true, false));
    let seen: Vec<_> = records.iter().map(|r| (&*r.message, r.level)).collect();
    assert_eq!(seen, [("0", Level::INFO), ("1", Level::DEBUG)]);
    assert_eq!(logger.v(1).v(1).verbosity(), logs::Verbosity(2));
    assert_eq!(logger.v(255).v(1).verbosity(), logs::Verbosity(255));
}

#[test]
fn logger_errors_ignore_the_verbosity() {
    let ((), records) = record_at(LevelFilter::ERROR, || {
        let logger = Logger::named("errors").v(2);
        logger.log("dropped");
        logger.error(Error::failed("no fuel"), "launch failed");
    });
    assert_eq!(records.len(), 1, "{records:#?}");
    let failed = find(&records, "launch failed");
    assert_eq!((failed.level, failed.target), (Level::ERROR, "errors"));
    assert!(failed.fields["error"].contains("no fuel"), "{failed:?}");
}

#[test]
fn logger_span_ties_events_to_the_handler() {
    let logger = Logger::of::<Service>();
    let ((), records) = record(|| {
        logger
            .span()
            .in_scope(|| tracing::info!(order = 7, "in the logger's span"));
    });
    let event = find(&records, "in the logger's span");
    assert_eq!(event.fields["order"], "7");
    let span = event.span(logs::LOGGER_SPAN_NAME).expect("logger span");
    assert_eq!(span["handler"], std::any::type_name::<Service>());

    let (disabled, _) = record_at(LevelFilter::INFO, || logger.v(1).span().is_disabled());
    assert!(disabled);
}

// ---------------------------------------------------------------- verbosity

/// Go's "Suppressed": the filter is more verbose than the subscriber wants.
#[test]
fn feature_verbosity_suppresses_the_filter() {
    let ctx = service(logs::Feature::new().verbosity(2));
    let run = || block_on(ctx.request::<u8>(&Command(0))).unwrap();

    let (next, records) = record_at(LevelFilter::DEBUG, run);
    assert_eq!(next, 1);
    // Only the handler's own event.
    assert_eq!(records.len(), 1, "{records:#?}");
    assert!(find(&records, "executed command 0").spans.is_empty());

    let (_, records) = record(run);
    for message in ["handling", "completed"] {
        let event = find(&records, message);
        assert_eq!(event.level, Level::TRACE);
        assert!(event.span(logs::SPAN_NAME).is_some());
    }
}

#[test]
fn verbosity_metadata_sets_one_binding() {
    let ctx = service(logs::Feature::new());
    let (result, records) = record_at(LevelFilter::DEBUG, || block_on(ctx.command(&Quiet)));
    result.unwrap();
    assert!(records.is_empty(), "{records:#?}");

    let (_, records) = record_at(LevelFilter::DEBUG, || {
        block_on(ctx.request::<u8>(&Command(0)))
    });
    assert_eq!(find(&records, "completed").level, Level::INFO);
}

#[test]
fn verbosity_metadata_overrides_the_handler_and_the_feature() {
    struct Loud;
    struct Normal;

    #[derive(Default)]
    struct Mixed;

    #[handler(meta(logs::Verbosity(1)))]
    impl Mixed {
        #[handles]
        #[meta(logs::Verbosity(0))]
        fn loud(_cmd: &Loud) {}

        #[handles]
        fn normal(_cmd: &Normal) {}
    }

    let ctx = Setup::new()
        .handler::<Mixed>()
        .install(logs::Feature::new().verbosity(2))
        .build();
    let (result, records) = record(|| block_on(ctx.command(&Loud)));
    result.unwrap();
    assert_eq!(find(&records, "handling").level, Level::DEBUG);
    assert_eq!(find(&records, "completed").level, Level::INFO);

    let (result, records) = record(|| block_on(ctx.command(&Normal)));
    result.unwrap();
    assert_eq!(find(&records, "completed").level, Level::DEBUG);
}

/// Unlike Go, which drops the failure with the rest.
#[test]
fn failures_are_logged_whatever_the_verbosity() {
    let ctx = service(logs::Feature::new());
    let (result, records) = record_at(LevelFilter::INFO, || block_on(ctx.command(&QuietFailure)));
    assert!(result.is_err());
    assert_eq!(records.len(), 1, "{records:#?}");
    assert_eq!(find(&records, "failed").level, Level::ERROR);
}
