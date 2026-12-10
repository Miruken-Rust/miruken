//! Async plumbing shared by the crate, on the runtime-agnostic `futures` crate.

use std::sync::Arc;

pub use futures::executor::block_on;
pub use futures::future::BoxFuture;

use crate::Outcome;

/// The cached instance of a `single` or `scoped` binding. The lock is held while the
/// instance is built, so concurrent callers wait for that one construction; dropping
/// the guard (cancellation, failure) lets the next caller try.
pub(crate) type InstanceCell = Arc<futures::lock::Mutex<Option<Outcome>>>;
