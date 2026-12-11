//! Declared assignability (Go's `covar.go`, `contravar.go`): see [`Upcast`].

use std::any::{type_name, Any, TypeId};
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use crate::{Instance, Key, Outcome, Variance};

type RefFn<T> =
    Box<dyn for<'a> Fn(&'a (dyn Any + Send + Sync)) -> Option<&'a T> + Send + Sync + 'static>;

/// The reference cast of an [`Upcast`] to `T`, stored erased.
struct RefCast<T: ?Sized + 'static>(RefFn<T>);

type ArcFn = Arc<dyn Fn(&Instance) -> Option<Instance> + Send + Sync>;

/// Declares that a concrete type `C` can be used where `T` (a trait object such as
/// `dyn Event`) is expected: Go's `AssignableTo`, declared once.
///
/// It holds both casts Rust needs: a reference cast for handler inputs
/// (`&C` → `&T`) and an `Arc` cast for provided values (`Arc<C>` → `Arc<T>`). Both
/// are usually the identity, written `|c| c`, which Rust coerces; the
/// [`upcast!`](macro@crate::upcast) macro writes them for you.
///
///
/// Go matches keys by assignability: a handler for an interface receives every
/// message implementing it (contravariance), and a request for an interface finds
/// every provider of an implementing type (covariance). Rust can't ask at runtime
/// whether a type implements a trait, so the relationship is declared once, as an
/// [`Upcast`] from a concrete type to a trait object:
///
/// - `#[derive(Implements)] #[implements(dyn Event)]` on the type, registered with
///   [`Setup::implements`](crate::Setup::implements) (or found by
///   [`Setup::discover`](crate::Setup::discover));
/// - [`Setup::assignable`](crate::Setup::assignable) with [`Upcast::new`] (or the
///   [`upcast!`](macro@crate::upcast) macro) for types you don't own.
///
/// A context built from that [`Setup`](crate::Setup) then:
///
/// - offers a `Created` command to `#[handles] fn f(e: &dyn Event)`, which receives
///   the command as a `&dyn Event`;
/// - answers `resolve::<dyn Event>()` with every provider of a declared implementor
///   (`#[provides] fn created() -> Created`), upcast to `Arc<dyn Event>`;
/// - answers it with values stored in a context ([`Context::store`](crate::Context::store))
///   or put in a layer ([`Composer::with`](crate::Composer::with)) whose type declares
///   `dyn Event` (Go's implied resolution).
///
/// ```
/// use std::sync::Arc;
/// use miruken::{block_on, handles, Implements, Setup};
///
/// trait Event: Send + Sync {
///     fn name(&self) -> &str;
/// }
///
/// #[derive(Implements)]
/// #[implements(dyn Event)]
/// struct Created;
///
/// impl Event for Created {
///     fn name(&self) -> &str {
///         "created"
///     }
/// }
///
/// #[handles]
/// fn audit(event: &dyn Event) -> String {
///     format!("audited {}", event.name())
/// }
///
/// let ctx = Setup::new().implements::<Created>().handler::<audit>().build();
/// let reply: String = block_on(ctx.request(&Created))?;
/// assert_eq!(reply, "audited created");
///
/// ctx.store(Created);
/// let event: Arc<dyn Event> = block_on(ctx.resolve::<dyn Event>())?.unwrap();
/// assert_eq!(event.name(), "created");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone)]
pub struct Upcast {
    from: Key,
    to: Key,
    by_ref: Arc<dyn Any + Send + Sync>,
    by_arc: ArcFn,
}

impl Upcast {
    /// `C` is assignable to `T`, through `by_ref` and `by_arc`:
    ///
    /// ```
    /// use std::sync::Arc;
    /// use miruken::Upcast;
    ///
    /// trait Event: Send + Sync {}
    /// struct Created;
    /// impl Event for Created {}
    ///
    /// let upcast = Upcast::new::<Created, dyn Event>(|c| c, |c| c);
    /// ```
    pub fn new<C, T>(by_ref: fn(&C) -> &T, by_arc: fn(Arc<C>) -> Arc<T>) -> Self
    where
        C: Any + Send + Sync,
        T: ?Sized + Send + Sync + 'static,
    {
        let cast: RefFn<T> = Box::new(move |input| input.downcast_ref::<C>().map(by_ref));
        Upcast {
            from: Key::of::<C>(),
            to: Key::of::<T>(),
            by_ref: Arc::new(RefCast(cast)),
            by_arc: Arc::new(move |instance| {
                instance.get::<C>().map(|c| Instance::of::<T>(by_arc(c)))
            }),
        }
    }

    /// The concrete type.
    pub fn from(&self) -> &Key {
        &self.from
    }

    /// The type it is assignable to.
    pub fn to(&self) -> &Key {
        &self.to
    }
}

impl fmt::Debug for Upcast {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Upcast({} -> {})", self.from, self.to)
    }
}

/// Writes an [`Upcast`] whose casts are the identity: `upcast!(Created => dyn Event)`
/// is `Upcast::new::<Created, dyn Event>(|c| c, |c| c)`.
#[macro_export]
macro_rules! upcast {
    ($from:ty => $to:ty) => {
        $crate::Upcast::new::<$from, $to>(|c| c, |c| c)
    };
}

/// A type declaring the trait objects it can be used as: implemented by
/// `#[derive(Implements)]` with `#[implements(dyn Trait, ..)]`, and registered with
/// [`Setup::implements`](crate::Setup::implements).
pub trait Implements: Send + Sync + 'static {
    /// The type's [`Upcast`]s.
    fn upcasts() -> Vec<Upcast>;
}

/// The upcasts known to a [`Setup`](crate::Setup)'s contexts.
#[derive(Default)]
pub(crate) struct Upcasts {
    /// By the concrete type.
    by_from: HashMap<TypeId, Vec<Upcast>>,
    /// The concrete types assignable to a type.
    by_to: HashMap<TypeId, Vec<Key>>,
}

fn type_id(key: &Key) -> Option<TypeId> {
    match key {
        Key::Type { id, .. } => Some(*id),
        _ => None,
    }
}

impl Upcasts {
    /// Adds `upcast`, unless the same pair is already known.
    pub(crate) fn add(&mut self, upcast: Upcast) {
        let (Some(from), Some(to)) = (type_id(&upcast.from), type_id(&upcast.to)) else {
            return;
        };
        let known = self.by_from.entry(from).or_default();
        if known.iter().any(|u| u.to == upcast.to) {
            return;
        }
        self.by_to.entry(to).or_default().push(upcast.from.clone());
        known.push(upcast);
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.by_from.is_empty()
    }

    fn find(&self, from: TypeId, to: &Key) -> Option<&Upcast> {
        self.by_from.get(&from)?.iter().find(|u| &u.to == to)
    }

    /// Whether a declared upcast takes `from` to `to`.
    pub(crate) fn is_assignable(&self, from: &Key, to: &Key) -> bool {
        type_id(from).is_some_and(|from| self.find(from, to).is_some())
    }

    /// Whether a binding keyed `binding` answers a callback keyed `requested` through
    /// a declared upcast: the callback's key is assignable to the binding's for a
    /// contravariant policy (a handler of `dyn Event` receives a `Created`), the other
    /// way round for a covariant one (a provider of `Created` answers `dyn Event`).
    pub(crate) fn variant(&self, variance: Variance, binding: &Key, requested: &Key) -> bool {
        match variance {
            Variance::Contravariant => self.is_assignable(requested, binding),
            Variance::Covariant => self.is_assignable(binding, requested),
            Variance::Bivariant => false,
        }
    }

    /// The keys whose bindings may answer `requested` through an upcast (for the
    /// registry's index).
    pub(crate) fn related(&self, variance: Variance, requested: &Key) -> Vec<Key> {
        let Some(id) = type_id(requested) else {
            return Vec::new();
        };
        match variance {
            Variance::Contravariant => self
                .by_from
                .get(&id)
                .map(|all| all.iter().map(|u| u.to.clone()).collect())
                .unwrap_or_default(),
            Variance::Covariant => self.by_to.get(&id).cloned().unwrap_or_default(),
            Variance::Bivariant => Vec::new(),
        }
    }

    /// `input` (of a declared concrete type) as a `&T`.
    pub(crate) fn cast_ref<'a, T: ?Sized + 'static>(
        &self,
        input: &'a (dyn Any + Send + Sync),
    ) -> Option<&'a T> {
        let upcast = self.find(input.type_id(), &Key::of::<T>())?;
        let cast = upcast.by_ref.downcast_ref::<RefCast<T>>()?;
        (cast.0)(input)
    }

    /// `instance` as an instance of `to`, if its type declares it.
    pub(crate) fn cast_instance(&self, instance: &Instance, to: &Key) -> Option<Instance> {
        let from = type_id(&instance.key())?;
        let upcast = self.find(from, to)?;
        (upcast.by_arc)(instance)
    }

    /// A covariant binding's outcome with every value upcast to `to`.
    pub(crate) fn cast_outcome(&self, outcome: Outcome, to: &Key) -> Result<Outcome, Instance> {
        let cast = |i: Instance| self.cast_instance(&i, to).ok_or(i);
        Ok(match outcome {
            Outcome::Value(i) => Outcome::Value(cast(i)?),
            Outcome::Many(all) => {
                Outcome::Many(all.into_iter().map(cast).collect::<Result<_, _>>()?)
            }
            Outcome::Stop(inner) => Outcome::Stop(Box::new(self.cast_outcome(*inner, to)?)),
            other => other,
        })
    }
}

impl fmt::Debug for Upcasts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.by_from.values().flatten())
            .finish()
    }
}

impl<T: ?Sized> fmt::Debug for RefCast<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "RefCast<{}>", type_name::<T>())
    }
}
