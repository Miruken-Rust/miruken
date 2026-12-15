//! `tracing` callsites with a target chosen at runtime.
//!
//! The `tracing` macros need a constant target, but a [`Logger`](super::Logger) uses
//! the name of the handler it was injected into. So callsites are built here on first
//! use, one per kind, target and level, and leaked: `tracing` keeps them for the life
//! of the program anyway.

use std::collections::HashMap;
use std::fmt;
use std::sync::{LazyLock, PoisonError, RwLock};

use tracing::{Level, Span};
use tracing_core::callsite::{DefaultCallsite, Identifier};
use tracing_core::field::{FieldSet, Value};
use tracing_core::{dispatcher, Callsite, Event, LevelFilter, Metadata};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Kind {
    Event,
    Error,
    Span,
}

type Sites = HashMap<(Kind, &'static str, Level), &'static DefaultCallsite>;

static SITES: LazyLock<RwLock<Sites>> = LazyLock::new(RwLock::default);

/// Stands in for the real metadata of an identity callsite (see [`create`]).
static IDENTITY: Metadata<'static> = Metadata::new(
    "identity",
    "miruken::logs",
    Level::TRACE,
    None,
    None,
    None,
    FieldSet::new(&[], Identifier(&IDENTITY_SITE)),
    tracing_core::metadata::Kind::EVENT,
);

static IDENTITY_SITE: DefaultCallsite = DefaultCallsite::new(&IDENTITY);

fn create(kind: Kind, target: &'static str, level: Level) -> &'static DefaultCallsite {
    // Metadata refers to its callsite and the callsite to its metadata, which only
    // statics can express. `tracing` uses the metadata's side just as an identity,
    // comparing addresses, so a separate unregistered callsite provides it.
    let identity: &'static DefaultCallsite = Box::leak(Box::new(DefaultCallsite::new(&IDENTITY)));
    let (name, fields, kind): (_, &'static [&'static str], _) = match kind {
        Kind::Event => ("log", &["message"], tracing_core::metadata::Kind::EVENT),
        Kind::Error => (
            "error",
            &["message", "error"],
            tracing_core::metadata::Kind::EVENT,
        ),
        Kind::Span => (
            super::LOGGER_SPAN_NAME,
            &["handler"],
            tracing_core::metadata::Kind::SPAN,
        ),
    };
    let metadata: &'static Metadata<'static> = Box::leak(Box::new(Metadata::new(
        name,
        target,
        level,
        None,
        None,
        None,
        FieldSet::new(fields, Identifier(identity)),
        kind,
    )));
    Box::leak(Box::new(DefaultCallsite::new(metadata)))
}

/// The callsite's metadata, if the current subscriber wants it.
fn lookup(kind: Kind, target: &'static str, level: Level) -> Option<&'static Metadata<'static>> {
    // The macros' cheap checks: nothing is locked or created for a disabled level.
    if level > tracing::level_filters::STATIC_MAX_LEVEL || level > LevelFilter::current() {
        return None;
    }
    let key = (kind, target, level);
    let known = SITES
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&key)
        .copied();
    let site = known.unwrap_or_else(|| {
        let mut sites = SITES.write().unwrap_or_else(PoisonError::into_inner);
        *sites
            .entry(key)
            .or_insert_with(|| create(kind, target, level))
    });
    // The lock is released: registering calls into the subscribers.
    let interest = site.interest();
    let metadata = site.metadata();
    let enabled = !interest.is_never()
        && (interest.is_always() || dispatcher::get_default(|d| d.enabled(metadata)));
    enabled.then_some(metadata)
}

pub(super) fn enabled(target: &'static str, level: Level) -> bool {
    lookup(Kind::Event, target, level).is_some()
}

/// Emits an event with a `message` field.
pub(super) fn event(target: &'static str, level: Level, message: &dyn fmt::Display) {
    let Some(metadata) = lookup(Kind::Event, target, level) else {
        return;
    };
    let fields = metadata.fields();
    let Some(message_field) = fields.field("message") else {
        return;
    };
    let message = format_args!("{message}");
    let values = [(&message_field, Some(&message as &dyn Value))];
    Event::dispatch(metadata, &fields.value_set(&values));
}

/// Emits an event with `message` and `error` fields, at `ERROR`.
pub(super) fn error(target: &'static str, message: &dyn fmt::Display, error: &dyn fmt::Display) {
    let Some(metadata) = lookup(Kind::Error, target, Level::ERROR) else {
        return;
    };
    let fields = metadata.fields();
    let (Some(message_field), Some(error_field)) = (fields.field("message"), fields.field("error"))
    else {
        return;
    };
    let (message, error) = (format_args!("{message}"), format_args!("{error}"));
    let values = [
        (&message_field, Some(&message as &dyn Value)),
        (&error_field, Some(&error as &dyn Value)),
    ];
    Event::dispatch(metadata, &fields.value_set(&values));
}

/// A span with a `handler` field holding the target, disabled if nothing wants it.
pub(super) fn span(target: &'static str, level: Level) -> Span {
    let Some(metadata) = lookup(Kind::Span, target, level) else {
        return Span::none();
    };
    let fields = metadata.fields();
    let Some(handler_field) = fields.field("handler") else {
        return Span::none();
    };
    let values = [(&handler_field, Some(&target as &dyn Value))];
    Span::new(metadata, &fields.value_set(&values))
}
