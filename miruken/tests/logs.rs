//! The `logs` feature: `tracing` spans and events around handled callbacks.
#![cfg(feature = "logs")]

use std::collections::BTreeMap;
use std::fmt;
use std::sync::{Arc, Mutex};

use miruken::{block_on, handler, logs, Error, Setup};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id};
use tracing::{Event, Level, Subscriber};
use tracing_subscriber::layer::{Context, Layer, SubscriberExt};
use tracing_subscriber::registry::LookupSpan;
use tracing_subscriber::Registry;

type Fields = BTreeMap<String, String>;

/// One recorded event: its level, message, own fields and enclosing spans
/// (innermost first, each with its fields).
#[derive(Debug, Clone)]
struct Record {
    level: Level,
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
            message,
            fields: fields.0,
            spans,
        });
    }
}

/// Runs `f` with a recording subscriber and returns what it recorded.
fn record<R>(f: impl FnOnce() -> R) -> (R, Vec<Record>) {
    let recorder = Recorder::default();
    let subscriber = Registry::default().with(recorder.clone());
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
