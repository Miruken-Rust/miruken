use std::error::Error as StdError;
use std::fmt;
use std::sync::Arc;

/// Errors raised while dispatching callbacks.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum Error {
    /// No handler accepted the callback.
    NotHandled { callback: String },
    /// A dependency (or filter) could not be resolved. Like Go's `UnresolvedArgError`,
    /// this makes the binding *not match* and dispatch moves on to the next candidate.
    Unresolved { dependency: String, reason: String },
    /// A dependency cycle was detected while resolving.
    Cycle { path: Vec<String> },
    /// A `single` would capture a scoped instance or a value stored in a context,
    /// which lives shorter than the singleton.
    Captive {
        dependency: String,
        single: String,
        /// The dependency is a stored context value rather than a scoped instance.
        stored: bool,
    },
    /// The context has ended; it no longer handles callbacks.
    ContextEnded { callback: String },
    /// A value had a different type than required, e.g. a response or a provided
    /// instance.
    TypeMismatch {
        /// What was being checked (a request, a key, an open provider).
        context: String,
        expected: String,
        found: String,
    },
    /// The handler accepted a request but returned no response.
    NoResponse,
    /// The callback carries no input.
    NoInput,
    /// A [`PolicyCall`](crate::PolicyCall) operation the policy's variance does not
    /// support, such as `command` on [`Maps`](crate::Maps).
    WrongVariance {
        policy: &'static str,
        variance: crate::Variance,
        operation: &'static str,
    },
    /// A [`Deferred`](crate::Deferred) whose [`Fulfill`](crate::Fulfill) was dropped
    /// without settling it.
    Unsettled,
    /// A [`Deferred`](crate::Deferred) result was already taken.
    AlreadyTaken,
    /// A batched result was awaited inside its own batch, where it can never settle.
    AwaitedInBatch,
    /// A batched route request got no response.
    MissingResponse,
    /// A batched route failed, so its requests were canceled.
    BatchCanceled(Box<Error>),
    /// Json encoding or decoding failed.
    #[cfg(feature = "json")]
    Json(crate::api::json::JsonError),
    /// A media type, message part or multipart body is invalid.
    #[cfg(feature = "content")]
    Content(String),
    /// A configuration could not be loaded, deserialized or validated.
    #[cfg(feature = "config")]
    Config(String),
    /// The subject may not perform the action (Go's `authorizes.AccessDeniedError`).
    #[cfg(feature = "security")]
    AccessDenied { action: String },
    /// A login flow or module is misconfigured, or a login step can't run (no one
    /// is logged in, say).
    #[cfg(feature = "security")]
    Login(String),
    /// Logging in failed: a module (or creating it, or loading its flow) returned the
    /// cause (Go's `login.Error`).
    #[cfg(feature = "security")]
    LoginFailed(Box<Error>),
    /// A handler, constructor, init method or filter failed.
    Failed(Arc<dyn StdError + Send + Sync>),
    /// A request or state the handler rejects. For handler authors; the library
    /// reports its own failures with the specific variants above.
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
            Error::Captive {
                dependency,
                single,
                stored: true,
            } => write!(
                f,
                "{dependency} is stored in a context and cannot be injected into single {single}"
            ),
            Error::Captive {
                dependency, single, ..
            } => write!(
                f,
                "scoped {dependency} cannot be injected into single {single}"
            ),
            Error::ContextEnded { callback } => {
                write!(f, "context has ended; cannot handle {callback}")
            }
            Error::TypeMismatch {
                context,
                expected,
                found,
            } => write!(f, "{context}: expected {expected} but got {found}"),
            Error::NoResponse => f.write_str("handler returned no response"),
            Error::NoInput => f.write_str("callback has no input"),
            Error::WrongVariance {
                policy,
                variance,
                operation,
            } => write!(f, "{policy} is {variance:?}: {operation} is not supported"),
            Error::Unsettled => f.write_str("deferred result was dropped without being settled"),
            Error::AlreadyTaken => f.write_str("deferred result was already taken"),
            Error::AwaitedInBatch => f.write_str(
                "a batched result was awaited inside its batch; return it from the batch \
                 closure and await it after the batch completes",
            ),
            Error::MissingResponse => f.write_str("missing batch response"),
            Error::BatchCanceled(cause) => write!(f, "batch canceled: {cause}"),
            #[cfg(feature = "json")]
            Error::Json(e) => write!(f, "{e}"),
            #[cfg(feature = "content")]
            Error::Content(msg) => f.write_str(msg),
            #[cfg(feature = "config")]
            Error::Config(msg) => write!(f, "config: {msg}"),
            #[cfg(feature = "security")]
            Error::AccessDenied { action } => write!(f, "access denied: \"{action}\""),
            #[cfg(feature = "security")]
            Error::Login(msg) => write!(f, "login: {msg}"),
            #[cfg(feature = "security")]
            Error::LoginFailed(cause) => write!(f, "login failed: {cause}"),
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
            Error::BatchCanceled(cause) => Some(cause.as_ref()),
            #[cfg(feature = "security")]
            Error::LoginFailed(cause) => Some(cause.as_ref()),
            #[cfg(feature = "json")]
            Error::Json(e) => Some(e),
            _ => None,
        }
    }
}

/// The outcome of offering a callback to one or more handlers.
#[derive(Clone, Debug, Default)]
#[must_use]
pub enum HandleResult {
    /// At least one handler accepted the callback.
    Handled,
    /// No handler accepted it.
    #[default]
    NotHandled,
    /// A handler failed; dispatch stops.
    Failed(Error),
}

impl HandleResult {
    pub fn is_handled(&self) -> bool {
        matches!(self, HandleResult::Handled)
    }

    /// Whether dispatch must stop (a handler failed).
    pub fn is_failed(&self) -> bool {
        matches!(self, HandleResult::Failed(_))
    }

    pub fn err(&self) -> Option<&Error> {
        match self {
            HandleResult::Failed(e) => Some(e),
            _ => None,
        }
    }

    /// Combines two results: the first failure wins, then handled.
    pub fn or(self, other: HandleResult) -> Self {
        match (self, other) {
            (HandleResult::Failed(e), _) | (_, HandleResult::Failed(e)) => HandleResult::Failed(e),
            (HandleResult::Handled, _) | (_, HandleResult::Handled) => HandleResult::Handled,
            _ => HandleResult::NotHandled,
        }
    }

    /// Converts a handler method's `HandleResult` return into a binding outcome.
    pub fn into_outcome(self) -> Result<crate::Outcome, Error> {
        match self {
            HandleResult::Failed(e) => Err(e),
            HandleResult::Handled => Ok(crate::Outcome::Unit),
            HandleResult::NotHandled => Ok(crate::Outcome::NotHandled),
        }
    }
}
