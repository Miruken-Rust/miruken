//! Options (Go's `options.go`): struct values put in front of a call with
//! [`Composer::with_options`] (or for a whole context with
//! [`Setup::with_options`](crate::Setup::with_options)), merged from the most recently
//! added layer outwards, and read with [`Composer::options`] or injected with
//! [`FromOptions`].

use std::any::type_name;
use std::fmt;
use std::ops::{Deref, DerefMut};

use crate::{Composer, DepSpec, Dependency, Error};

/// A struct of settings merged across layers (Go's options structs).
///
/// [`merge`](Options::merge) fills what `self` leaves unset from `from`. Usually
/// derived: `#[derive(Options)]` merges field by field, like Go's `MergeOptions`:
///
/// - an `Option<T>` field is filled when it is `None` (Go's `Option[T]`);
/// - a `Vec<T>` field appends `from`'s items (Go's `WithAppendSlice`);
/// - a field marked `#[options(nested)]` merges with its own [`Options`] impl;
/// - a field marked `#[options(skip)]` is left alone;
/// - any other field is filled when it equals its `Default` (Go fills zero values),
///   so it needs `PartialEq + Default`.
///
/// ```
/// use miruken::{block_on, Options, Setup};
///
/// #[derive(Clone, Debug, Default, Options)]
/// struct ServerOptions {
///     url: Option<String>,
///     timeout: u32,
///     headers: Vec<&'static str>,
/// }
///
/// let ctx = Setup::new()
///     .with_options(ServerOptions { url: Some("https://example.com".into()), headers: vec!["a"], ..Default::default() })
///     .build();
/// let options = ctx
///     .with_options(ServerOptions { timeout: 30, headers: vec!["b"], ..Default::default() })
///     .options::<ServerOptions>()
///     .unwrap_or_default();
/// assert_eq!(options.url.as_deref(), Some("https://example.com"));
/// assert_eq!(options.timeout, 30);
/// assert_eq!(options.headers, ["b", "a"]);
/// ```
pub trait Options: Clone + Default + Send + Sync + 'static {
    /// Fills what `self` leaves unset from `from`.
    fn merge(&mut self, from: &Self);
}

impl Composer {
    /// A composer whose calls see `options` (Go's `Options(..)` builder). Several
    /// layers of the same type merge, the most recently added first.
    #[must_use]
    pub fn with_options<T: Options>(&self, options: T) -> Composer {
        self.with_layer(crate::layer::Layer::Options(std::sync::Arc::new(options)))
    }

    /// The `T` options of this composer's layers merged, `None` if none has one
    /// (Go's `GetOptions[T]`).
    pub fn options<T: Options>(&self) -> Option<T> {
        let mut options = T::default();
        self.options_into(&mut options).then_some(options)
    }

    /// Merges this composer's `T` options into `options`, which keeps what it
    /// already sets; whether there were any (Go's `GetOptionsInto`).
    pub fn options_into<T: Options>(&self, options: &mut T) -> bool {
        crate::layer::merge_options(self.layers(), options)
    }
}

/// A parameter receiving the merged options of type `T` (Go's `args.FromOptions`).
/// It fails to resolve, so the binding does not apply, when no layer has a `T`;
/// `Option<FromOptions<T>>` is `None` then.
///
/// ```
/// use std::sync::atomic::{AtomicU32, Ordering};
/// use miruken::{block_on, handles, FromOptions, Options, Setup};
///
/// #[derive(Clone, Debug, Default, Options)]
/// struct Step {
///     by: Option<u32>,
/// }
///
/// struct Counter(AtomicU32);
///
/// #[handles]
/// fn count(counter: &Counter, step: FromOptions<Step>) {
///     counter.0.fetch_add(step.by.unwrap_or(1), Ordering::Relaxed);
/// }
///
/// let ctx = Setup::new().handler::<count>().build();
/// let counter = Counter(AtomicU32::new(0));
/// block_on(ctx.with_options(Step { by: Some(5) }).command(&counter))?;
/// assert_eq!(counter.0.load(Ordering::Relaxed), 5);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[derive(Clone, Default, PartialEq, Eq)]
pub struct FromOptions<T>(pub T);

impl<T> FromOptions<T> {
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl<T> Deref for FromOptions<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> DerefMut for FromOptions<T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.0
    }
}

impl<T: fmt::Debug> fmt::Debug for FromOptions<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("FromOptions").field(&self.0).finish()
    }
}

impl<T: Options> Dependency for FromOptions<T> {
    async fn resolve(composer: &Composer, spec: &DepSpec) -> Result<Self, Error> {
        composer.options::<T>().map(FromOptions).ok_or_else(|| {
            Error::unresolved(
                format!("{} ({})", spec.name(), type_name::<T>()),
                "no options of this type",
            )
        })
    }
}

impl<T: Options> Dependency for Option<FromOptions<T>> {
    async fn resolve(composer: &Composer, _spec: &DepSpec) -> Result<Self, Error> {
        Ok(composer.options::<T>().map(FromOptions))
    }
}
