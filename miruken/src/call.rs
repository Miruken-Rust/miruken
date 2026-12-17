//! [`Composer::call`]: calls a function with resolved arguments (Go's `miruken.MakeCaller`).

use std::future::Future;
use std::pin::pin;

use crate::rt::both;
use crate::{Composer, DepSpec, Dependency, Error};

/// A function [`Composer::call`] can call: an async closure or function of up to 8
/// [`Dependency`] parameters, `Args` being the tuple of their types. It is implemented for
/// those; there is no need to implement it.
#[diagnostic::on_unimplemented(
    message = "`{Self}` can't be called with resolved arguments",
    label = "expected a function of up to 8 dependencies that returns a future",
    note = "each parameter must be a `Dependency`, such as `Arc<T>`, with its type written out",
    note = "the function must be `async` (`|a: Arc<A>| async move {{ .. }}`), and it and its future `Send`"
)]
pub trait Callable<Args>: Send {
    /// What the function's future returns.
    type Output;

    /// Resolves the arguments through `composer`, then calls the function.
    fn call_with(
        self,
        composer: &Composer,
    ) -> impl Future<Output = Result<Self::Output, Error>> + Send;
}

impl Composer {
    /// Calls `function` with arguments resolved through this composer, as the parameters of
    /// a handler's method are (Go's `miruken.MakeCaller`). Each parameter is a
    /// [`Dependency`], up to 8 of them. A closure captures what the caller passes itself.
    ///
    /// ```
    /// use std::sync::Arc;
    /// use miruken::{block_on, Setup};
    ///
    /// struct Rate(u32);
    /// struct Discount(u32);
    ///
    /// let ctx = Setup::new().with(Rate(3)).build();
    /// let hours = 5;
    /// let price = block_on(ctx.call(|rate: Arc<Rate>, discount: Option<Arc<Discount>>| async move {
    ///     hours * rate.0 - discount.map_or(0, |d| d.0)
    /// }))?;
    /// assert_eq!(price, 15);
    /// # Ok::<(), miruken::Error>(())
    /// ```
    ///
    /// The dependencies overlap, as those of a method do: they start in order, and one that
    /// waits lets the next start. Closure parameters take no attributes, so a dependency with
    /// a key, a name or another constraint needs a handler, or a
    /// [`resolve_key`](Self::resolve_key) or [`resolve_named`](Self::resolve_named) in the
    /// function.
    ///
    /// # Errors
    ///
    /// The first failure, in parameter order, to resolve an argument; `function` is then not
    /// called. [`Error::Unresolved`] names the parameter by its position, from 1:
    /// `parameter 2 (app::Discount)`. What `function` returns is in the `Ok`, so one that
    /// returns a `Result` gives a `Result` inside it: `ctx.call(..).await??`.
    pub async fn call<Args, F: Callable<Args>>(&self, function: F) -> Result<F::Output, Error> {
        function.call_with(self).await
    }
}

/// `both(a, both(b, c))`, each pinned in place: the overlap `#[handler]` generates for the
/// dependencies of a method.
macro_rules! together {
    ($future:expr) => { $future };
    ($first:expr, $($rest:expr),+) => {
        both(pin!($first), pin!(together!($($rest),+)))
    };
}

/// The output of [`together`]: `(a, (b, c))`.
macro_rules! nested {
    ($arg:ident) => { $arg };
    ($first:ident, $($rest:ident),+) => { ($first, nested!($($rest),+)) };
}

macro_rules! callable {
    ($($arg:ident: $ty:ident = $position:literal),+) => {
        impl<F, Fut, $($ty),+> Callable<($($ty,)+)> for F
        where
            F: FnOnce($($ty),+) -> Fut + Send,
            Fut: Future + Send,
            $($ty: Dependency),+
        {
            type Output = Fut::Output;

            async fn call_with(self, composer: &Composer) -> Result<Fut::Output, Error> {
                $(let $arg = DepSpec::new(concat!("parameter ", $position));)+
                let nested!($($arg),+) =
                    together!($($ty::resolve(composer, &$arg)),+).await?;
                Ok(self($($arg),+).await)
            }
        }
    };
}

impl<F, Fut> Callable<()> for F
where
    F: FnOnce() -> Fut + Send,
    Fut: Future + Send,
{
    type Output = Fut::Output;

    async fn call_with(self, _composer: &Composer) -> Result<Fut::Output, Error> {
        Ok(self().await)
    }
}

callable!(a: A = 1);
callable!(a: A = 1, b: B = 2);
callable!(a: A = 1, b: B = 2, c: C = 3);
callable!(a: A = 1, b: B = 2, c: C = 3, d: D = 4);
callable!(a: A = 1, b: B = 2, c: C = 3, d: D = 4, e: E = 5);
callable!(a: A = 1, b: B = 2, c: C = 3, d: D = 4, e: E = 5, f: G = 6);
callable!(a: A = 1, b: B = 2, c: C = 3, d: D = 4, e: E = 5, f: G = 6, g: H = 7);
callable!(a: A = 1, b: B = 2, c: C = 3, d: D = 4, e: E = 5, f: G = 6, g: H = 7, h: I = 8);
