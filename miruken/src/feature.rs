use crate::{Key, Setup};

/// A reusable bundle of registrations (Go's `setup.Feature`), added with
/// [`Setup::install`].
///
/// A feature implements [`install`](Feature::install), and may name the features it
/// needs ([`depends_on`](Feature::depends_on)). It reports a failure with
/// [`Setup::fail`], and runs code once the context is built with
/// [`Setup::after_install`].
///
/// These are features too:
/// - a closure or function `FnOnce(Setup) -> Setup` (Go's `FeatureFunc`);
/// - a tuple of up to eight features, or a `Vec` of features such as
///   `Vec<Box<dyn DynFeature>>` (Go's `FeatureSet`).
///
/// ```
/// use std::sync::Arc;
/// use miruken::{block_on, provides, DynFeature, Feature, Setup};
///
/// struct Pool(u32);
///
/// /// Provides a connection pool.
/// struct Database { connections: u32 }
///
/// impl Feature for Database {
///     fn install(self, setup: Setup) -> Setup {
///         setup.with(Pool(self.connections))
///     }
/// }
///
/// struct Store;
///
/// #[provides]
/// fn store(_pool: Arc<Pool>) -> Store { Store }
///
/// /// Needs a database: a small one unless the application installs its own.
/// struct Storage;
///
/// impl Feature for Storage {
///     fn install(self, setup: Setup) -> Setup {
///         setup.handler::<store>()
///     }
///
///     fn depends_on(&self) -> Vec<Box<dyn DynFeature>> {
///         vec![Box::new(Database { connections: 1 })]
///     }
/// }
///
/// let ctx = Setup::new()
///     .install(Storage)
///     .install(Database { connections: 20 }) // replaces Storage's default
///     .build();
/// assert_eq!(block_on(ctx.require::<Pool>())?.0, 20);
/// # Ok::<(), miruken::Error>(())
/// ```
pub trait Feature: Send + 'static {
    /// Adds the feature's registrations to `setup`. Called when the context is built.
    fn install(self, setup: Setup) -> Setup;

    /// The features this one needs (Go's `DependsOn`). They are installed after every
    /// feature already queued, so one the application installs itself comes first and
    /// replaces the dependency with the same [`tag`](Feature::tag).
    fn depends_on(&self) -> Vec<Box<dyn DynFeature>> {
        Vec::new()
    }

    /// Identifies the feature (Go's `Builder.Tag`): of the features with the same
    /// tag, only the first is installed, and the others are dropped along with their
    /// dependencies. The default is the feature's type. `None` always installs, which
    /// is what closures, tuples and `Vec`s do.
    fn tag(&self) -> Option<Key> {
        Some(Key::of::<Self>())
    }
}

/// The object-safe form of [`Feature`], implemented by every feature: box one to
/// return it from [`Feature::depends_on`] or to choose features at runtime.
pub trait DynFeature: Send {
    #[doc(hidden)]
    fn dyn_install(self: Box<Self>, setup: Setup) -> Setup;

    #[doc(hidden)]
    fn dyn_depends_on(&self) -> Vec<Box<dyn DynFeature>>;

    #[doc(hidden)]
    fn dyn_tag(&self) -> Option<Key>;
}

impl<F: Feature> DynFeature for F {
    fn dyn_install(self: Box<Self>, setup: Setup) -> Setup {
        (*self).install(setup)
    }

    fn dyn_depends_on(&self) -> Vec<Box<dyn DynFeature>> {
        self.depends_on()
    }

    fn dyn_tag(&self) -> Option<Key> {
        self.tag()
    }
}

/// A boxed feature behaves as the feature it holds.
impl Feature for Box<dyn DynFeature> {
    fn install(self, setup: Setup) -> Setup {
        self.dyn_install(setup)
    }

    // `(**self)`: the box is a `DynFeature` itself, through this impl.
    fn depends_on(&self) -> Vec<Box<dyn DynFeature>> {
        (**self).dyn_depends_on()
    }

    fn tag(&self) -> Option<Key> {
        (**self).dyn_tag()
    }
}

impl<F: FnOnce(Setup) -> Setup + Send + 'static> Feature for F {
    fn install(self, setup: Setup) -> Setup {
        self(setup)
    }

    /// `None`: closures made by the same function share a type but may differ in
    /// what they capture.
    fn tag(&self) -> Option<Key> {
        None
    }
}

impl<F: Feature> Feature for Vec<F> {
    fn install(self, setup: Setup) -> Setup {
        self.into_iter().fold(setup, Setup::install)
    }

    fn tag(&self) -> Option<Key> {
        None
    }
}

macro_rules! feature_tuple {
    ($($name:ident),+) => {
        impl<$($name: Feature),+> Feature for ($($name,)+) {
            #[allow(non_snake_case)]
            fn install(self, setup: Setup) -> Setup {
                let ($($name,)+) = self;
                setup$(.install($name))+
            }

            fn tag(&self) -> Option<Key> {
                None
            }
        }
    };
}

feature_tuple!(A);
feature_tuple!(A, B);
feature_tuple!(A, B, C);
feature_tuple!(A, B, C, D);
feature_tuple!(A, B, C, D, E);
feature_tuple!(A, B, C, D, E, F);
feature_tuple!(A, B, C, D, E, F, G);
feature_tuple!(A, B, C, D, E, F, G, H);
