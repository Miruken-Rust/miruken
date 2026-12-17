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
    /// A `single` (or a `rooted` instance) would capture a scoped instance or a
    /// value stored in a context, which lives shorter than it does.
    Captive {
        dependency: String,
        /// The `single` (or, with `rooted`, the rooted type) holding the dependency.
        single: String,
        /// The dependency is a stored context value rather than a scoped instance.
        stored: bool,
        /// The holder is a `rooted` instance rather than a `single`.
        rooted: bool,
    },
    /// A graph walk reached a node twice (Go's `TraversalCircularityError`); `node`
    /// is the node's `Debug` text.
    TraversalCycle { node: String },
    /// The context has ended; it no longer handles callbacks.
    ContextEnded { callback: String },
    /// A `scoped` or `rooted` instance was resolved in a context that is ending or
    /// has ended (Go's `ErrScopeInactiveContext`); `dependency` is the requested key.
    ScopeInactive { dependency: String },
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
    /// A [`maps::Format`](crate::maps::Format) could not be parsed: an empty name, or
    /// an invalid pattern.
    InvalidFormat { format: String, reason: String },
    /// A [`Timespan`](crate::Timespan) could not be parsed from this text.
    InvalidTimespan(String),
    /// A [`Deferred`](crate::Deferred) whose [`Fulfill`](crate::Fulfill) was dropped
    /// without settling it.
    Unsettled,
    /// A [`Deferred`](crate::Deferred) result was already taken.
    AlreadyTaken,
    /// A batched result was awaited inside its own batch, where it can never settle.
    AwaitedInBatch,
    /// A batched route request got no response.
    MissingResponse,
    /// An [`effect::Async`](crate::effect::Async) or
    /// [`effect::Detached`](crate::effect::Detached) effect found no
    /// [`Spawn`](crate::rt::Spawn) service to run on.
    NoSpawner,
    /// The [`Spawn`](crate::rt::Spawn) service dropped an
    /// [`effect::Async`](crate::effect::Async) effect before it finished.
    EffectDropped,
    /// Every [`Bootstrap`](crate::Bootstrap)'s startup or shutdown (`operation`) together
    /// took longer than allowed.
    Timeout {
        operation: &'static str,
        after: std::time::Duration,
    },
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
    /// A [`Principal`](crate::security::Principal) could not be parsed from this text:
    /// not `kind:name`, an unknown kind or an empty name.
    #[cfg(feature = "security")]
    InvalidPrincipal { principal: String, reason: String },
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
    /// Several failures combined, such as two handlers' errors in one
    /// [`HandleResult`] (Go's `errors.Join`).
    Multiple(Vec<Error>),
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

    /// Combines `errors` (Go's `errors.Join`): `None` without any, the error itself if
    /// there is one, else a flat [`Error::Multiple`].
    pub(crate) fn join(errors: impl IntoIterator<Item = Error>) -> Option<Error> {
        let mut all = Vec::new();
        for error in errors {
            match error {
                Error::Multiple(errors) => all.extend(errors),
                e => all.push(e),
            }
        }
        if all.len() > 1 {
            Some(Error::Multiple(all))
        } else {
            all.pop()
        }
    }

    /// Whether nothing handled a message: [`NotHandled`](Error::NotHandled), also when an
    /// effect made it a hard error by wrapping it in [`Failed`](Error::Failed).
    pub(crate) fn is_unhandled(&self) -> bool {
        match self {
            Error::NotHandled { .. } => true,
            Error::Failed(e) => e.downcast_ref::<Error>().is_some_and(Error::is_unhandled),
            _ => false,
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
            Error::TraversalCycle { node } => write!(f, "circularity detected for node {node}"),
            Error::Captive {
                dependency,
                single,
                stored,
                rooted,
            } => {
                let holder = if *rooted { "rooted" } else { "single" };
                if *stored {
                    write!(
                        f,
                        "{dependency} is stored in a context and cannot be injected into {holder} {single}"
                    )
                } else {
                    write!(
                        f,
                        "scoped {dependency} cannot be injected into {holder} {single}"
                    )
                }
            }
            Error::ScopeInactive { dependency } => {
                write!(f, "cannot scope {dependency} to an inactive context")
            }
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
            Error::InvalidFormat { format, reason } => {
                write!(f, "invalid format {format:?}: {reason}")
            }
            Error::InvalidTimespan(text) => write!(
                f,
                "invalid timespan {text:?}: expected [d.]hh:mm[:ss[.fffffffff]]"
            ),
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
            Error::NoSpawner => f.write_str(
                "no `rt::Spawn` service to run an async effect; install `rt::TokioSpawn` \
                 (`tokio` feature) or provide a `dyn Spawn`",
            ),
            Error::EffectDropped => {
                f.write_str("the `rt::Spawn` service dropped an async effect before it finished")
            }
            Error::Timeout { operation, after } => {
                write!(f, "{operation} timed out after {after:?}")
            }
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
            Error::InvalidPrincipal { principal, reason } => {
                write!(f, "invalid principal {principal:?}: {reason}")
            }
            #[cfg(feature = "security")]
            Error::Login(msg) => write!(f, "login: {msg}"),
            #[cfg(feature = "security")]
            Error::LoginFailed(cause) => write!(f, "login failed: {cause}"),
            Error::Failed(e) => write!(f, "{e}"),
            Error::Invalid(msg) => f.write_str(msg),
            Error::Validation(outcome) => write!(f, "{outcome}"),
            Error::Multiple(errors) => {
                for (i, e) in errors.iter().enumerate() {
                    if i > 0 {
                        f.write_str("\n")?;
                    }
                    write!(f, "{e}")?;
                }
                Ok(())
            }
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

/// The outcome of offering a callback to one or more handlers (Go's `HandleResult`):
/// whether it was handled, whether dispatch must stop, and an optional error.
///
/// Every dispatch loop stops when `is_stop() || (is_handled() && !greedy)`, so a
/// handler can stop a greedy dispatch after itself ([`HANDLED_AND_STOP`]) or veto a
/// call without handling it ([`NOT_HANDLED_AND_STOP`]). An error always stops. The
/// handlers of a greedy call overlap when they wait, so one that stops after waiting no
/// longer keeps the next ones from starting.
///
/// Results compare equal when they agree on handled and stop and both have no error,
/// or both have errors that display the same.
///
/// [`HANDLED_AND_STOP`]: HandleResult::HANDLED_AND_STOP
/// [`NOT_HANDLED_AND_STOP`]: HandleResult::NOT_HANDLED_AND_STOP
#[derive(Clone, Debug, Default)]
#[must_use]
pub struct HandleResult {
    handled: bool,
    stop: bool,
    error: Option<Error>,
}

impl HandleResult {
    /// Handled; dispatch goes on if greedy.
    pub const HANDLED: Self = Self::new(true, false);
    /// Handled; dispatch stops even if greedy.
    pub const HANDLED_AND_STOP: Self = Self::new(true, true);
    /// Not handled; dispatch goes on.
    pub const NOT_HANDLED: Self = Self::new(false, false);
    /// Not handled, and dispatch stops: a veto.
    pub const NOT_HANDLED_AND_STOP: Self = Self::new(false, true);

    const fn new(handled: bool, stop: bool) -> Self {
        Self {
            handled,
            stop,
            error: None,
        }
    }

    /// Whether a handler accepted the callback.
    pub fn is_handled(&self) -> bool {
        self.handled
    }

    /// Whether dispatch must stop.
    pub fn is_stop(&self) -> bool {
        self.stop
    }

    /// Whether a handler failed.
    pub fn is_error(&self) -> bool {
        self.error.is_some()
    }

    /// The failure, if any.
    pub fn error(&self) -> Option<&Error> {
        self.error.as_ref()
    }

    /// Takes the failure, if any.
    pub fn into_error(self) -> Option<Error> {
        self.error
    }

    /// This result with `error`, which also stops dispatch (Go's `WithError`).
    pub fn with_error(self, error: Error) -> Self {
        Self {
            handled: self.handled,
            stop: true,
            error: Some(error),
        }
    }

    /// This result without its error; stop is kept.
    pub fn without_error(self) -> Self {
        Self {
            error: None,
            ..self
        }
    }

    /// Handled if either is, stop if either is; the errors combine.
    pub fn or(self, other: HandleResult) -> Self {
        let handled = self.handled || other.handled;
        let stop = self.stop || other.stop;
        Self::combine(handled, stop, self.error, other.error)
    }

    /// Like [`or`](Self::or), but `other` is only evaluated when this result is not
    /// handled; a handled result drops its error (Go's `OrBlock`).
    pub fn or_else(self, other: impl FnOnce() -> HandleResult) -> Self {
        if self.handled {
            return Self::new(true, self.stop);
        }
        let other = other();
        let stop = self.stop || other.stop;
        Self::combine(false, stop, self.error, other.error)
    }

    /// Handled if both are, stop if either is; the errors combine.
    pub fn and(self, other: HandleResult) -> Self {
        let handled = self.handled && other.handled;
        let stop = self.stop || other.stop;
        Self::combine(handled, stop, self.error, other.error)
    }

    /// Unless stopped, [`or`](Self::or) with the result of `block`.
    pub fn then(self, block: impl FnOnce() -> HandleResult) -> Self {
        if self.stop {
            self
        } else {
            self.or(block())
        }
    }

    /// Unless stopped or `condition` is false, [`or`](Self::or) with the result of
    /// `block`.
    pub fn then_if(self, condition: bool, block: impl FnOnce() -> HandleResult) -> Self {
        if self.stop || !condition {
            self
        } else {
            self.or(block())
        }
    }

    /// Unless handled or stopped, the result of `block` (replacing this one).
    pub fn otherwise(self, block: impl FnOnce() -> HandleResult) -> Self {
        if self.handled || self.stop {
            self
        } else {
            block()
        }
    }

    /// Unless stopped, or handled and `condition` is false, [`or`](Self::or) with the
    /// result of `block`.
    pub fn otherwise_if(self, condition: bool, block: impl FnOnce() -> HandleResult) -> Self {
        if self.stop || (self.handled && !condition) {
            self
        } else {
            self.or(block())
        }
    }

    /// This result, also handled if `handled` is true.
    pub fn otherwise_handled_if(self, handled: bool) -> Self {
        let other = Self::new(handled || self.handled, self.stop);
        self.or(other)
    }

    fn combine(handled: bool, stop: bool, e1: Option<Error>, e2: Option<Error>) -> Self {
        let result = Self::new(handled, stop);
        match Error::join(e1.into_iter().chain(e2)) {
            Some(e) => result.with_error(e),
            None => result,
        }
    }

    /// Converts a handler method's `HandleResult` return into a binding outcome: an
    /// error fails the binding, and a stop wraps the outcome in [`Outcome::Stop`].
    ///
    /// [`Outcome::Stop`]: crate::Outcome::Stop
    pub fn into_outcome(self) -> Result<crate::Outcome, Error> {
        if let Some(e) = self.error {
            return Err(e);
        }
        let outcome = if self.handled {
            crate::Outcome::Unit
        } else {
            crate::Outcome::NotHandled
        };
        Ok(if self.stop {
            crate::Outcome::Stop(Box::new(outcome))
        } else {
            outcome
        })
    }
}

impl From<bool> for HandleResult {
    /// [`HANDLED`](Self::HANDLED) or [`NOT_HANDLED`](Self::NOT_HANDLED).
    fn from(handled: bool) -> Self {
        Self::new(handled, false)
    }
}

impl PartialEq for HandleResult {
    fn eq(&self, other: &Self) -> bool {
        self.handled == other.handled
            && self.stop == other.stop
            && match (&self.error, &other.error) {
                (None, None) => true,
                (Some(a), Some(b)) => a.to_string() == b.to_string(),
                _ => false,
            }
    }
}
