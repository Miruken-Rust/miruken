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

use std::any::Any;
use std::fmt;
use std::marker::PhantomData;

use ::garde::Validate;

use super::{Validates, Validation};
use crate::{Callback, Composer, Feature, HandleResult, Handler, Setup};

/// Validates `T` with [`garde::Validate`] (using the default
/// context) under the [`Validates`] policy. Each entry of garde's `Report` becomes an
/// [`Outcome`](super::Outcome) error at its path (`name`, `inner.field`,
/// `items[0].name`; the struct itself for an empty path) with the error's message.
///
/// Install it with [`register`] (or [`Setup::raw`]).
#[must_use]
pub struct GardeAdapter<T>(PhantomData<fn() -> T>);

impl<T> GardeAdapter<T> {
    pub fn new() -> Self {
        GardeAdapter(PhantomData)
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

/// Registers the adapter for `T`.
impl<T> Feature for GardeAdapter<T>
where
    T: Validate + Any + Send + Sync,
    T::Context: Default,
{
    fn install(self, setup: Setup) -> Setup {
        setup.raw(self)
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
