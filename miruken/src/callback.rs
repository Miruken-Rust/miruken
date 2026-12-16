use std::any::{Any, TypeId};
use std::borrow::Cow;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use crate::constraint::{Constraint, Named};
use crate::{Error, Handles, Instance, Key, PolicyRef, Provides, Variance};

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

/// A message travelling through the handler graph (Go's `Callback`).
///
/// The typed methods on [`Composer`](crate::Composer) (`command`, `request`,
/// `resolve`, ..) build and send callbacks for you. To send any callback yourself,
/// build one with [`Callback::builder`] (or a shorthand such as
/// [`Callback::handles`]), offer it with [`Composer::handle`](crate::Composer::handle)
/// and read what handlers answered with [`result`](Callback::result) or
/// [`results`](Callback::results):
///
/// ```
/// use miruken::{block_on, handles, Callback, Handles, Key, PolicyRef, Setup};
///
/// struct Ping;
///
/// #[handles]
/// fn ping(_ping: &Ping) -> &'static str {
///     "pong"
/// }
///
/// let ctx = Setup::new().handler::<ping>().build();
/// let mut cb = Callback::builder(PolicyRef::of::<Handles>(), Key::of::<Ping>())
///     .input(&Ping)
///     .build();
/// let result = block_on(ctx.handle(&mut cb, false));
/// assert!(result.is_handled());
/// assert_eq!(cb.result::<&str>().as_deref(), Some(&"pong"));
/// ```
pub struct Callback<'a> {
    policy: PolicyRef,
    key: Key,
    input: Option<&'a (dyn Any + Send + Sync + 'static)>,
    many: bool,
    /// What a binding must satisfy to answer (Go's `Callback.Constraints`).
    constraints: Vec<Arc<dyn Constraint>>,
    groups: Vec<Cow<'static, str>>,
    attachment: Option<&'a (dyn Any + Send + Sync + 'static)>,
    /// Handler instances don't answer for their own type (Go's `provides.Explicit`):
    /// set on the resolution inference sends for a handler type.
    explicit: bool,
    /// The call is best effort: a binding that fails because nothing handled a message it
    /// sent in turn is skipped.
    best_effort: bool,
    /// The value to fill in place ([`Composer::map_into`](crate::Composer::map_into)),
    /// handed once to the first binding that asks for it.
    target: Option<&'a (dyn TargetSlot + 'a)>,
    results: Vec<Instance>,
}

/// A one-shot `&mut` target carried by a callback (Go's `maps.Into` target).
pub(crate) trait TargetSlot: Send + Sync {
    /// The target, if it is a `ty` and no binding took it yet. The `&mut` is moved
    /// out of the slot, so it is handed out at most once: no two borrows alias.
    #[allow(clippy::mut_from_ref)]
    fn take(&self, ty: TypeId) -> Option<&mut (dyn Any + Send)>;
}

/// The [`TargetSlot`] for a `&mut T`.
pub(crate) struct Target<'t>(Mutex<Option<&'t mut (dyn Any + Send)>>);

impl<'t> Target<'t> {
    pub(crate) fn new(target: &'t mut (dyn Any + Send)) -> Self {
        Target(Mutex::new(Some(target)))
    }

    /// The target, unless a binding took it.
    pub(crate) fn into_inner(self) -> Option<&'t mut (dyn Any + Send)> {
        self.0.into_inner().unwrap_or_else(PoisonError::into_inner)
    }
}

impl TargetSlot for Target<'_> {
    #[allow(clippy::mut_from_ref)]
    fn take(&self, ty: TypeId) -> Option<&mut (dyn Any + Send)> {
        let mut slot = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match slot.as_deref() {
            Some(target) if (*target).type_id() == ty => slot.take(),
            _ => None,
        }
    }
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
            constraints: Vec::new(),
            groups: Vec::new(),
            attachment: None,
            explicit: false,
            best_effort: false,
            target: None,
            results: Vec::new(),
        }
    }

    /// A builder for a callback of any `policy` matched by `key`: add an input,
    /// `many`, `named`, groups and an attachment, then [`build`](CallbackBuilder::build).
    pub fn builder(policy: PolicyRef, key: Key) -> CallbackBuilder<'a> {
        CallbackBuilder {
            callback: Callback::new(policy, key),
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
            constraints: Vec::new(),
            groups: Vec::new(),
            attachment: None,
            explicit: false,
            best_effort: false,
            target: None,
            results: Vec::new(),
        }
    }

    /// A copy without what the callback borrows (input, attachment, target) and
    /// without results, for work that outlives the call.
    pub(crate) fn detached(&self) -> Callback<'static> {
        Callback {
            many: self.many,
            constraints: self.constraints.clone(),
            groups: self.groups.clone(),
            explicit: self.explicit,
            best_effort: self.best_effort,
            ..Callback::new(self.policy, self.key.clone())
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

    /// Marks the call as [best effort](crate::Composer::best_effort).
    pub(crate) fn set_best_effort(&mut self) {
        self.best_effort = true;
    }

    /// Whether a binding failing with `error` is skipped, so dispatch goes on: a soft
    /// error or, in a best-effort call, any unhandled message.
    pub(crate) fn skips(&self, error: &Error) -> bool {
        error.is_soft() || (self.best_effort && error.is_unhandled())
    }

    /// Only bindings carrying the same `named` constraint will match (requires
    /// [`Named`]).
    pub fn named(self, name: impl Into<Cow<'static, str>>) -> Self {
        self.constrain(Named::new(name))
    }

    /// Requires `constraint`: only bindings declaring a constraint that satisfies it
    /// will match (Go's `WithConstraints`). See [`mod@crate::constraint`].
    pub fn constrain(self, constraint: impl Constraint) -> Self {
        self.constrain_shared(Arc::new(constraint))
    }

    /// Like [`constrain`](Callback::constrain) for a shared constraint.
    pub fn constrain_shared(mut self, constraint: Arc<dyn Constraint>) -> Self {
        self.constraints.push(constraint);
        self
    }

    pub(crate) fn push_constraint(&mut self, constraint: Arc<dyn Constraint>) {
        self.constraints.push(constraint);
    }

    /// The constraints the callback requires.
    pub fn constraints(&self) -> &[Arc<dyn Constraint>] {
        &self.constraints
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

    /// Carries `target` for a binding to fill in place (`&mut T` on a `#[maps]` method).
    pub(crate) fn into_target(mut self, target: &'a (dyn TargetSlot + 'a)) -> Self {
        self.target = Some(target);
        self
    }

    /// The target to fill in place, if the callback carries one that is a `T` and no
    /// binding took it yet ([`Composer::map_into`](crate::Composer::map_into)). The
    /// first call that succeeds takes it: only one binding can fill the target.
    pub fn take_target<T: Any + Send>(&self) -> Option<&'a mut T> {
        self.target?
            .take(TypeId::of::<T>())
            .and_then(|t| (t as &mut dyn Any).downcast_mut())
    }

    /// Whether the callback carries a target to fill in place.
    pub fn has_target(&self) -> bool {
        self.target.is_some()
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

    /// The name a [`Named`] constraint requires, if any.
    pub fn name_constraint(&self) -> Option<&str> {
        crate::constraint::first::<Named>(&self.constraints).map(Named::name)
    }

    pub fn input<T: Any>(&self) -> Option<&'a T> {
        self.input.and_then(|i| (i as &dyn Any).downcast_ref())
    }

    pub fn input_any(&self) -> Option<&'a (dyn Any + Send + Sync + 'static)> {
        self.input
    }

    /// Every result received, in the order handlers answered.
    pub fn results(&self) -> &[Instance] {
        &self.results
    }

    pub fn into_results(self) -> Vec<Instance> {
        self.results
    }

    /// How many results were received (Go's `ResultCount`).
    pub fn result_count(&self) -> usize {
        self.results.len()
    }

    /// The first result, if it is a `T` (Go's `Result(false)`). A result of another
    /// type gives `None`.
    pub fn result<T: ?Sized + Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        self.results.first().and_then(Instance::get::<T>)
    }

    /// Every result that is a `T`, in order (Go's `Result(true)`); results of other
    /// types are skipped.
    pub fn results_of<T: ?Sized + Send + Sync + 'static>(&self) -> Vec<Arc<T>> {
        self.results.iter().filter_map(Instance::get::<T>).collect()
    }

    /// Adds a result directly (for hand-written [`Handler`](crate::Handler)s; Go's
    /// `AddResult`). Unlike [`receive`](Callback::receive) it ignores `many`.
    pub fn respond(&mut self, result: Instance) {
        self.results.push(result);
    }

    /// Records a binding's outcome as dispatch does (Go's `ReceiveResult`) and
    /// returns whether it counts as handled:
    ///
    /// - [`Outcome::Value`] adds the value;
    /// - [`Outcome::Many`] adds every value when the callback is
    ///   [`many`](Callback::many), otherwise only the first;
    /// - [`Outcome::Unit`] adds nothing and counts as handled only for a
    ///   contravariant policy (a command) or a callback with a
    ///   [target](Callback::has_target) (a binding filled it);
    /// - [`Outcome::Stop`] records its inner outcome.
    pub fn receive(&mut self, outcome: Outcome) -> bool {
        match outcome {
            Outcome::NotHandled => false,
            Outcome::Stop(inner) => self.receive(*inner),
            Outcome::Unit => {
                self.policy.variance() == Variance::Contravariant || self.target.is_some()
            }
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

/// Builds a [`Callback`]: [`Callback::builder`].
#[must_use]
pub struct CallbackBuilder<'a> {
    callback: Callback<'a>,
}

impl<'a> CallbackBuilder<'a> {
    /// The input handlers receive (a command, a request, the value to map, ..).
    /// Its type should be what the key describes.
    pub fn input<C: Any + Send + Sync>(mut self, input: &'a C) -> Self {
        self.callback.input = Some(input);
        self
    }

    /// Like [`input`](CallbackBuilder::input) for an input whose type is erased.
    pub fn input_any(mut self, input: &'a (dyn Any + Send + Sync + 'static)) -> Self {
        self.callback.input = Some(input);
        self
    }

    /// See [`Callback::many`].
    pub fn many(mut self) -> Self {
        self.callback.many = true;
        self
    }

    /// See [`Callback::named`].
    pub fn named(mut self, name: impl Into<Cow<'static, str>>) -> Self {
        self.callback = self.callback.named(name);
        self
    }

    /// See [`Callback::constrain`].
    pub fn constraint(mut self, constraint: impl Constraint) -> Self {
        self.callback = self.callback.constrain(constraint);
        self
    }

    /// See [`Callback::group`].
    pub fn group(mut self, group: impl Into<Cow<'static, str>>) -> Self {
        self.callback = self.callback.group(group);
        self
    }

    /// See [`Callback::attach`].
    pub fn attach<T: Any + Send + Sync>(mut self, attachment: &'a T) -> Self {
        self.callback = self.callback.attach(attachment);
        self
    }

    pub fn build(self) -> Callback<'a> {
        self.callback
    }
}

impl fmt::Debug for CallbackBuilder<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("CallbackBuilder")
            .field(&self.callback)
            .finish()
    }
}

impl fmt::Debug for Callback<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}({})", self.policy, self.key)?;
        for c in &self.constraints {
            match c.downcast_ref::<Named>() {
                Some(n) => write!(f, "[named {:?}]", n.name())?,
                None => write!(f, "[{c:?}]")?,
            }
        }
        Ok(())
    }
}
