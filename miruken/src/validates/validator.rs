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
//!
//! A [`Translator`] chooses the language or the wording of the messages.

use std::any::Any;
use std::fmt;
use std::marker::PhantomData;

use ::validator::{Validate, ValidationError, ValidationErrors, ValidationErrorsKind};

use super::{ungrouped, Outcome};
use crate::{Callback, Composer, Feature, HandleResult, Handler, Setup};

/// Words the messages of the adapter's errors (Go's `UseTranslator`), usually with the
/// translation library of the application.
///
/// [`ValidatorAdapter::translated_by`] sets one for a type. The other types use the
/// `dyn Translator` that the validating [`Composer`] resolves, if any: one for the
/// application with [`Setup::with_shared`], or for one call with
/// [`Composer::with_shared`].
///
/// ```
/// use std::sync::Arc;
/// use miruken::{block_on, Setup};
/// use miruken::validates::validator::{register, Translator};
/// use validator::{Validate, ValidationError};
///
/// #[derive(Validate)]
/// struct Player {
///     #[validate(length(min = 2))]
///     name: String,
/// }
///
/// struct German;
///
/// impl Translator for German {
///     fn translate(&self, _field: &str, error: &ValidationError) -> Option<String> {
///         match &*error.code {
///             "length" => Some(format!("mindestens {} Zeichen", error.params.get("min")?)),
///             _ => None,
///         }
///     }
/// }
///
/// let ctx = Setup::new().install(register::<Player>()).build();
/// let player = Player { name: "".into() };
/// let german = ctx.with_shared::<dyn Translator>(Arc::new(German));
/// let outcome = block_on(german.validate(&player))?;
/// assert_eq!(outcome.to_string(), "name: mindestens 2 Zeichen");
/// # Ok::<(), miruken::Error>(())
/// ```
pub trait Translator: Send + Sync + 'static {
    /// The message for `error`, which has the `code` and the `params` of the rule that
    /// failed. `None` keeps the error's own message, or its code when it has none.
    ///
    /// `field` is the path the error is recorded at, such as `name`, `inner.field` or
    /// `items[0].name` (`""` for the validated struct itself).
    fn translate(&self, field: &str, error: &ValidationError) -> Option<String>;
}

/// Validates `T` with [`validator::Validate`] under the
/// [`Validates`](super::Validates) policy. Each field error becomes an [`Outcome`]
/// error at its path (`name`, `inner.field`, `items[0].name`), with the error's
/// `message`, or its `code` when it has none, unless a [`Translator`] words it.
/// Struct-level (`#[validate(schema(..))]`) errors are recorded on the struct itself.
///
/// It has no group, so a validation that asks for groups skips it.
///
/// Install it with [`register`] (or [`Setup::raw`]).
#[must_use]
pub struct ValidatorAdapter<T> {
    translator: Option<Box<dyn Translator>>,
    validates: PhantomData<fn() -> T>,
}

impl<T> ValidatorAdapter<T> {
    pub fn new() -> Self {
        ValidatorAdapter {
            translator: None,
            validates: PhantomData,
        }
    }

    /// Words the messages for `T` with `translator`, ahead of one the composer resolves.
    pub fn translated_by(mut self, translator: impl Translator) -> Self {
        self.translator = Some(Box::new(translator));
        self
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
        composer: &Composer,
    ) -> HandleResult {
        let Some((source, validation)) = ungrouped::<T>(cb) else {
            return HandleResult::NOT_HANDLED;
        };
        // Like Go's adapters, a failure stops the remaining validators.
        match source.validate() {
            Ok(()) => HandleResult::HANDLED,
            Err(errors) => {
                let shared;
                let translator = match &self.translator {
                    Some(own) => Some(&**own),
                    None => {
                        shared = match composer.resolve::<dyn Translator>().await {
                            Ok(shared) => shared,
                            Err(e) => return HandleResult::NOT_HANDLED.with_error(e),
                        };
                        shared.as_deref()
                    }
                };
                add_errors(&mut validation.outcome(), translator, "", &errors);
                HandleResult::HANDLED_AND_STOP
            }
        }
    }
}

/// Registers the adapter for `T`. It runs after the `#[validates]` methods, whatever the
/// order they were registered in (Go's takes `any`).
impl<T: Validate + Any + Send + Sync> Feature for ValidatorAdapter<T> {
    fn install(self, setup: Setup) -> Setup {
        setup.catch_all(self)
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

fn add_errors(
    outcome: &mut Outcome,
    translator: Option<&dyn Translator>,
    prefix: &str,
    errors: &ValidationErrors,
) {
    for (field, kind) in errors.errors() {
        let path = join(prefix, field);
        match kind {
            ValidationErrorsKind::Field(errors) => {
                for error in errors {
                    match translator.and_then(|t| t.translate(&path, error)) {
                        Some(message) => outcome.add_error(&path, message),
                        None => {
                            outcome.add_error(&path, error.message.as_ref().unwrap_or(&error.code))
                        }
                    }
                }
            }
            ValidationErrorsKind::Struct(nested) => add_errors(outcome, translator, &path, nested),
            ValidationErrorsKind::List(items) => {
                for (index, nested) in items {
                    add_errors(outcome, translator, &format!("{path}[{index}]"), nested);
                }
            }
        }
    }
}
