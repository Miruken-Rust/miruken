use std::error::Error as StdError;
use std::fmt;
use std::sync::Arc;

/// Errors raised while dispatching callbacks.
#[derive(Clone, Debug)]
pub enum Error {
    /// No handler accepted the callback.
    NotHandled { callback: String },
    /// A dependency (or filter) could not be resolved. Like Go's `UnresolvedArgError`,
    /// this makes the binding *not match* and dispatch moves on to the next candidate.
    Unresolved { dependency: String, reason: String },
    /// A dependency cycle was detected while resolving.
    Cycle { path: Vec<String> },
    /// A handler, constructor, init method or filter failed.
    Failed(Arc<dyn StdError + Send + Sync>),
    /// A misuse such as a response of the wrong type.
    Invalid(String),
    /// Validation failed (Go returns the `*validates.Outcome` as the error).
    Validation(Box<crate::validates::Outcome>),
}

impl Error {
    /// Converts any error into a miruken [`Error`], unwrapping one that already is.
    pub fn failed<E: Into<Box<dyn StdError + Send + Sync>>>(error: E) -> Self {
        match error.into().downcast::<Error>() {
            Ok(err) => *err,
            Err(other) => Error::Failed(Arc::from(other)),
        }
    }

    pub fn unresolved(dependency: impl Into<String>, reason: impl Into<String>) -> Self {
        Error::Unresolved {
            dependency: dependency.into(),
            reason: reason.into(),
        }
    }

    pub fn not_handled(callback: impl fmt::Debug) -> Self {
        Error::NotHandled {
            callback: format!("{callback:?}"),
        }
    }

    /// Soft errors mean "this binding does not apply"; dispatch keeps looking.
    pub fn is_soft(&self) -> bool {
        matches!(self, Error::NotHandled { .. } | Error::Unresolved { .. })
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotHandled { callback } => write!(f, "callback not handled: {callback}"),
            Error::Unresolved { dependency, reason } => {
                write!(f, "unable to resolve {dependency}: {reason}")
            }
            Error::Cycle { path } => write!(f, "dependency cycle: {}", path.join(" -> ")),
            Error::Failed(e) => write!(f, "{e}"),
            Error::Invalid(msg) => f.write_str(msg),
            Error::Validation(outcome) => write!(f, "{outcome}"),
        }
    }
}

impl StdError for Error {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        match self {
            Error::Failed(e) => Some(e.as_ref()),
            Error::Validation(o) => Some(o.as_ref()),
            _ => None,
        }
    }
}

/// The outcome of offering a callback to one or more handlers.
#[derive(Clone, Debug, Default)]
pub struct HandleResult {
    handled: bool,
    stop: bool,
    error: Option<Error>,
}

impl HandleResult {
    pub fn handled() -> Self {
        HandleResult {
            handled: true,
            ..Default::default()
        }
    }

    pub fn not_handled() -> Self {
        Self::default()
    }

    /// A failure that stops further dispatch.
    pub fn failed(error: Error) -> Self {
        HandleResult {
            handled: false,
            stop: true,
            error: Some(error),
        }
    }

    pub fn is_handled(&self) -> bool {
        self.handled
    }

    pub fn is_stop(&self) -> bool {
        self.stop
    }

    pub fn err(&self) -> Option<&Error> {
        self.error.as_ref()
    }

    pub fn or(self, other: HandleResult) -> Self {
        HandleResult {
            handled: self.handled || other.handled,
            stop: self.stop || other.stop,
            error: self.error.or(other.error),
        }
    }

    /// Converts a handler method's `HandleResult` return into a binding outcome.
    pub fn into_outcome(self) -> Result<crate::Outcome, Error> {
        match self.error {
            Some(e) => Err(e),
            None if self.handled => Ok(crate::Outcome::Unit),
            None => Ok(crate::Outcome::NotHandled),
        }
    }
}
