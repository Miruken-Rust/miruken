use std::any::{Any, TypeId};
use std::borrow::Cow;
use std::fmt;
use std::sync::{Arc, Mutex, PoisonError};

use crate::constraint::{Constraint, Named};
use crate::{Error, HandleResult, Handles, Instance, Key, PolicyRef, Provides, Variance};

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

    /// The same callback without its results, for one handler of a greedy call. Forks
    /// share the [target](Callback::has_target), so it is still handed out once.
    pub(crate) fn fork(&self) -> Callback<'a> {
        Callback {
            input: self.input,
            attachment: self.attachment,
            target: self.target,
            ..self.detached()
        }
    }

    /// Adds the results of a [`fork`](Self::fork) after those already here.
    pub(crate) fn merge(&mut self, fork: Callback<'_>) {
        self.results.extend(fork.results);
    }

    /// [Merges](Self::merge) the forks, which are in dispatch order, and combines what
    /// their handlers returned.
    pub(crate) fn merge_all(&mut self, offered: Vec<(Callback<'_>, HandleResult)>) -> HandleResult {
        let mut result = HandleResult::NOT_HANDLED;
        for (fork, returned) in offered {
            self.merge(fork);
            result = result.or(returned);
        }
        result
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

    /// Requests only the bindings in `group` (e.g. validation groups), or in any of the
    /// groups if called again; `"*"` requests every group. Bindings without a group don't
    /// match then, and bindings with one match no callback without groups.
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

    /// Every result received, in the order handlers were offered the callback.
    ///
    /// The handlers of a greedy call (`command_all`, `publish`, ..) each answer their own
    /// copy of the callback, so a handler can't rely on finding the results of those before
    /// it here. The sender sees them all.
    pub fn results(&self) -> &[Instance] {
        &self.results
    }

    pub fn into_results(self) -> Vec<Instance> {
        self.results
    }

    /// How many results were received (Go's `ResultCount`). In a handler of a greedy call
    /// it doesn't count those of other handlers: see [`results`](Callback::results).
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

/// Offers a callback to one thing after another, by the rule of every dispatch loop: until
/// a result stops, or is handled and the call isn't `greedy`. Evaluates to the combined
/// [`HandleResult`].
///
/// - `next` returns the next thing to offer the callback to, or `None`. It sees the callback.
/// - `offer` offers it, awaiting what it needs to, and gives a [`HandleResult`].
/// - With `forks`, each gets a [fork](Callback::fork) of the callback, and those that wait
///   overlap (see [`overlap`](crate::rt::overlap)): only a result that is ready at once
///   keeps later ones from starting. The forks are merged in order. It may only be set for
///   a greedy call. A caller that has a single thing to offer the callback to leaves it
///   unset, which costs nothing.
///
/// `offer` is put in an `async move` block, so it should capture only what is `Copy`.
///
/// A macro, because `offer` borrows the callback it is given as well as its surroundings,
/// and a closure returning such a future can't be written as a bound that is also `Send`.
macro_rules! offer_each {
    (
        $cb:expr,
        greedy: $greedy:expr,
        forks: $forks:expr,
        next: |$seen:pat_param| $next:expr,
        offer: |$item:pat_param, $to:ident| $offer:expr $(,)?
    ) => {{
        let cb: &mut $crate::Callback<'_> = $cb;
        let mut next = |$seen: &$crate::Callback<'_>| $next;
        if $forks {
            let offered = {
                let shared: &$crate::Callback<'_> = cb;
                let start = || {
                    let $item = next(shared)?;
                    let mut fork = shared.fork();
                    let offer: $crate::BoxFuture<'_, _> = Box::pin(async move {
                        let result: $crate::HandleResult = {
                            let $to = &mut fork;
                            $offer
                        };
                        (fork, result)
                    });
                    Some(offer)
                };
                $crate::rt::overlap(start, |(_, result)| result.is_stop()).await
            };
            cb.merge_all(offered)
        } else {
            let mut result = $crate::HandleResult::NOT_HANDLED;
            while !(result.is_stop() || (result.is_handled() && !$greedy)) {
                let Some($item) = next(cb) else { break };
                let offered: $crate::HandleResult = {
                    let $to = &mut *cb;
                    $offer
                };
                result = result.or(offered);
            }
            result
        }
    }};
}
pub(crate) use offer_each;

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constraint::Constraint;

    fn values(cb: &Callback<'_>) -> Vec<i32> {
        cb.results_of::<i32>().iter().map(|i| **i).collect()
    }

    #[test]
    fn a_fork_has_everything_but_the_results() {
        let (input, attachment) = (1_i32, String::from("attached"));
        let mut cb = Callback::handles(&input)
            .many()
            .explicit()
            .named("name")
            .group("group")
            .attach(&attachment);
        cb.set_best_effort();
        cb.respond(Instance::new(2_i32));

        let fork = cb.fork();
        assert_eq!((fork.policy(), fork.key()), (cb.policy(), cb.key()));
        assert_eq!(fork.input::<i32>(), Some(&1));
        assert_eq!(fork.attachment::<String>(), Some(&attachment));
        assert_eq!(fork.name_constraint(), Some("name"));
        assert_eq!(fork.groups(), ["group"]);
        assert!(fork.is_many() && fork.is_explicit() && fork.best_effort);
        assert!(!fork.has_target());
        assert_eq!(fork.result_count(), 0);
        assert_eq!(values(&cb), [2]);
    }

    #[test]
    fn a_constraint_added_to_a_fork_stays_there() {
        let cb = Callback::handles(&1_i32);
        let mut fork = cb.fork();
        let constraint: Arc<dyn Constraint> = Arc::new(Named::new("fork"));
        fork.push_constraint(constraint);
        assert!(cb.constraints().is_empty());
    }

    #[test]
    fn forks_share_the_target() {
        let mut value = 1_i32;
        let slot = Target::new(&mut value);
        let cb = Callback::handles(&()).into_target(&slot);
        let (first, second) = (cb.fork(), cb.fork());
        assert!(first.has_target() && second.has_target());
        assert!(first.take_target::<i32>().is_some());
        assert!(second.take_target::<i32>().is_none());
        assert!(cb.take_target::<i32>().is_none());
    }

    #[test]
    fn merging_keeps_the_order_of_the_forks() {
        let mut cb = Callback::handles(&()).many();
        cb.respond(Instance::new(1_i32));
        let (mut first, mut second) = (cb.fork(), cb.fork());
        // Answered out of order.
        second.respond(Instance::new(4_i32));
        first.respond(Instance::new(2_i32));
        first.respond(Instance::new(3_i32));
        let result = cb.merge_all(vec![
            (first, HandleResult::HANDLED),
            (second, HandleResult::NOT_HANDLED_AND_STOP),
        ]);
        assert_eq!(values(&cb), [1, 2, 3, 4]);
        assert_eq!(result, HandleResult::HANDLED_AND_STOP);
    }

    #[test]
    fn merging_nothing_is_not_handled() {
        let mut cb = Callback::handles(&());
        assert_eq!(cb.merge_all(Vec::new()), HandleResult::NOT_HANDLED);
    }
}
