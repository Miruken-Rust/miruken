use std::any::Any;
use std::borrow::Cow;
use std::fmt;

use crate::{Handles, Instance, Key, PolicyRef, Provides, Variance};

/// What a binding produced.
#[derive(Clone, Debug)]
pub enum Outcome {
    NotHandled,
    /// Handled without a value (a command).
    Unit,
    Value(Instance),
    Many(Vec<Instance>),
    /// The inner outcome, after which dispatch stops even if greedy: a handler
    /// method returned [`HandleResult::HANDLED_AND_STOP`] or
    /// [`HandleResult::NOT_HANDLED_AND_STOP`]. Filters pass it through.
    ///
    /// [`HandleResult::HANDLED_AND_STOP`]: crate::HandleResult::HANDLED_AND_STOP
    /// [`HandleResult::NOT_HANDLED_AND_STOP`]: crate::HandleResult::NOT_HANDLED_AND_STOP
    Stop(Box<Outcome>),
}

impl Outcome {
    pub fn is_handled(&self) -> bool {
        match self {
            Outcome::NotHandled => false,
            Outcome::Stop(inner) => inner.is_handled(),
            _ => true,
        }
    }

    /// Whether dispatch stops after this outcome.
    pub fn is_stop(&self) -> bool {
        matches!(self, Outcome::Stop(_))
    }

    /// The outcome without its stop marker, and whether it had one.
    pub fn into_parts(self) -> (Outcome, bool) {
        match self {
            Outcome::Stop(inner) => (inner.into_parts().0, true),
            other => (other, false),
        }
    }
}

/// A message travelling through the handler graph.
pub struct Callback<'a> {
    policy: PolicyRef,
    key: Key,
    input: Option<&'a (dyn Any + Send + Sync + 'static)>,
    many: bool,
    named: Option<Cow<'static, str>>,
    groups: Vec<Cow<'static, str>>,
    attachment: Option<&'a (dyn Any + Send + Sync + 'static)>,
    /// Handler instances don't answer for their own type (Go's `provides.Explicit`):
    /// set on the resolution inference sends for a handler type.
    explicit: bool,
    results: Vec<Instance>,
}

impl<'a> Callback<'a> {
    /// A callback asking for `input` to be handled. Messages are `Send + Sync` so
    /// handlers can hold them across `.await`.
    pub fn handles<C: Any + Send + Sync>(input: &'a C) -> Self {
        Self::with_input(PolicyRef::of::<Handles>(), Key::of::<C>(), input)
    }

    /// A callback for any policy carrying `input`, matched by `key`.
    pub fn with_input<C: Any + Send + Sync>(policy: PolicyRef, key: Key, input: &'a C) -> Self {
        Self::with_input_any(policy, key, input)
    }

    /// Like [`with_input`](Callback::with_input) for an input whose type is erased;
    /// `key` should describe its concrete type.
    pub fn with_input_any(
        policy: PolicyRef,
        key: Key,
        input: &'a (dyn Any + Send + Sync + 'static),
    ) -> Self {
        Callback {
            policy,
            key,
            input: Some(input),
            many: false,
            named: None,
            groups: Vec::new(),
            attachment: None,
            explicit: false,
            results: Vec::new(),
        }
    }

    /// A callback asking for something matching `key` to be provided.
    pub fn provides(key: Key) -> Self {
        Self::new(PolicyRef::of::<Provides>(), key)
    }

    /// A callback for any policy without input, matched by `key`.
    pub fn new(policy: PolicyRef, key: Key) -> Self {
        Callback {
            policy,
            key,
            input: None,
            many: false,
            named: None,
            groups: Vec::new(),
            attachment: None,
            explicit: false,
            results: Vec::new(),
        }
    }

    /// Collect every result instead of stopping at the first.
    pub fn many(mut self) -> Self {
        self.many = true;
        self
    }

    /// Registered handler instances don't answer for their own type, only bindings
    /// that construct or provide it do (Go's `provides.Explicit`).
    pub(crate) fn explicit(mut self) -> Self {
        self.explicit = true;
        self
    }

    pub(crate) fn is_explicit(&self) -> bool {
        self.explicit
    }

    /// Only bindings carrying the same `named` constraint will match.
    pub fn named(mut self, name: impl Into<Cow<'static, str>>) -> Self {
        self.named = Some(name.into());
        self
    }

    /// Requests bindings in `group` (e.g. validation groups). Bindings declaring
    /// groups only match callbacks requesting one of them, or `"*"`; bindings without
    /// groups always match.
    pub fn group(mut self, group: impl Into<Cow<'static, str>>) -> Self {
        self.groups.push(group.into());
        self
    }

    pub fn groups(&self) -> &[Cow<'static, str>] {
        &self.groups
    }

    /// Extra context handler methods receive as a `&T` parameter after the input
    /// (the validation state for `#[validates]`, for example).
    pub fn attach<T: Any + Send + Sync>(mut self, attachment: &'a T) -> Self {
        self.attachment = Some(attachment);
        self
    }

    pub fn attachment<T: Any>(&self) -> Option<&'a T> {
        self.attachment.and_then(|a| (a as &dyn Any).downcast_ref())
    }

    pub fn policy(&self) -> PolicyRef {
        self.policy
    }

    pub fn key(&self) -> &Key {
        &self.key
    }

    pub fn is_many(&self) -> bool {
        self.many
    }

    pub fn name_constraint(&self) -> Option<&str> {
        self.named.as_deref()
    }

    pub fn input<T: Any>(&self) -> Option<&'a T> {
        self.input.and_then(|i| (i as &dyn Any).downcast_ref())
    }

    pub fn input_any(&self) -> Option<&'a (dyn Any + Send + Sync + 'static)> {
        self.input
    }

    pub fn results(&self) -> &[Instance] {
        &self.results
    }

    pub fn into_results(self) -> Vec<Instance> {
        self.results
    }

    /// Adds a result directly (for hand-written [`Handler`](crate::Handler)s).
    pub fn respond(&mut self, result: Instance) {
        self.results.push(result);
    }

    /// Records a binding's outcome; returns whether it counts as handled.
    pub(crate) fn receive(&mut self, outcome: Outcome) -> bool {
        match outcome {
            Outcome::NotHandled => false,
            Outcome::Stop(inner) => self.receive(*inner),
            Outcome::Unit => self.policy.variance() == Variance::Contravariant,
            Outcome::Value(i) => {
                self.results.push(i);
                true
            }
            Outcome::Many(values) => {
                let mut any = false;
                for value in values {
                    self.results.push(value);
                    any = true;
                    if !self.many {
                        break;
                    }
                }
                any
            }
        }
    }
}

impl fmt::Debug for Callback<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}({})", self.policy, self.key)?;
        if let Some(n) = &self.named {
            write!(f, "[named {n:?}]")?;
        }
        Ok(())
    }
}
