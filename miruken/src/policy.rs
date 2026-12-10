use std::any::{type_name, TypeId};
use std::fmt;
use std::hash::{Hash, Hasher};

use crate::Key;

/// How a policy matches callbacks to bindings.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Variance {
    /// Keyed by the input type: `#[handles]`. A unit return counts as handled.
    Contravariant,
    /// Keyed by the output type: `#[provides]`, `#[creates]`. Methods take no input.
    Covariant,
    /// Keyed by the (input, output) pair: `#[maps]`.
    Bivariant,
}

/// A family of callbacks with its own bindings (Go's `miruken.Policy`, e.g.
/// `handles.It`, `provides.It`, `maps.It`, `creates.It`).
///
/// Define a marker type and give it a variance, then annotate methods with
/// `#[policy(MyPolicy)]` and send callbacks with `composer.policy::<MyPolicy>()`:
///
/// ```
/// use miruken::{block_on, handler, Policy, Setup, Variance};
///
/// /// "Validate this", answered by every validator.
/// struct Validates;
/// impl Policy for Validates {
///     const VARIANCE: Variance = Variance::Contravariant;
/// }
///
/// struct Order { qty: u32 }
///
/// #[derive(Default)]
/// struct OrderRules;
///
/// #[handler]
/// impl OrderRules {
///     #[policy(Validates)]
///     fn positive(&self, order: &Order) -> Result<(), String> {
///         if order.qty == 0 { Err("quantity must be positive".into()) } else { Ok(()) }
///     }
/// }
///
/// let ctx = Setup::new().handler::<OrderRules>().build();
/// let checks = ctx.policy::<Validates>();
/// assert!(block_on(checks.command_all(&Order { qty: 2 })).is_ok());
/// assert!(block_on(checks.command_all(&Order { qty: 0 })).is_err());
/// // Handlers for one policy never see another's callbacks.
/// assert!(block_on(ctx.command(&Order { qty: 2 })).is_err());
/// ```
pub trait Policy: Send + Sync + 'static {
    const VARIANCE: Variance;

    fn name() -> &'static str {
        let full = type_name::<Self>();
        full.rsplit("::").next().unwrap_or(full)
    }
}

/// Answers *commands and requests*: `#[handles]`. Contravariant.
#[derive(Debug)]
pub struct Handles;

impl Policy for Handles {
    const VARIANCE: Variance = Variance::Contravariant;
}

/// Answers *dependency resolution*: `#[provides]`, constructors. Covariant. The only
/// policy with lifestyles, cycle detection and stored context values.
#[derive(Debug)]
pub struct Provides;

impl Policy for Provides {
    const VARIANCE: Variance = Variance::Covariant;
}

/// Converts a value into another type or format: `#[maps]` (Go's `maps.It`).
/// Bivariant: keyed by (source type, target type) or (source type, `key = "format"`).
#[derive(Debug)]
pub struct Maps;

impl Policy for Maps {
    const VARIANCE: Variance = Variance::Bivariant;
}

/// Builds new instances on request: `#[creates]` (Go's `creates.It`). Covariant like
/// [`Provides`], but never used for dependency injection and never cached.
#[derive(Debug)]
pub struct Creates;

impl Policy for Creates {
    const VARIANCE: Variance = Variance::Covariant;
}

/// A policy as a runtime value (carried by callbacks and bindings).
#[derive(Clone, Copy)]
pub struct PolicyRef {
    id: TypeId,
    name: &'static str,
    variance: Variance,
}

impl PolicyRef {
    pub fn of<P: Policy>() -> Self {
        PolicyRef {
            id: TypeId::of::<P>(),
            name: P::name(),
            variance: P::VARIANCE,
        }
    }

    pub fn is<P: Policy>(&self) -> bool {
        self.id == TypeId::of::<P>()
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    pub fn variance(&self) -> Variance {
        self.variance
    }

    /// The key for a callback or binding with the given input and output types, or
    /// `None` when the policy's variance needs a part that is missing.
    pub fn key(&self, input: Option<Key>, output: Option<Key>) -> Option<Key> {
        match self.variance {
            Variance::Contravariant => input,
            Variance::Covariant => output,
            Variance::Bivariant => Some(Key::pair(input?, output?)),
        }
    }
}

impl PartialEq for PolicyRef {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for PolicyRef {}

impl Hash for PolicyRef {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl fmt::Debug for PolicyRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name)
    }
}

/// Compile-time check emitted by `#[policy(P)]`: the method's shape must fit `P`'s
/// variance.
#[doc(hidden)]
pub const fn check_shape<P: Policy>(has_input: bool, has_output: bool) {
    match P::VARIANCE {
        Variance::Contravariant if !has_input => {
            panic!("a contravariant policy method needs the input as its first parameter, e.g. `msg: &Msg`")
        }
        Variance::Covariant if has_input => {
            panic!("a covariant policy method takes no input (no `&T` first parameter)")
        }
        Variance::Covariant if !has_output => {
            panic!("a covariant policy method must return a value")
        }
        Variance::Bivariant if !has_input || !has_output => {
            panic!("a bivariant policy method needs an input (`src: &Src`) and a return value")
        }
        _ => {}
    }
}
