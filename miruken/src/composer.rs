use std::any::{type_name, Any};
use std::borrow::Cow;
use std::fmt;
use std::future::Future;
use std::sync::Arc;

use crate::api::stash::{Lookup, StashFrame};
use crate::batch::BatchState;
use crate::binding::Source;
use crate::context::Scope;
use std::marker::PhantomData;

use crate::{
    BoxFuture, Callback, Creates, Error, FilterSpec, HandleResult, HandlerDescriptor, Instance,
    Key, Lifestyle, Maps, Policy, PolicyRef, Provides, Variance,
};

/// A handler instance with its descriptor, dispatched outside the registry: a batcher
/// that is also a handler, or a handler added to a context.
pub(crate) type HandlerInstance = (Arc<HandlerDescriptor>, Instance);

/// Anything that can accept callbacks. Implement it directly for a hand-written
/// handler (Go's `Handle(callback, greedy, composer)` method).
///
/// Register one with [`Setup::raw`](crate::Setup::raw).
///
/// ```
/// use miruken::{block_on, Callback, Composer, HandleResult, Handler, Instance, Setup};
///
/// struct Ping;
///
/// struct Echo;
///
/// impl Handler for Echo {
///     async fn handle(&self, cb: &mut Callback<'_>, _greedy: bool, _composer: &Composer) -> HandleResult {
///         if cb.input::<Ping>().is_some() {
///             cb.respond(Instance::new("pong"));
///             HandleResult::Handled
///         } else {
///             HandleResult::NotHandled
///         }
///     }
/// }
///
/// let ctx = Setup::new().raw(Echo).build();
/// let reply: &str = block_on(ctx.request(&Ping))?;
/// assert_eq!(reply, "pong");
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub trait Handler: Send + Sync + 'static {
    fn handle(
        &self,
        cb: &mut Callback<'_>,
        greedy: bool,
        composer: &Composer,
    ) -> impl Future<Output = HandleResult> + Send;
}

/// The object-safe form of [`Handler`] a composer holds.
pub(crate) trait DynHandler: Send + Sync {
    fn dyn_handle<'a>(
        &'a self,
        cb: &'a mut Callback<'_>,
        greedy: bool,
        composer: &'a Composer,
    ) -> BoxFuture<'a, HandleResult>;
}

impl<H: Handler> DynHandler for H {
    fn dyn_handle<'a>(
        &'a self,
        cb: &'a mut Callback<'_>,
        greedy: bool,
        composer: &'a Composer,
    ) -> BoxFuture<'a, HandleResult> {
        Box::pin(self.handle(cb, greedy, composer))
    }
}

pub(crate) enum Reentry {
    None,
    /// A genuine dependency cycle.
    Cycle,
    /// The loop passes through an open provider that was only being tried: the
    /// probe simply does not apply.
    Speculative,
}

struct Frame {
    key: Key,
    lifestyle: Lifestyle,
    /// Set when the frame belongs to an open provider (`#[provides(any)]`): the
    /// binding's address. Open providers are offered every key speculatively, so
    /// their frames do not count as cycles for other bindings.
    open: Option<usize>,
    parent: Option<Arc<Frame>>,
}

/// The entry point for sending callbacks. Cheap to clone; handlers receive one for
/// nested calls. It also tracks the in-flight resolution chain for cycle detection,
/// which travels with the composer across `.await` points (no thread-locals).
///
/// Every operation is async; from synchronous code use [`block_on`](crate::block_on).
#[derive(Clone)]
pub struct Composer {
    handler: Arc<dyn DynHandler>,
    scope: Arc<Scope>,
    stack: Option<Arc<Frame>>,
    batch: Option<Arc<BatchState>>,
    stash: Option<Arc<StashFrame>>,
    /// The registry's global filters ([`Setup::filter`](crate::Setup::filter)), also
    /// applied to batch handlers and handlers added to a context.
    filters: Arc<[FilterSpec]>,
}

impl Composer {
    /// A composer over `handler` with its own root scope.
    pub fn new(handler: impl Handler) -> Self {
        Composer {
            handler: Arc::new(handler),
            scope: Scope::new_root(),
            stack: None,
            batch: None,
            stash: None,
            filters: Arc::from([]),
        }
    }

    /// This composer with the registry's global filters.
    pub(crate) fn with_filters(self, filters: Arc<[FilterSpec]>) -> Composer {
        Composer { filters, ..self }
    }

    pub async fn handle(&self, cb: &mut Callback<'_>, greedy: bool) -> HandleResult {
        if self.scope.is_ended() {
            return HandleResult::Failed(Error::ContextEnded {
                callback: format!("{cb:?}"),
            });
        }
        let mut result = HandleResult::NotHandled;
        let provides = cb.policy().is::<Provides>();
        // Batchers that are also handlers see callbacks first (Go's `batchHandler.Handle`).
        if !provides {
            if let Some(handlers) = self.batch.as_ref().map(|b| b.handlers()) {
                if !handlers.is_empty() {
                    result = self.dispatch_instances(&handlers, cb, greedy).await;
                    if result.is_failed() || (result.is_handled() && !greedy) {
                        return result;
                    }
                }
            }
        }
        if provides {
            result = match StashFrame::lookup(self.stash.as_deref(), cb.key()) {
                // A stash value (Composer::stash) wins; a hidden one also hides the context.
                Lookup::Found(instance) if cb.name_constraint().is_none() => {
                    if cb.receive(crate::Outcome::Value(instance)) {
                        HandleResult::Handled
                    } else {
                        HandleResult::NotHandled
                    }
                }
                Lookup::Hidden => HandleResult::NotHandled,
                _ => self.scope.provide_stored(cb, greedy),
            };
            if result.is_handled() {
                if let Some(single) = self.single_ancestor() {
                    return HandleResult::Failed(Error::Captive {
                        dependency: cb.key().to_string(),
                        single: single.to_string(),
                        stored: true,
                    });
                }
                if !greedy {
                    return result;
                }
            }
        }
        // Handlers added to this context or an ancestor (Go's `context.AddHandlers`).
        let added = self.scope.handlers();
        if !added.is_empty() {
            let r = self.dispatch_instances(&added, cb, greedy).await;
            if provides && r.is_handled() {
                if let Some(single) = self.single_ancestor() {
                    return HandleResult::Failed(Error::Captive {
                        dependency: cb.key().to_string(),
                        single: single.to_string(),
                        stored: true,
                    });
                }
            }
            result = result.or(r);
            if result.is_failed() || (result.is_handled() && !greedy) {
                return result;
            }
        }
        result.or(self.handler.dyn_handle(cb, greedy, self).await)
    }

    /// Offers `cb` to handler instances in order, like the registry does.
    async fn dispatch_instances(
        &self,
        handlers: &[HandlerInstance],
        cb: &mut Callback<'_>,
        greedy: bool,
    ) -> HandleResult {
        let mut result = HandleResult::NotHandled;
        for (descriptor, instance) in handlers {
            if result.is_failed() || (result.is_handled() && !greedy) {
                break;
            }
            let source = Source::Instance(instance.clone());
            let r: BoxFuture<'_, HandleResult> =
                Box::pin(descriptor.dispatch(&source, cb, greedy, self, &self.filters));
            result = result.or(r.await);
        }
        result
    }

    /// Sends a command to the first handler that accepts it.
    pub async fn command<C: Any + Send + Sync>(&self, cmd: &C) -> Result<(), Error> {
        self.dispatch_callback(Callback::handles(cmd), false)
            .await
            .map(|_| ())
    }

    /// Sends a command to every handler that accepts it.
    pub async fn command_all<C: Any + Send + Sync>(&self, cmd: &C) -> Result<(), Error> {
        self.dispatch_callback(Callback::handles(cmd), true)
            .await
            .map(|_| ())
    }

    /// Sends a request and returns the first handler's response.
    pub async fn request<R: Send + Sync + 'static>(
        &self,
        req: &(impl Any + Send + Sync),
    ) -> Result<R, Error> {
        take(
            self.dispatch_callback(Callback::handles(req), false)
                .await?,
        )
    }

    /// Sends callbacks under policy `P` (built-in or your own).
    pub fn policy<P: Policy>(&self) -> PolicyCall<'_, P> {
        PolicyCall {
            composer: self,
            _policy: PhantomData,
        }
    }

    /// Maps `source` to an `R` (Go's `maps.Out[R]`), via `#[maps]` methods.
    pub async fn map<R: Send + Sync + 'static>(
        &self,
        source: &(impl Any + Send + Sync),
    ) -> Result<R, Error> {
        self.policy::<Maps>().request(source).await
    }

    /// Maps `source` to an `R` in a named format, via `#[maps(key = "format")]`
    /// methods (Go's `maps.Out[R](handler, source, maps.To("format"))`).
    pub async fn map_to<R: Send + Sync + 'static>(
        &self,
        source: &(impl Any + Send + Sync),
        format: impl Into<Cow<'static, str>>,
    ) -> Result<R, Error> {
        self.policy::<Maps>()
            .request_to(source, Key::name(format))
            .await
    }

    /// Creates a new `T` via `#[creates]` methods (Go's `creates.New[T]`).
    pub async fn create<T: ?Sized + Send + Sync + 'static>(&self) -> Result<Arc<T>, Error> {
        self.policy::<Creates>()
            .resolve::<T>()
            .await?
            .ok_or_else(|| {
                Error::not_handled(Callback::new(PolicyRef::of::<Creates>(), Key::of::<T>()))
            })
    }

    /// Resolves the first `T` (Go's `provides.Type[T]`).
    pub async fn resolve<T: ?Sized + Send + Sync + 'static>(
        &self,
    ) -> Result<Option<Arc<T>>, Error> {
        Ok(self
            .provide_typed::<T>(Key::of::<T>(), None, false)
            .await?
            .into_iter()
            .next())
    }

    /// Resolves `T` or fails with [`Error::NotHandled`].
    pub async fn require<T: ?Sized + Send + Sync + 'static>(&self) -> Result<Arc<T>, Error> {
        self.resolve::<T>()
            .await?
            .ok_or_else(|| Error::not_handled(Callback::provides(Key::of::<T>())))
    }

    /// Resolves every `T` from every provider (Go's `provides.All[T]`).
    pub async fn resolve_all<T: ?Sized + Send + Sync + 'static>(
        &self,
    ) -> Result<Vec<Arc<T>>, Error> {
        self.provide_typed::<T>(Key::of::<T>(), None, true).await
    }

    /// Resolves a `T` registered under a string key (`#[provides(key = "...")]`).
    pub async fn resolve_key<T: ?Sized + Send + Sync + 'static>(
        &self,
        key: impl Into<Cow<'static, str>>,
    ) -> Result<Option<Arc<T>>, Error> {
        Ok(self
            .provide_typed::<T>(Key::name(key), None, false)
            .await?
            .into_iter()
            .next())
    }

    /// Resolves a `T` whose binding carries the matching `named` constraint.
    pub async fn resolve_named<T: ?Sized + Send + Sync + 'static>(
        &self,
        name: impl Into<Cow<'static, str>>,
    ) -> Result<Option<Arc<T>>, Error> {
        Ok(self
            .provide_typed::<T>(Key::of::<T>(), Some(name.into()), false)
            .await?
            .into_iter()
            .next())
    }

    /// Untyped resolution.
    pub async fn provide(
        &self,
        key: Key,
        named: Option<Cow<'static, str>>,
        many: bool,
    ) -> Result<Vec<Instance>, Error> {
        let mut cb = Callback::provides(key);
        if many {
            cb = cb.many();
        }
        if let Some(name) = named {
            cb = cb.named(name);
        }
        let result = self.handle(&mut cb, many).await;
        if let Some(e) = result.err() {
            return Err(e.clone());
        }
        Ok(cb.into_results())
    }

    pub(crate) async fn provide_typed<T: ?Sized + Send + Sync + 'static>(
        &self,
        key: Key,
        named: Option<Cow<'static, str>>,
        many: bool,
    ) -> Result<Vec<Arc<T>>, Error> {
        self.provide(key.clone(), named, many)
            .await?
            .into_iter()
            .map(|i| {
                i.get::<T>().ok_or_else(|| Error::TypeMismatch {
                    context: format!("provider of {key}"),
                    expected: type_name::<T>().into(),
                    found: i.type_name().into(),
                })
            })
            .collect()
    }

    pub(crate) async fn dispatch_callback(
        &self,
        mut cb: Callback<'_>,
        greedy: bool,
    ) -> Result<Vec<Instance>, Error> {
        let result = self.handle(&mut cb, greedy).await;
        if let Some(e) = result.err() {
            return Err(e.clone());
        }
        if !result.is_handled() {
            return Err(Error::not_handled(&cb));
        }
        Ok(cb.into_results())
    }

    /// Whether resolving `key` here would re-enter a resolution already in progress.
    pub(crate) fn reentry(&self, key: &Key) -> Reentry {
        let mut through_open = false;
        let mut frame = self.stack.as_deref();
        while let Some(f) = frame {
            if f.open.is_some() {
                through_open = true;
            } else if &f.key == key {
                return if through_open {
                    Reentry::Speculative
                } else {
                    Reentry::Cycle
                };
            }
            frame = f.parent.as_deref();
        }
        Reentry::None
    }

    /// Whether the open provider `binding` is already being asked for `key` (or for
    /// anything while `handler` is under construction) on this chain.
    pub(crate) fn is_open_resolving(&self, binding: usize, key: &Key, handler: &Key) -> bool {
        let mut frame = self.stack.as_deref();
        while let Some(f) = frame {
            if (f.open == Some(binding) && &f.key == key) || (f.open.is_none() && &f.key == handler)
            {
                return true;
            }
            frame = f.parent.as_deref();
        }
        false
    }

    pub(crate) fn resolution_path(&self, key: &Key) -> Vec<String> {
        let mut path = vec![key.to_string()];
        let mut frame = self.stack.as_deref();
        while let Some(f) = frame {
            path.push(f.key.to_string());
            frame = f.parent.as_deref();
        }
        path.reverse();
        path
    }

    /// The key of the nearest `single` binding being resolved on this chain, if any.
    pub(crate) fn single_ancestor(&self) -> Option<&Key> {
        let mut frame = self.stack.as_deref();
        while let Some(f) = frame {
            if f.lifestyle == Lifestyle::Single {
                return Some(&f.key);
            }
            frame = f.parent.as_deref();
        }
        None
    }

    pub(crate) fn push(&self, key: Key, lifestyle: Lifestyle, open: Option<usize>) -> Composer {
        Composer {
            handler: self.handler.clone(),
            scope: self.scope.clone(),
            batch: self.batch.clone(),
            stash: self.stash.clone(),
            filters: self.filters.clone(),
            stack: Some(Arc::new(Frame {
                key,
                lifestyle,
                open,
                parent: self.stack.clone(),
            })),
        }
    }

    /// The same composer without the in-flight resolution chain, for work that runs
    /// after the current resolution finishes.
    pub(crate) fn detached(&self) -> Composer {
        self.with_scope(self.scope.clone())
    }

    pub(crate) fn with_scope(&self, scope: Arc<Scope>) -> Composer {
        Composer {
            handler: self.handler.clone(),
            scope,
            stack: None,
            batch: self.batch.clone(),
            stash: self.stash.clone(),
            filters: self.filters.clone(),
        }
    }

    pub(crate) fn stash_frame(&self) -> Option<&Arc<StashFrame>> {
        self.stash.as_ref()
    }

    /// This composer with a new, empty stash in front of the current one.
    pub(crate) fn with_stash(&self) -> Composer {
        Composer {
            stash: Some(StashFrame::new(self.stash.clone())),
            ..self.clone()
        }
    }

    pub(crate) fn with_batch(&self, batch: Option<Arc<BatchState>>) -> Composer {
        Composer {
            batch,
            ..self.clone()
        }
    }

    pub(crate) fn batch_state(&self) -> Option<&Arc<BatchState>> {
        self.batch.as_ref()
    }

    pub(crate) fn scope(&self) -> &Arc<Scope> {
        &self.scope
    }
}

fn take<R: Send + Sync + 'static>(instances: Vec<Instance>) -> Result<R, Error> {
    let response = instances.into_iter().next().ok_or(Error::NoResponse)?;
    response.take::<R>().map_err(|other| Error::TypeMismatch {
        context: "response".into(),
        expected: type_name::<R>().into(),
        found: other.type_name().into(),
    })
}

/// Callbacks under one policy: `composer.policy::<P>()`.
///
/// | Method | Contravariant | Covariant | Bivariant |
/// |---|---|---|---|
/// | [`command`](Self::command) / [`command_all`](Self::command_all) | ✓ | | |
/// | [`request`](Self::request) | ✓ (keyed by input) | | ✓ (input → `R`) |
/// | [`request_to`](Self::request_to) | | | ✓ (input → named target) |
/// | [`resolve`](Self::resolve) / [`resolve_all`](Self::resolve_all) / [`resolve_key`](Self::resolve_key) | | ✓ | |
///
/// Other combinations fail with [`Error::WrongVariance`].
pub struct PolicyCall<'c, P> {
    composer: &'c Composer,
    _policy: PhantomData<fn() -> P>,
}

impl<P: Policy> PolicyCall<'_, P> {
    fn wrong_variance(operation: &'static str) -> Error {
        Error::WrongVariance {
            policy: P::name(),
            variance: P::VARIANCE,
            operation,
        }
    }

    fn key(
        &self,
        input: Option<Key>,
        output: Option<Key>,
        operation: &'static str,
    ) -> Result<Key, Error> {
        PolicyRef::of::<P>()
            .key(input, output)
            .ok_or_else(|| Self::wrong_variance(operation))
    }

    fn require(&self, allowed: &[Variance], operation: &'static str) -> Result<(), Error> {
        if allowed.contains(&P::VARIANCE) {
            Ok(())
        } else {
            Err(Self::wrong_variance(operation))
        }
    }

    fn contravariant(&self, what: &'static str) -> Result<(), Error> {
        self.require(&[Variance::Contravariant], what)
    }

    /// Sends `input` to the first matching binding.
    pub async fn command<C: Any + Send + Sync>(&self, input: &C) -> Result<(), Error> {
        self.contravariant("command")?;
        let cb = Callback::with_input(PolicyRef::of::<P>(), Key::of::<C>(), input);
        self.composer.dispatch_callback(cb, false).await.map(|_| ())
    }

    /// Sends `input` to every matching binding.
    pub async fn command_all<C: Any + Send + Sync>(&self, input: &C) -> Result<(), Error> {
        self.contravariant("command_all")?;
        let cb = Callback::with_input(PolicyRef::of::<P>(), Key::of::<C>(), input);
        self.composer.dispatch_callback(cb, true).await.map(|_| ())
    }

    /// Sends `input` and returns the first response.
    pub async fn request<R: Send + Sync + 'static>(
        &self,
        input: &(impl Any + Send + Sync),
    ) -> Result<R, Error> {
        self.require(&[Variance::Contravariant, Variance::Bivariant], "request")?;
        let key = self.key(Some(Key::of_val(input)), Some(Key::of::<R>()), "request")?;
        let cb = Callback::with_input(PolicyRef::of::<P>(), key, input);
        take(self.composer.dispatch_callback(cb, false).await?)
    }

    /// Sends `input` for a named target (a format such as `"application/json"`).
    pub async fn request_to<R: Send + Sync + 'static>(
        &self,
        input: &(impl Any + Send + Sync),
        target: Key,
    ) -> Result<R, Error> {
        self.require(&[Variance::Bivariant], "request_to")?;
        let key = self.key(Some(Key::of_val(input)), Some(target), "request_to")?;
        let cb = Callback::with_input(PolicyRef::of::<P>(), key, input);
        take(self.composer.dispatch_callback(cb, false).await?)
    }

    /// The first `T` from a covariant policy.
    pub async fn resolve<T: ?Sized + Send + Sync + 'static>(
        &self,
    ) -> Result<Option<Arc<T>>, Error> {
        Ok(self.resolve_many::<T>(false).await?.into_iter().next())
    }

    /// Every `T` from a covariant policy.
    pub async fn resolve_all<T: ?Sized + Send + Sync + 'static>(
        &self,
    ) -> Result<Vec<Arc<T>>, Error> {
        self.resolve_many::<T>(true).await
    }

    /// The first `T` from a covariant policy's bindings registered under `key`,
    /// e.g. `#[creates(key = "login.pwd")]` or `#[policy(P, key = "..")]` for
    /// `Key::name("login.pwd")` (Go's `creates.Key[T](h, "login.pwd")`).
    pub async fn resolve_key<T: ?Sized + Send + Sync + 'static>(
        &self,
        key: Key,
    ) -> Result<Option<Arc<T>>, Error> {
        Ok(self.resolve_with::<T>(key, false).await?.into_iter().next())
    }

    async fn resolve_many<T: ?Sized + Send + Sync + 'static>(
        &self,
        many: bool,
    ) -> Result<Vec<Arc<T>>, Error> {
        self.resolve_with::<T>(Key::of::<T>(), many).await
    }

    async fn resolve_with<T: ?Sized + Send + Sync + 'static>(
        &self,
        output: Key,
        many: bool,
    ) -> Result<Vec<Arc<T>>, Error> {
        self.require(&[Variance::Covariant], "resolve")?;
        let key = self.key(None, Some(output), "resolve")?;
        let mut cb = Callback::new(PolicyRef::of::<P>(), key);
        if many {
            cb = cb.many();
        }
        let result = self.composer.handle(&mut cb, many).await;
        if let Some(e) = result.err() {
            return Err(e.clone());
        }
        cb.into_results()
            .into_iter()
            .map(|i| {
                i.get::<T>().ok_or_else(|| Error::TypeMismatch {
                    context: format!("{} result", P::name()),
                    expected: type_name::<T>().into(),
                    found: i.type_name().into(),
                })
            })
            .collect()
    }
}

impl fmt::Debug for Composer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Composer")
            .field("resolving", &self.stack.as_ref().map(|frame| &frame.key))
            .field("batching", &self.batch.is_some())
            .field("stash", &self.stash.is_some())
            .finish_non_exhaustive()
    }
}

impl<P: Policy> fmt::Debug for PolicyCall<'_, P> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PolicyCall")
            .field("policy", &P::name())
            .finish_non_exhaustive()
    }
}
