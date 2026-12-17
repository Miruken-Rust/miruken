//! Constraints (Go's `constraint.go`, `constraint/` and `provides/for.go`): conditions
//! that decide whether a binding may answer a callback, beyond its policy and key.
//!
//! Bindings **declare** constraints and callbacks **require** them:
//!
//! - on a binding: `#[provides(named = "local")]`, `#[provides(meta(job = "Doctor"))]`,
//!   `#[provides(qualifier = Programmer)]`, `#[provides(for_type = Parent)]`,
//!   `#[provides(for_graph = Parent)]`, `#[provides(constraint = expr)]` (also on
//!   `#[constructor]`, `#[handles]` and the policy attributes), or
//!   [`Binding::constraint`](crate::Binding::constraint) by hand;
//! - on a callback: [`Composer::with_constraint`](crate::Composer::with_constraint),
//!   the parameter attributes `#[named("..")]` and `#[constraint(expr)]`,
//!   [`Composer::resolve_named`](crate::Composer::resolve_named), or
//!   [`Callback::constrain`](crate::Callback::constrain).
//!
//! A binding answers a callback when (Go's `constraintFilter`):
//!
//! - the callback requires nothing: each of the binding's [implied](Constraint::implied)
//!   constraints is satisfied by the [`HandleContext`] alone, and none of the others
//!   is [required](Constraint::required);
//! - the callback requires something: the binding has constraints, every required
//!   constraint is satisfied by one of the binding's non-implied constraints, every
//!   implied one is satisfied, and every required one matched a callback constraint;
//! - the callback requests [groups](crate::Callback::group): the binding also has a
//!   [`Group`] with one of them.
//!
//! ```
//! use std::sync::Arc;
//! use miruken::constraint::Named;
//! use miruken::{block_on, handler, Setup};
//!
//! trait Settings: Send + Sync {
//!     fn url(&self) -> &'static str;
//! }
//!
//! #[derive(Default)]
//! struct Local;
//! impl Settings for Local {
//!     fn url(&self) -> &'static str { "http://localhost" }
//! }
//! #[handler(implements(dyn Settings))]
//! impl Local {
//!     #[constructor(named = "local")]
//!     fn new() -> Self { Local }
//! }
//!
//! #[derive(Default)]
//! struct Remote;
//! impl Settings for Remote {
//!     fn url(&self) -> &'static str { "https://remote" }
//! }
//! #[handler(implements(dyn Settings))]
//! impl Remote {
//!     #[constructor(named = "remote")]
//!     fn new() -> Self { Remote }
//! }
//!
//! let ctx = Setup::new().handler::<Local>().handler::<Remote>().build();
//! let remote = block_on(ctx.with_constraint(Named::new("remote")).require::<dyn Settings>())?;
//! assert_eq!(remote.url(), "https://remote");
//! assert_eq!(block_on(ctx.resolve_all::<dyn Settings>())?.len(), 2);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::any::{type_name, Any};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use crate::{HandleContext, Key, Provides};

/// A condition on which bindings may answer a callback (Go's `Constraint`).
///
/// Implement it for your own constraints; [`satisfies`](Constraint::satisfies)
/// usually downcasts the required constraint with
/// [`downcast_ref`](trait.Constraint.html#method.downcast_ref).
pub trait Constraint: Any + fmt::Debug + Send + Sync {
    /// Whether a binding declaring it rejects callbacks that don't require a matching
    /// constraint. Default `false`.
    fn required(&self) -> bool {
        false
    }

    /// Whether it is checked against the [`HandleContext`] alone (with `required`
    /// `None`) rather than against what the callback requires. Default `false`.
    fn implied(&self) -> bool {
        false
    }

    /// Whether this binding constraint satisfies `required`, a constraint the
    /// callback requires; `None` for an [implied](Constraint::implied) check.
    fn satisfies(&self, required: Option<&dyn Constraint>, ctx: &HandleContext<'_>) -> bool;
}

impl dyn Constraint {
    /// The constraint as a `C`, if it is one.
    pub fn downcast_ref<C: Constraint>(&self) -> Option<&C> {
        (self as &dyn Any).downcast_ref::<C>()
    }

    /// Whether the constraint is a `C`.
    pub fn is<C: Constraint>(&self) -> bool {
        (self as &dyn Any).is::<C>()
    }
}

/// The first constraint of type `C` (Go's `constraint.First`).
pub fn first<C: Constraint>(constraints: &[Arc<dyn Constraint>]) -> Option<&C> {
    constraints.iter().find_map(|c| c.downcast_ref::<C>())
}

/// Go's `constraintFilter`: whether a binding declaring `constraints` may answer the
/// callback in `ctx`.
pub(crate) fn check(constraints: &[Arc<dyn Constraint>], ctx: &HandleContext<'_>) -> bool {
    if !ctx.callback().groups().is_empty() && first::<Group>(constraints).is_none() {
        // The callback requests groups and the binding is in none. Whether a binding's
        // group is one of them is its `Group`'s own (implied) check.
        return false;
    }
    let required = ctx.callback().constraints();
    if required.is_empty() {
        // The binding's implied constraints must hold, and none may be required.
        return constraints.iter().all(|c| {
            if c.implied() {
                c.satisfies(None, ctx)
            } else {
                !c.required()
            }
        });
    }
    if constraints.is_empty() {
        // The callback requires something the binding doesn't declare.
        return false;
    }
    let mut matched = vec![false; constraints.len()];
    for rc in required {
        let found = constraints
            .iter()
            .position(|c| !c.implied() && c.satisfies(Some(&**rc), ctx));
        match found {
            Some(i) => matched[i] = true,
            None => return false,
        }
    }
    constraints.iter().zip(matched).all(|(c, matched)| {
        if c.implied() {
            c.satisfies(None, ctx)
        } else {
            !c.required() || matched
        }
    })
}

/// Matches by name (Go's `Named`): `#[provides(named = "local")]` on a binding,
/// `#[named("local")]` on a parameter, [`Composer::resolve_named`](crate::Composer::resolve_named).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Named(Cow<'static, str>);

impl Named {
    pub fn new(name: impl Into<Cow<'static, str>>) -> Self {
        Named(name.into())
    }

    pub fn name(&self) -> &str {
        &self.0
    }
}

impl Constraint for Named {
    fn satisfies(&self, required: Option<&dyn Constraint>, _ctx: &HandleContext<'_>) -> bool {
        required
            .and_then(|r| r.downcast_ref::<Named>())
            .is_some_and(|r| r == self)
    }
}

/// Matches key/value pairs (Go's `Metadata`): `#[provides(meta(job = "Doctor"))]` on a
/// binding; a callback requiring the same pairs matches it.
///
/// ```
/// use miruken::constraint::Metadata;
///
/// let doctor = Metadata::new().with("job", "Doctor");
/// assert_eq!(doctor.get("job"), Some("Doctor"));
/// ```
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Metadata(BTreeMap<Cow<'static, str>, Cow<'static, str>>);

impl Metadata {
    pub fn new() -> Self {
        Self::default()
    }

    /// This metadata with `key` set to `value`.
    pub fn with(
        mut self,
        key: impl Into<Cow<'static, str>>,
        value: impl Into<Cow<'static, str>>,
    ) -> Self {
        self.0.insert(key.into(), value.into());
        self
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(|v| &**v)
    }

    /// Every pair, ordered by key.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(k, v)| (&**k, &**v))
    }
}

impl<K, V> FromIterator<(K, V)> for Metadata
where
    K: Into<Cow<'static, str>>,
    V: Into<Cow<'static, str>>,
{
    fn from_iter<I: IntoIterator<Item = (K, V)>>(iter: I) -> Self {
        Metadata(
            iter.into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        )
    }
}

impl Constraint for Metadata {
    fn satisfies(&self, required: Option<&dyn Constraint>, _ctx: &HandleContext<'_>) -> bool {
        required
            .and_then(|r| r.downcast_ref::<Metadata>())
            .is_some_and(|r| r == self)
    }
}

/// Matches a marker type (Go's `Qualifier[T]`): `#[provides(qualifier = Fast)]` on a
/// binding; a callback requiring `Qualifier::<Fast>::new()` matches it.
pub struct Qualifier<Q: ?Sized>(PhantomData<fn() -> Box<Q>>);

impl<Q: ?Sized + 'static> Qualifier<Q> {
    pub const fn new() -> Self {
        Qualifier(PhantomData)
    }
}

impl<Q: ?Sized + 'static> Default for Qualifier<Q> {
    fn default() -> Self {
        Self::new()
    }
}

impl<Q: ?Sized + 'static> Clone for Qualifier<Q> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<Q: ?Sized + 'static> Copy for Qualifier<Q> {}

impl<Q: ?Sized + 'static> fmt::Debug for Qualifier<Q> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Qualifier<{}>", type_name::<Q>())
    }
}

impl<Q: ?Sized + 'static> Constraint for Qualifier<Q> {
    fn satisfies(&self, required: Option<&dyn Constraint>, _ctx: &HandleContext<'_>) -> bool {
        required.is_some_and(|r| r.is::<Qualifier<Q>>())
    }
}

/// The groups a binding belongs to (Go's `validates.Group`): `group = ".."` on a
/// binding. Required and implied: it matches only callbacks requesting one of its
/// groups, or `"*"`, with [`Callback::group`](crate::Callback::group). A binding in group
/// `"*"` is in every group. A callback that requests groups skips bindings without one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Group(Vec<Cow<'static, str>>);

impl Group {
    pub fn new(group: impl Into<Cow<'static, str>>) -> Self {
        Group(vec![group.into()])
    }

    /// Adds `group` (Go's `Group.Merge`).
    pub(crate) fn add(&mut self, group: Cow<'static, str>) {
        if !self.0.contains(&group) {
            self.0.push(group);
        }
    }

    pub fn groups(&self) -> &[Cow<'static, str>] {
        &self.0
    }
}

impl Constraint for Group {
    fn required(&self) -> bool {
        true
    }

    fn implied(&self) -> bool {
        true
    }

    fn satisfies(&self, required: Option<&dyn Constraint>, ctx: &HandleContext<'_>) -> bool {
        let in_every_group = self.0.iter().any(|g| g == "*");
        required.is_none()
            && ctx
                .callback()
                .groups()
                .iter()
                .any(|g| in_every_group || g == "*" || self.0.contains(g))
    }
}

/// A provider that applies only to the dependencies of a `P` (Go's `provides.For[P]`):
/// `#[provides(for_type = P)]`. Implied and required.
///
/// "Dependencies of a `P`" means the resolution that asked for the value is resolving
/// a `P` right now: the requested key, the type a provider method returns, or the
/// handler a constructor builds, including the traits it declares with
/// `#[handler(implements(..))]`. Other callbacks than [`Provides`] always satisfy it.
pub struct For<P: ?Sized>(PhantomData<fn() -> Box<P>>);

impl<P: ?Sized + 'static> For<P> {
    pub const fn new() -> Self {
        For(PhantomData)
    }
}

impl<P: ?Sized + 'static> Default for For<P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<P: ?Sized + 'static> fmt::Debug for For<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "For<{}>", type_name::<P>())
    }
}

impl<P: ?Sized + 'static> Constraint for For<P> {
    fn required(&self) -> bool {
        true
    }

    fn implied(&self) -> bool {
        true
    }

    fn satisfies(&self, required: Option<&dyn Constraint>, ctx: &HandleContext<'_>) -> bool {
        required.is_none()
            && (!ctx.policy().is::<Provides>()
                || ctx.composer().resolving_for(&Key::of::<P>(), false))
    }
}

/// Like [`For`], but `P` may be anywhere up the resolution chain (Go's
/// `provides.ForGraph[P]`): `#[provides(for_graph = P)]`.
pub struct ForGraph<P: ?Sized>(PhantomData<fn() -> Box<P>>);

impl<P: ?Sized + 'static> ForGraph<P> {
    pub const fn new() -> Self {
        ForGraph(PhantomData)
    }
}

impl<P: ?Sized + 'static> Default for ForGraph<P> {
    fn default() -> Self {
        Self::new()
    }
}

impl<P: ?Sized + 'static> fmt::Debug for ForGraph<P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ForGraph<{}>", type_name::<P>())
    }
}

impl<P: ?Sized + 'static> Constraint for ForGraph<P> {
    fn required(&self) -> bool {
        true
    }

    fn implied(&self) -> bool {
        true
    }

    fn satisfies(&self, required: Option<&dyn Constraint>, ctx: &HandleContext<'_>) -> bool {
        required.is_none()
            && (!ctx.policy().is::<Provides>()
                || ctx.composer().resolving_for(&Key::of::<P>(), true))
    }
}
