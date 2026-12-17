//! Validation adapter for the [`garde`] crate. Feature `garde`.
//!
//! Like the `validator` adapter, it is registered per type with [`register`] and
//! then runs alongside `#[validates]` methods for that type.
//!
//! ```
//! use miruken::{block_on, Setup};
//! use miruken::validates;
//! use garde::Validate;
//!
//! #[derive(Validate)]
//! struct Player {
//!     #[garde(length(min = 1))]
//!     name: String,
//! }
//!
//! let ctx = Setup::new()
//!     .install(validates::garde::register::<Player>())
//!     .build();
//! let outcome = block_on(ctx.validate(&Player { name: "".into() }))?;
//! assert_eq!(outcome.fields(), ["name"]);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! A [`Translator`] chooses the language or the wording of the messages.

use std::any::Any;
use std::fmt;
use std::marker::PhantomData;

use ::garde::i18n::{with_i18n, I18n};
use ::garde::Validate;

use super::ungrouped;
use crate::{Callback, Composer, Feature, HandleResult, Handler, Setup};

/// Words the messages of garde's rules (Go's `UseTranslator`): any
/// [`garde::i18n::I18n`] that can be shared between threads.
///
/// [`GardeAdapter::translated_by`] sets one for a type. The other types use the
/// `Translator` that the validating [`Composer`] resolves, if any: one for the
/// application with [`Setup::with_shared`], or for one call with
/// [`Composer::with_shared`], as in `ctx.with_shared::<Translator>(Arc::new(German))`.
///
/// garde doesn't ask it about the errors of `custom` rules: they keep their own message.
pub type Translator = dyn I18n + Send + Sync;

/// Validates `T` with [`garde::Validate`] (using the default context) under the
/// [`Validates`](super::Validates) policy. Each entry of garde's `Report` becomes an
/// [`Outcome`](super::Outcome) error at its path (`name`, `inner.field`,
/// `items[0].name`; the struct itself for an empty path) with the error's message,
/// worded by a [`Translator`] if there is one.
///
/// It has no group, so a validation that asks for groups skips it.
///
/// Install it with [`register`] (or [`Setup::raw`]).
#[must_use]
pub struct GardeAdapter<T> {
    translator: Option<Box<Translator>>,
    validates: PhantomData<fn() -> T>,
}

impl<T> GardeAdapter<T> {
    pub fn new() -> Self {
        GardeAdapter {
            translator: None,
            validates: PhantomData,
        }
    }

    /// Words the messages for `T` with `translator`, ahead of one the composer resolves.
    pub fn translated_by(mut self, translator: impl I18n + Send + Sync + 'static) -> Self {
        self.translator = Some(Box::new(translator));
        self
    }
}

impl<T> Default for GardeAdapter<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> fmt::Debug for GardeAdapter<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "GardeAdapter<{}>", std::any::type_name::<T>())
    }
}

impl<T> Handler for GardeAdapter<T>
where
    T: Validate + Any + Send + Sync,
    T::Context: Default,
{
    async fn handle(
        &self,
        cb: &mut Callback<'_>,
        _greedy: bool,
        composer: &Composer,
    ) -> HandleResult {
        let Some((source, validation)) = ungrouped::<T>(cb) else {
            return HandleResult::NOT_HANDLED;
        };
        // garde words its errors while it validates, so the translator comes first.
        let shared;
        let translator = match &self.translator {
            Some(own) => Some(&**own),
            None => {
                shared = match composer.resolve::<Translator>().await {
                    Ok(shared) => shared,
                    Err(e) => return HandleResult::NOT_HANDLED.with_error(e),
                };
                shared.as_deref()
            }
        };
        let validated = match translator {
            Some(translator) => with_i18n(translator, || source.validate()),
            None => source.validate(),
        };
        // Like Go's adapters, a failure stops the remaining validators.
        match validated {
            Ok(()) => HandleResult::HANDLED,
            Err(report) => {
                let mut outcome = validation.outcome();
                for (path, error) in report.iter() {
                    outcome.add_error(&path.to_string(), error.message());
                }
                HandleResult::HANDLED_AND_STOP
            }
        }
    }
}

/// Registers the adapter for `T`. It runs after the `#[validates]` methods, whatever the
/// order they were registered in (Go's takes `any`).
impl<T> Feature for GardeAdapter<T>
where
    T: Validate + Any + Send + Sync,
    T::Context: Default,
{
    fn install(self, setup: Setup) -> Setup {
        setup.catch_all(self)
    }
}

/// The [`Feature`] that validates `T` with its `#[derive(garde::Validate)]` rules.
pub fn register<T>() -> GardeAdapter<T>
where
    T: Validate + Any + Send + Sync,
    T::Context: Default,
{
    GardeAdapter::new()
}
