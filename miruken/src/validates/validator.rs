//! Validation adapter for the [`validator`] crate (Go wraps
//! `govalidator` in `validates/go`). Feature `validator`.
//!
//! Rust can't ask at runtime whether a type implements a trait, so the adapter is
//! registered per type with [`register`]. It then runs alongside `#[validates]`
//! methods for that type: [`Composer::validate`](crate::Composer::validate) and the
//! validation [`filter`](super::filter) both see its errors.
//!
//! ```
//! use miruken::{block_on, Setup};
//! use miruken::validates;
//! use validator::Validate;
//!
//! #[derive(Validate)]
//! struct Player {
//!     #[validate(length(min = 1, message = "name is required"))]
//!     name: String,
//! }
//!
//! let ctx = Setup::new()
//!     .install(validates::validator::register::<Player>())
//!     .build();
//! let outcome = block_on(ctx.validate(&Player { name: "".into() }))?;
//! assert_eq!(outcome.to_string(), "name: name is required");
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::any::Any;
use std::fmt;
use std::marker::PhantomData;

use ::validator::{Validate, ValidationErrors, ValidationErrorsKind};

use super::{Outcome, Validates, Validation};
use crate::{Callback, Composer, Feature, HandleResult, Handler, Setup};

/// Validates `T` with [`validator::Validate`] under the
/// [`Validates`] policy. Each field error becomes an [`Outcome`] error at its path
/// (`name`, `inner.field`, `items[0].name`), with the error's `message`, or its `code`
/// when it has none. Struct-level (`#[validate(schema(..))]`) errors are recorded on
/// the struct itself.
///
/// Install it with [`register`] (or [`Setup::raw`]).
#[must_use]
pub struct ValidatorAdapter<T>(PhantomData<fn() -> T>);

impl<T> ValidatorAdapter<T> {
    pub fn new() -> Self {
        ValidatorAdapter(PhantomData)
    }
}

impl<T> Default for ValidatorAdapter<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> fmt::Debug for ValidatorAdapter<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ValidatorAdapter<{}>", std::any::type_name::<T>())
    }
}

impl<T: Validate + Any + Send + Sync> Handler for ValidatorAdapter<T> {
    async fn handle(
        &self,
        cb: &mut Callback<'_>,
        _greedy: bool,
        _composer: &Composer,
    ) -> HandleResult {
        if !cb.policy().is::<Validates>() {
            return HandleResult::NOT_HANDLED;
        }
        let (Some(source), Some(validation)) = (cb.input::<T>(), cb.attachment::<Validation>())
        else {
            return HandleResult::NOT_HANDLED;
        };
        // Like Go's adapters, a failure stops the remaining validators.
        match source.validate() {
            Ok(()) => HandleResult::HANDLED,
            Err(errors) => {
                add_errors(&mut validation.outcome(), "", &errors);
                HandleResult::HANDLED_AND_STOP
            }
        }
    }
}

/// Registers the adapter for `T`.
impl<T: Validate + Any + Send + Sync> Feature for ValidatorAdapter<T> {
    fn install(self, setup: Setup) -> Setup {
        setup.raw(self)
    }
}

/// The [`Feature`] that validates `T` with its `#[derive(validator::Validate)]` rules.
pub fn register<T: Validate + Any + Send + Sync>() -> ValidatorAdapter<T> {
    ValidatorAdapter::new()
}

/// The key `validator` uses for struct-level (schema) errors.
const SCHEMA_KEY: &str = "__all__";

fn join(prefix: &str, field: &str) -> String {
    match (prefix.is_empty(), field) {
        (_, SCHEMA_KEY) => prefix.to_string(),
        (true, _) => field.to_string(),
        (false, _) => format!("{prefix}.{field}"),
    }
}

fn add_errors(outcome: &mut Outcome, prefix: &str, errors: &ValidationErrors) {
    for (field, kind) in errors.errors() {
        let path = join(prefix, field);
        match kind {
            ValidationErrorsKind::Field(errors) => {
                for error in errors {
                    match &error.message {
                        Some(message) => outcome.add_error(&path, message),
                        None => outcome.add_error(&path, &error.code),
                    }
                }
            }
            ValidationErrorsKind::Struct(nested) => add_errors(outcome, &path, nested),
            ValidationErrorsKind::List(items) => {
                for (index, nested) in items {
                    add_errors(outcome, &format!("{path}[{index}]"), nested);
                }
            }
        }
    }
}
