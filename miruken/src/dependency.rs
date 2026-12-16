use std::any::{type_name, Any};
use std::borrow::Cow;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;

use crate::constraint::{Constraint, Named};
use crate::{Composer, Error, Key};

/// Per-parameter metadata collected from attributes such as `#[key]`, `#[named]`,
/// `#[constraint]`, `#[strict]` and `#[meta]` (Go encodes the same in `*struct{ args.Key `of:"x"` }`).
#[must_use]
pub struct DepSpec {
    name: &'static str,
    handler: Option<&'static str>,
    key: Option<Cow<'static, str>>,
    /// Constraints the resolution requires (`#[named]`, `#[constraint]`).
    constraints: Vec<Arc<dyn Constraint>>,
    strict: bool,
    metadata: Vec<Box<dyn Any + Send + Sync>>,
}

impl DepSpec {
    pub fn new(name: &'static str) -> Self {
        DepSpec {
            name,
            handler: None,
            key: None,
            constraints: Vec::new(),
            strict: false,
            metadata: Vec::new(),
        }
    }

    /// The type name of the handler whose method or constructor takes the parameter.
    /// `#[handler]` sets it.
    pub fn for_handler(mut self, handler: &'static str) -> Self {
        self.handler = Some(handler);
        self
    }

    pub fn key(mut self, key: impl Into<Cow<'static, str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    /// Requires a [`Named`] constraint.
    pub fn named(self, name: impl Into<Cow<'static, str>>) -> Self {
        self.constraint(Named::new(name))
    }

    /// Requires `constraint` (`#[constraint(expr)]`).
    pub fn constraint(mut self, constraint: impl Constraint) -> Self {
        self.constraints.push(Arc::new(constraint));
        self
    }

    /// The constraints the resolution requires.
    pub fn constraints(&self) -> &[Arc<dyn Constraint>] {
        &self.constraints
    }

    pub fn strict(mut self) -> Self {
        self.strict = true;
        self
    }

    pub fn meta<M: Any + Send + Sync>(mut self, metadata: M) -> Self {
        self.metadata.push(Box::new(metadata));
        self
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The type name of the handler asking for the dependency (Go's `provides.It`
    /// owner), or `None` for a hand-written spec that doesn't say.
    pub fn handler(&self) -> Option<&'static str> {
        self.handler
    }

    pub fn is_strict(&self) -> bool {
        self.strict
    }

    /// The first metadata value of type `M`.
    pub fn metadata<M: Any>(&self) -> Option<&M> {
        self.metadata.iter().find_map(|m| m.downcast_ref::<M>())
    }

    fn key_for<T: ?Sized + 'static>(&self) -> Key {
        match &self.key {
            Some(k) => Key::Name(k.clone()),
            None => Key::of::<T>(),
        }
    }

    async fn lookup<T: ?Sized + Send + Sync + 'static>(
        &self,
        composer: &Composer,
        many: bool,
    ) -> Result<Vec<Arc<T>>, Error> {
        composer
            .provide_constrained::<T>(self.key_for::<T>(), &self.constraints, many)
            .await
    }

    fn describe<T: ?Sized>(&self) -> String {
        format!("{} ({})", self.name, type_name::<T>())
    }
}

/// A parameter type the framework knows how to inject.
///
/// | Parameter type     | Meaning                                       | Go equivalent                  |
/// |--------------------|-----------------------------------------------|--------------------------------|
/// | `Arc<T>`           | required, first provider wins                 | `foo *Foo`                     |
/// | `Option<Arc<T>>`   | optional                                      | `*struct{ args.Optional }`     |
/// | `Vec<Arc<T>>`      | every provider, possibly empty                | `foos []*Foo`                  |
/// | `#[strict] Vec<..>`| a provider of the whole `Vec<Arc<T>>`, required | `*struct{ args.Strict }`     |
/// | `#[strict] Option<Vec<..>>` | the same, optional                   | `args.Strict`, `args.Optional` |
/// | `Lazy<T>`          | resolved on demand with `.get().await`        | `*promise.Promise[*Foo]`       |
/// | `Composer`         | the composer for further calls                | `composer miruken.Handler`     |
///
/// `T` may be a trait object (`Arc<dyn Logging>`). Resolution is async: providers
/// that the dependency reaches may themselves be `async fn`.
pub trait Dependency: Sized + Send {
    fn resolve(
        composer: &Composer,
        spec: &DepSpec,
    ) -> impl Future<Output = Result<Self, Error>> + Send;
}

impl<T: ?Sized + Send + Sync + 'static> Dependency for Arc<T> {
    async fn resolve(composer: &Composer, spec: &DepSpec) -> Result<Self, Error> {
        spec.lookup::<T>(composer, false)
            .await?
            .into_iter()
            .next()
            .ok_or_else(|| Error::unresolved(spec.describe::<T>(), "no provider found"))
    }
}

impl<T: ?Sized + Send + Sync + 'static> Dependency for Option<Arc<T>> {
    async fn resolve(composer: &Composer, spec: &DepSpec) -> Result<Self, Error> {
        Ok(spec.lookup::<T>(composer, false).await?.into_iter().next())
    }
}

impl<T: ?Sized + Send + Sync + 'static> Dependency for Vec<Arc<T>> {
    async fn resolve(composer: &Composer, spec: &DepSpec) -> Result<Self, Error> {
        Option::<Vec<Arc<T>>>::resolve(composer, spec)
            .await?
            .ok_or_else(|| Error::unresolved(spec.describe::<Vec<Arc<T>>>(), "no provider found"))
    }
}

/// Every provider, so never `None`, unless the parameter is `#[strict]`: then `None` when
/// nothing provides the whole `Vec`.
impl<T: ?Sized + Send + Sync + 'static> Dependency for Option<Vec<Arc<T>>> {
    async fn resolve(composer: &Composer, spec: &DepSpec) -> Result<Self, Error> {
        if spec.strict {
            Ok(spec
                .lookup::<Vec<Arc<T>>>(composer, false)
                .await?
                .into_iter()
                .next()
                .map(|all| (*all).clone()))
        } else {
            spec.lookup::<T>(composer, true).await.map(Some)
        }
    }
}

impl Dependency for Composer {
    async fn resolve(composer: &Composer, _spec: &DepSpec) -> Result<Self, Error> {
        Ok(composer.clone())
    }
}

/// A dependency resolved when (and each time) [`get`](Lazy::get) is awaited instead
/// of before the method runs (the role of Go's `*promise.Promise[T]` parameters).
///
/// It is detached from the resolution chain that created it, so it can also break
/// construction cycles: `Chicken` may take `Lazy<Egg>` while `Egg` takes `Arc<Chicken>`.
/// It keeps the chain's captive holder, though: a `single` (or `rooted` instance)
/// holding a `Lazy` of a scoped type fails with [`Error::Captive`] when it is forced,
/// as an `Arc` would when the holder is built.
pub struct Lazy<T: ?Sized> {
    composer: Composer,
    key: Key,
    constraints: Vec<Arc<dyn Constraint>>,
    name: &'static str,
    _marker: PhantomData<fn() -> Arc<T>>,
}

impl<T: ?Sized + Send + Sync + 'static> Lazy<T> {
    /// Resolves the dependency now.
    pub async fn get(&self) -> Result<Arc<T>, Error> {
        self.try_get().await?.ok_or_else(|| {
            Error::unresolved(
                format!("{} ({})", self.name, type_name::<T>()),
                "no provider found",
            )
        })
    }

    /// Resolves the dependency now, `None` if nothing provides it.
    pub async fn try_get(&self) -> Result<Option<Arc<T>>, Error> {
        Ok(self
            .composer
            .provide_constrained::<T>(self.key.clone(), &self.constraints, false)
            .await?
            .into_iter()
            .next())
    }
}

impl<T: ?Sized> Clone for Lazy<T> {
    fn clone(&self) -> Self {
        Lazy {
            composer: self.composer.clone(),
            key: self.key.clone(),
            constraints: self.constraints.clone(),
            name: self.name,
            _marker: PhantomData,
        }
    }
}

impl<T: ?Sized> fmt::Debug for Lazy<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Lazy<{}>({})", type_name::<T>(), self.key)
    }
}

impl<T: ?Sized + Send + Sync + 'static> Dependency for Lazy<T> {
    async fn resolve(composer: &Composer, spec: &DepSpec) -> Result<Self, Error> {
        Ok(Lazy {
            composer: composer.detached_holding(),
            key: spec.key_for::<T>(),
            constraints: spec.constraints.clone(),
            name: spec.name,
            _marker: PhantomData,
        })
    }
}

/// Custom resolution for one parameter: `#[resolver(Configuration)] cfg: Arc<Config>`.
///
/// One resolver instance (created with `Default`) lives per binding, so it may cache.
/// Unlike Go's runtime `Validate` hook, the parameter type is checked at compile time
/// by the `Resolver<T>` bound.
pub trait Resolver<T>: Send + Sync + 'static {
    fn resolve(
        &self,
        composer: &Composer,
        spec: &DepSpec,
    ) -> impl Future<Output = Result<T, Error>> + Send;
}

impl fmt::Debug for DepSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DepSpec")
            .field("name", &self.name)
            .field("handler", &self.handler)
            .field("key", &self.key)
            .field("constraints", &self.constraints)
            .field("strict", &self.strict)
            .field("metadata", &self.metadata.len())
            .finish()
    }
}
