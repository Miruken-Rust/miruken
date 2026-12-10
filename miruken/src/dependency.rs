use std::any::{type_name, Any};
use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use crate::{BoxFuture, Composer, Error, Key};

/// Per-parameter metadata collected from attributes such as `#[key]`, `#[named]`,
/// `#[strict]` and `#[meta]` (Go encodes the same in `*struct{ args.Key `of:"x"` }`).
pub struct DepSpec {
    name: &'static str,
    key: Option<Cow<'static, str>>,
    named: Option<Cow<'static, str>>,
    strict: bool,
    metadata: Vec<Box<dyn Any + Send + Sync>>,
}

impl DepSpec {
    pub fn new(name: &'static str) -> Self {
        DepSpec {
            name,
            key: None,
            named: None,
            strict: false,
            metadata: Vec::new(),
        }
    }

    pub fn key(mut self, key: impl Into<Cow<'static, str>>) -> Self {
        self.key = Some(key.into());
        self
    }

    pub fn named(mut self, name: impl Into<Cow<'static, str>>) -> Self {
        self.named = Some(name.into());
        self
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
            .provide_typed::<T>(self.key_for::<T>(), self.named.clone(), many)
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
/// | `#[strict] Vec<..>`| a provider of the whole `Vec<Arc<T>>`         | `*struct{ args.Strict }`       |
/// | `Lazy<T>`          | resolved on demand with `.get().await`        | `*promise.Promise[*Foo]`       |
/// | `Composer`         | the composer for further calls                | `composer miruken.Handler`     |
///
/// `T` may be a trait object (`Arc<dyn Logging>`). Resolution is async: providers
/// that the dependency reaches may themselves be `async fn`.
pub trait Dependency: Sized + Send {
    fn resolve<'a>(composer: &'a Composer, spec: &'a DepSpec)
        -> BoxFuture<'a, Result<Self, Error>>;
}

impl<T: ?Sized + Send + Sync + 'static> Dependency for Arc<T> {
    fn resolve<'a>(
        composer: &'a Composer,
        spec: &'a DepSpec,
    ) -> BoxFuture<'a, Result<Self, Error>> {
        Box::pin(async move {
            spec.lookup::<T>(composer, false)
                .await?
                .into_iter()
                .next()
                .ok_or_else(|| Error::unresolved(spec.describe::<T>(), "no provider found"))
        })
    }
}

impl<T: ?Sized + Send + Sync + 'static> Dependency for Option<Arc<T>> {
    fn resolve<'a>(
        composer: &'a Composer,
        spec: &'a DepSpec,
    ) -> BoxFuture<'a, Result<Self, Error>> {
        Box::pin(async move { Ok(spec.lookup::<T>(composer, false).await?.into_iter().next()) })
    }
}

impl<T: ?Sized + Send + Sync + 'static> Dependency for Vec<Arc<T>> {
    fn resolve<'a>(
        composer: &'a Composer,
        spec: &'a DepSpec,
    ) -> BoxFuture<'a, Result<Self, Error>> {
        Box::pin(async move {
            if spec.strict {
                Ok(spec
                    .lookup::<Vec<Arc<T>>>(composer, false)
                    .await?
                    .into_iter()
                    .next()
                    .map_or_default(|all| (*all).clone()))
            } else {
                spec.lookup::<T>(composer, true).await
            }
        })
    }
}

impl Dependency for Composer {
    fn resolve<'a>(
        composer: &'a Composer,
        _spec: &'a DepSpec,
    ) -> BoxFuture<'a, Result<Self, Error>> {
        Box::pin(std::future::ready(Ok(composer.clone())))
    }
}

/// A dependency resolved when (and each time) [`get`](Lazy::get) is awaited instead
/// of before the method runs (the role of Go's `*promise.Promise[T]` parameters).
///
/// It is detached from the resolution chain that created it, so it can also break
/// construction cycles: `Chicken` may take `Lazy<Egg>` while `Egg` takes `Arc<Chicken>`.
/// For the same reason the scoped-into-single check does not apply to it: a `single`
/// holding a `Lazy` of a scoped type resolves from the context it was created in.
pub struct Lazy<T: ?Sized> {
    composer: Composer,
    key: Key,
    named: Option<Cow<'static, str>>,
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
            .provide_typed::<T>(self.key.clone(), self.named.clone(), false)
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
            named: self.named.clone(),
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
    fn resolve<'a>(
        composer: &'a Composer,
        spec: &'a DepSpec,
    ) -> BoxFuture<'a, Result<Self, Error>> {
        Box::pin(std::future::ready(Ok(Lazy {
            composer: composer.detached(),
            key: spec.key_for::<T>(),
            named: spec.named.clone(),
            name: spec.name,
            _marker: PhantomData,
        })))
    }
}

/// Custom resolution for one parameter: `#[resolver(Configuration)] cfg: Arc<Config>`.
///
/// One resolver instance (created with `Default`) lives per binding, so it may cache.
/// Unlike Go's runtime `Validate` hook, the parameter type is checked at compile time
/// by the `Resolver<T>` bound.
pub trait Resolver<T>: Send + Sync + 'static {
    fn resolve<'a>(
        &'a self,
        composer: &'a Composer,
        spec: &'a DepSpec,
    ) -> BoxFuture<'a, Result<T, Error>>;
}
