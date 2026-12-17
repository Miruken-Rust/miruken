use std::any::TypeId;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::Arc;

use crate::binding::{BindingKind, Source};
use crate::callback::offer_each;
use crate::composer::DynHandler;
use crate::layer::Layer;
use crate::upcast::Upcasts;
use crate::validates::{SelfValidator, ValidateMe};
use crate::{
    Binding, Callback, Composer, Context, Describe, DynFeature, Error, Feature, Filter, FilterSpec,
    HandleResult, Handler, HandlerDescriptor, Implements, Instance, Key, Options, PolicyRef,
    Provides, Upcast,
};

enum Entry {
    Instance {
        descriptor: HandlerDescriptor,
        instance: Instance,
    },
    Type {
        descriptor: HandlerDescriptor,
    },
    Raw(Box<dyn DynHandler>),
}

type Exclude = Box<dyn Fn(&HandlerDescriptor) -> bool + Send>;
type Observe = Box<dyn FnMut(&HandlerDescriptor) + Send>;
type AfterInstall = Box<dyn FnOnce(&Context) -> Result<(), Error> + Send>;

/// Builds a [`Context`] (Go's `setup.New(...).Handlers(...).Context()`).
#[derive(Default)]
#[must_use]
pub struct Setup {
    entries: Vec<Entry>,
    types: HashSet<TypeId>,
    filters: Vec<FilterSpec>,
    without_inference: bool,
    /// Root layers ([`with`](Setup::with), [`with_options`](Setup::with_options)).
    layers: Vec<Layer>,
    /// Declared assignability: [`assignable`](Setup::assignable) and
    /// [`implements`](Setup::implements).
    upcasts: Upcasts,
    /// Features waiting to be installed when the context is built.
    features: VecDeque<Box<dyn DynFeature>>,
    errors: Vec<Error>,
    excludes: Vec<Exclude>,
    observers: Vec<Observe>,
    after_install: Vec<AfterInstall>,
}

impl Setup {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a handler type; instances are created through its constructor
    /// binding whenever one of its methods is needed.
    pub fn handler<T: Describe>(mut self) -> Self {
        if self.types.insert(TypeId::of::<T>()) {
            self.entries.push(Entry::Type {
                descriptor: T::describe(),
            });
        }
        self
    }

    /// Declares that values of one type can be used as another, usually a trait
    /// object (Go's assignability): see [`Upcast`]. Handlers of the trait object then
    /// receive the type's messages, and requests for the trait object find its
    /// providers and stored values.
    ///
    /// ```
    /// use miruken::{upcast, Setup};
    ///
    /// trait Event: Send + Sync {}
    /// struct Created;
    /// impl Event for Created {}
    ///
    /// let setup = Setup::new().assignable(upcast!(Created => dyn Event));
    /// ```
    pub fn assignable(mut self, upcast: Upcast) -> Self {
        self.upcasts.add(upcast);
        self
    }

    /// Declares the trait objects `C` implements: the [`Upcast`]s of
    /// `#[derive(Implements)]`.
    pub fn implements<C: Implements>(mut self) -> Self {
        for upcast in C::upcasts() {
            self.upcasts.add(upcast);
        }
        self
    }

    /// Registers an existing handler instance.
    pub fn instance<T: Describe>(self, handler: T) -> Self {
        self.shared(Arc::new(handler))
    }

    pub fn shared<T: Describe>(mut self, handler: Arc<T>) -> Self {
        self.entries.push(Entry::Instance {
            descriptor: T::describe(),
            instance: Instance::of(handler),
        });
        self
    }

    /// Registers a hand-written [`Handler`].
    pub fn raw(mut self, handler: impl Handler) -> Self {
        self.entries.push(Entry::Raw(Box::new(handler)));
        self
    }

    /// Validates `T` with its own [`ValidateMe`] rules, alongside its `#[validates]`
    /// methods (Go's `OpenValidator`, which finds such types at runtime). It has no
    /// group, so a validation that asks for groups skips it. Registering a type again does
    /// nothing.
    pub fn validate_me<T: ValidateMe + 'static>(mut self) -> Self {
        if self.types.insert(TypeId::of::<SelfValidator<T>>()) {
            self.raw(SelfValidator::<T>::new())
        } else {
            self
        }
    }

    /// A filter applied to every `#[handles]` binding, resolved through the composer.
    pub fn filter<F: Filter>(self) -> Self {
        self.filter_spec(FilterSpec::of::<F>())
    }

    pub fn filter_spec(mut self, spec: FilterSpec) -> Self {
        self.filters.push(spec);
        self
    }

    /// Adds a [`Feature`] (Go's `setup.New(feature, ..)`), e.g. `miruken::api::Feature`.
    ///
    /// Features are installed when the context is built, after everything registered
    /// on the `Setup` directly, in the order they were added, followed by their
    /// [dependencies](Feature::depends_on), then the dependencies of those (Go's
    /// level-order `installGraph`). Only the first feature with a given
    /// [tag](Feature::tag) is installed, so the application's own replaces a
    /// dependency wherever it is added.
    pub fn install(mut self, feature: impl Feature) -> Self {
        self.features.push_back(Box::new(feature));
        self
    }

    /// Records an error, for a [`Feature`] that can't install (Go's `Install`
    /// returning an error). The rest of the setup goes on, so
    /// [`try_build`](Self::try_build) reports every error. Wrap a foreign error with
    /// [`Error::failed`].
    pub fn fail(mut self, error: Error) -> Self {
        self.errors.push(error);
        self
    }

    /// Runs `hook` with the root context once it is built, before
    /// [`try_build`](Self::try_build) returns it (Go's `AfterInstall`). Hooks run in
    /// the order they were added, even when a feature failed; their errors join the
    /// features'.
    pub fn after_install(
        mut self,
        hook: impl FnOnce(&Context) -> Result<(), Error> + Send + 'static,
    ) -> Self {
        self.after_install.push(Box::new(hook));
        self
    }

    /// Leaves out the handler types `predicate` selects (Go's `ExcludeSpecs`), whether
    /// registered with [`handler`](Self::handler), [`discover`](Self::discover) or by a
    /// feature. With several predicates, one is enough to exclude a type. Handler
    /// instances are always kept.
    ///
    /// ```
    /// use miruken::{block_on, handler, Setup};
    ///
    /// #[derive(Default)]
    /// struct Legacy;
    ///
    /// #[handler]
    /// impl Legacy {}
    ///
    /// let ctx = Setup::new()
    ///     .handler::<Legacy>()
    ///     .exclude(|handler| handler.is::<Legacy>())
    ///     .exclude(|handler| handler.type_name().contains("::experimental::"))
    ///     .build();
    /// assert!(block_on(ctx.resolve::<Legacy>())?.is_none());
    /// # Ok::<(), miruken::Error>(())
    /// ```
    pub fn exclude(
        mut self,
        predicate: impl Fn(&HandlerDescriptor) -> bool + Send + 'static,
    ) -> Self {
        self.excludes.push(Box::new(predicate));
        self
    }

    /// Calls `observer` with the descriptor of every registered handler type and
    /// instance when the context is built (Go's `HandlerInfoObserver`), for features
    /// that need to know the bindings. It runs after every feature is installed and
    /// before the [`after_install`](Self::after_install) hooks. Excluded types,
    /// [raw](Self::raw) handlers and handlers added to a context later aren't
    /// observed.
    ///
    /// ```
    /// use std::sync::{Arc, Mutex};
    /// use miruken::{handles, Handles, Setup};
    ///
    /// struct Ping;
    ///
    /// #[handles]
    /// fn ping(_ping: &Ping) {}
    ///
    /// let messages = Arc::new(Mutex::new(Vec::new()));
    /// let seen = messages.clone();
    /// let ctx = Setup::new()
    ///     .handler::<ping>()
    ///     .observe(move |handler| {
    ///         for binding in handler.bindings() {
    ///             if binding.policy().is::<Handles>() {
    ///                 seen.lock().unwrap().push(binding.key().clone());
    ///             }
    ///         }
    ///     })
    ///     .build();
    /// assert!(messages.lock().unwrap()[0].is::<Ping>());
    /// ```
    pub fn observe(mut self, observer: impl FnMut(&HandlerDescriptor) + Send + 'static) -> Self {
        self.observers.push(Box::new(observer));
        self
    }

    /// Registers every `#[handler]` type linked into the binary, and the upcasts of
    /// every `#[derive(Implements)]` type.
    #[cfg(feature = "discover")]
    pub fn discover(mut self) -> Self {
        for registration in inventory::iter::<crate::__private::Registration> {
            if self.types.insert((registration.type_id)()) {
                self.entries.push(Entry::Type {
                    descriptor: (registration.describe)(),
                });
            }
        }
        for registration in inventory::iter::<crate::__private::UpcastRegistration> {
            for upcast in (registration.upcasts)() {
                self.upcasts.add(upcast);
            }
        }
        self
    }

    /// Handler types registered with [`handler`](Self::handler) or
    /// [`discover`](Self::discover) are then only constructed: they can still be
    /// resolved and injected, but their methods only see callbacks through an
    /// instance ([`instance`](Self::instance), [`Context::add_handler`]) (Go's
    /// `setup.WithoutInference()`).
    pub fn without_inference(mut self) -> Self {
        self.without_inference = true;
        self
    }

    /// Makes `value` resolvable (as `T`) from every context built (Go's
    /// `setup.With`): a root layer, as [`Composer::with`] adds per call.
    pub fn with<T: Send + Sync + 'static>(self, value: T) -> Self {
        self.with_shared(Arc::new(value))
    }

    /// Like [`with`](Self::with) for a value already in an `Arc`; `T` may be a trait
    /// object.
    pub fn with_shared<T: ?Sized + Send + Sync + 'static>(mut self, value: Arc<T>) -> Self {
        self.layers
            .push(Layer::Value(Key::of::<T>(), Instance::of(value)));
        self
    }

    /// Options every call sees (Go's `setup.Options`): a root layer, as
    /// [`Composer::with_options`] adds per call. Several merge, the last added first.
    pub fn with_options<T: Options>(mut self, options: T) -> Self {
        self.layers.push(Layer::Options(Arc::new(options)));
        self
    }

    /// The root [`Context`]. Doesn't run [`Bootstrap`](crate::Bootstrap)s:
    /// [`start`](Self::start) does.
    ///
    /// # Panics
    ///
    /// Panics if a feature [failed](Self::fail) or an
    /// [`after_install`](Self::after_install) hook returned an error;
    /// [`try_build`](Self::try_build) returns them.
    #[track_caller]
    pub fn build(self) -> Context {
        match self.try_build() {
            Ok(ctx) => ctx,
            Err(e) => panic!("setup failed: {e}"),
        }
    }

    /// The root [`Context`], or the errors of the features and
    /// [`after_install`](Self::after_install) hooks, joined in an [`Error::Multiple`]
    /// if there are several.
    ///
    /// ```
    /// use miruken::{Error, Setup};
    ///
    /// let failed = Setup::new()
    ///     .install(|setup: Setup| setup.fail(Error::Invalid("no disk".into())))
    ///     .install(|setup: Setup| setup.fail(Error::Invalid("no network".into())))
    ///     .try_build();
    /// assert_eq!(failed.unwrap_err().to_string(), "no disk\nno network");
    /// ```
    pub fn try_build(mut self) -> Result<Context, Error> {
        self = self.install_features();
        let excludes = std::mem::take(&mut self.excludes);
        self.entries.retain(|entry| match entry {
            Entry::Type { descriptor } => !excludes.iter().any(|exclude| exclude(descriptor)),
            _ => true,
        });
        for entry in &self.entries {
            if let Entry::Type { descriptor } | Entry::Instance { descriptor, .. } = entry {
                for observe in &mut self.observers {
                    observe(descriptor);
                }
            }
        }
        let hooks = std::mem::take(&mut self.after_install);
        let mut errors = std::mem::take(&mut self.errors);
        let ctx = self.into_context();
        errors.extend(hooks.into_iter().filter_map(|hook| hook(&ctx).err()));
        match Error::join(errors) {
            Some(e) => {
                ctx.end();
                Err(e)
            }
            None => Ok(ctx),
        }
    }

    /// Installs the queued features, and those they queue, breadth first.
    fn install_features(mut self) -> Self {
        let mut tags = HashSet::new();
        while let Some(feature) = self.features.pop_front() {
            if feature.dyn_tag().is_some_and(|tag| !tags.insert(tag)) {
                continue;
            }
            self.features.extend(feature.dyn_depends_on());
            self = feature.dyn_install(self);
        }
        self
    }

    fn into_context(self) -> Context {
        let filters: Arc<[FilterSpec]> = self.filters.into();
        let registry = Registry::new(self.entries, filters.clone(), !self.without_inference);
        let mut composer = Composer::new(registry)
            .with_filters(filters)
            .with_upcasts(Arc::new(self.upcasts));
        for layer in self.layers {
            composer = composer.with_layer(layer);
        }
        Context::from_composer(composer)
    }
}

/// A binding's position: its entry and its index among the entry's bindings
/// (0 for a raw handler). Ordered by registration.
type Slot = (usize, usize);

/// The bindings of one policy.
#[derive(Default)]
struct PolicyIndex {
    /// By key, for keys matched by equality.
    exact: HashMap<Key, Vec<Slot>>,
    /// Bindings whose key holds [`Key::Any`]: they are checked for every key.
    wild: Vec<Slot>,
}

/// Dispatches callbacks to the registered handlers in registration order.
///
/// Bindings are indexed by policy and key, so a callback visits only those that can
/// match it, plus the raw handlers. Handler types are dispatched through inference
/// (Go's `inferenceHandler`, `infer.go`): see [`Registry::infer`].
struct Registry {
    entries: Vec<Entry>,
    filters: Arc<[FilterSpec]>,
    index: HashMap<PolicyRef, PolicyIndex>,
    /// Raw handlers see every callback.
    raw: Vec<Slot>,
}

/// Whether a binding key can't be found by equality.
fn is_wild(key: &Key) -> bool {
    match key {
        Key::Any => true,
        Key::Pair(source, target) => is_wild(source) || is_wild(target),
        _ => false,
    }
}

impl Registry {
    fn new(entries: Vec<Entry>, filters: Arc<[FilterSpec]>, infer: bool) -> Self {
        let mut index: HashMap<PolicyRef, PolicyIndex> = HashMap::new();
        let mut raw = Vec::new();
        for (e, entry) in entries.iter().enumerate() {
            let (descriptor, by_type) = match entry {
                Entry::Instance { descriptor, .. } => (descriptor, false),
                Entry::Type { descriptor } => (descriptor, true),
                Entry::Raw(_) => {
                    raw.push((e, 0));
                    continue;
                }
            };
            for (b, binding) in descriptor.bindings().iter().enumerate() {
                if by_type && !infer && binding.binding_kind() != BindingKind::Constructor {
                    continue;
                }
                let policy = index.entry(binding.policy()).or_default();
                if is_wild(binding.key()) {
                    policy.wild.push((e, b));
                } else {
                    policy
                        .exact
                        .entry(binding.key().clone())
                        .or_default()
                        .push((e, b));
                }
            }
        }
        Registry {
            entries,
            filters,
            index,
            raw,
        }
    }

    /// The slots that may match `cb`, in registration order: those of its key and
    /// of the keys related to it by a declared upcast.
    fn candidates(&self, cb: &Callback<'_>, composer: &Composer) -> Vec<Slot> {
        let mut slots = self.raw.clone();
        if let Some(policy) = self.index.get(&cb.policy()) {
            if let Some(exact) = policy.exact.get(cb.key()) {
                slots.extend_from_slice(exact);
            }
            let upcasts = composer.upcasts();
            if !upcasts.is_empty() {
                for key in upcasts.related(cb.policy().variance(), cb.key()) {
                    if let Some(exact) = policy.exact.get(&key) {
                        slots.extend_from_slice(exact);
                    }
                }
            }
            slots.extend_from_slice(&policy.wild);
        }
        slots.sort_unstable();
        slots
    }

    /// Dispatches `cb` to a handler type's bindings at `indices`. Constructor
    /// bindings run directly: they create the handler. Any other matching binding
    /// makes the registry infer the handler, once per dispatch however many of its
    /// bindings match (Go's `inferenceGuard`).
    async fn dispatch_type(
        &self,
        descriptor: &HandlerDescriptor,
        indices: &[usize],
        cb: &mut Callback<'_>,
        greedy: bool,
        composer: &Composer,
    ) -> HandleResult {
        let provides = cb.policy().is::<Provides>();
        let mut inferred = false;
        let mut candidates = indices.iter();
        offer_each!(
            cb,
            greedy: greedy,
            forks: greedy && indices.len() > 1,
            next: |cb| candidates.find_map(|&index| {
                let binding = descriptor.bindings().get(index)?;
                if !binding.matches(cb, composer, descriptor.type_name(), greedy) {
                    return None;
                }
                if binding.binding_kind() == BindingKind::Constructor {
                    return Some(TypeStep::Construct(index));
                }
                if inferred {
                    return None;
                }
                if provides {
                    // Only constructors answer for the handler's own type: inferring
                    // it would resolve the type to provide itself.
                    if cb.key() == &descriptor.own_key() {
                        return None;
                    }
                    match descriptor.provides_guard(binding, cb, composer) {
                        Ok(true) => {}
                        Ok(false) => return None,
                        Err(e) => return Some(TypeStep::Fail(e)),
                    }
                }
                inferred = true;
                Some(TypeStep::Infer(binding))
            }),
            offer: |step, cb| match step {
                TypeStep::Construct(index) => {
                    let source = Source::Construct;
                    descriptor
                        .dispatch_bindings(
                            std::iter::once(index),
                            &source,
                            cb,
                            greedy,
                            composer,
                            &self.filters,
                        )
                        .await
                }
                TypeStep::Infer(binding) => {
                    let methods: Vec<usize> = indices
                        .iter()
                        .copied()
                        .filter(|&i| {
                            descriptor
                                .bindings()
                                .get(i)
                                .is_some_and(|b| b.binding_kind() != BindingKind::Constructor)
                        })
                        .collect();
                    self.infer(descriptor, binding, &methods, cb, greedy, composer)
                        .await
                }
                TypeStep::Fail(e) => HandleResult::NOT_HANDLED.with_error(e),
            },
        )
    }

    /// Go's inference (`methodIntercept.Invoke` and `Resolves`): resolves every
    /// instance of the handler type through the composer (its constructor, a
    /// `#[provides]` method returning it, its lifestyle, ..), but not the registered
    /// instances answering for their own type (Go's `provides.Explicit`), then offers
    /// `cb` to the bindings at `methods` of each instance, stopping after the first
    /// that handles it unless greedy. Every instance is resolved, as Go does, even
    /// when only the first is used.
    ///
    /// For a [`Provides`] callback the handler is resolved as part of resolving the
    /// requested key (under its frame, as `binding` would push it), so cycles through
    /// the handler's construction are still detected.
    async fn infer(
        &self,
        descriptor: &HandlerDescriptor,
        binding: &Binding,
        methods: &[usize],
        cb: &mut Callback<'_>,
        greedy: bool,
        composer: &Composer,
    ) -> HandleResult {
        let mut resolves = Callback::provides(descriptor.own_key()).many().explicit();
        let resolved = if cb.policy().is::<Provides>() {
            let open = binding
                .is_open()
                .then_some(binding as *const Binding as usize);
            composer
                .push(cb.key().clone(), binding.binding_lifestyle(), open)
                .handle(&mut resolves, true)
                .await
        } else {
            composer.handle(&mut resolves, true).await
        };
        if let Some(e) = resolved.into_error() {
            return HandleResult::NOT_HANDLED.with_error(e);
        }
        let instances = resolves.into_results();
        let forks = greedy && instances.len() > 1;
        let mut sources = instances.into_iter().map(Source::Instance);
        offer_each!(
            cb,
            greedy: greedy,
            forks: forks,
            next: |_| sources.next(),
            offer: |source, cb| {
                descriptor
                    .dispatch_bindings(
                        methods.iter().copied(),
                        &source,
                        cb,
                        greedy,
                        composer,
                        &self.filters,
                    )
                    .await
            },
        )
    }
}

/// What [`Registry::dispatch_type`] does for a matching binding.
enum TypeStep<'a> {
    /// Runs the constructor binding at this index.
    Construct(usize),
    /// Infers the handler; the binding is the first that needs it.
    Infer(&'a Binding),
    Fail(Error),
}

impl Handler for Registry {
    async fn handle(
        &self,
        cb: &mut Callback<'_>,
        greedy: bool,
        composer: &Composer,
    ) -> HandleResult {
        let slots = self.candidates(cb, composer);
        // Consecutive slots of one entry go together.
        let mut groups = slots.chunk_by(|(a, _), (b, _)| a == b);
        let forks = greedy && slots.first().map(|s| s.0) != slots.last().map(|s| s.0);
        offer_each!(
            cb,
            greedy: greedy,
            forks: forks,
            next: |_| groups.find_map(|group| {
                let entry = self.entries.get(group.first()?.0)?;
                let indices: Vec<usize> = group.iter().map(|&(_, b)| b).collect();
                Some((entry, indices))
            }),
            offer: |(entry, indices), cb| match entry {
                Entry::Instance {
                    descriptor,
                    instance,
                } => {
                    let source = Source::Instance(instance.clone());
                    let indices = indices.into_iter();
                    descriptor
                        .dispatch_bindings(indices, &source, cb, greedy, composer, &self.filters)
                        .await
                }
                Entry::Type { descriptor } => {
                    self.dispatch_type(descriptor, &indices, cb, greedy, composer)
                        .await
                }
                Entry::Raw(handler) => handler.dyn_handle(cb, greedy, composer).await,
            },
        )
    }
}

impl fmt::Debug for Setup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Setup")
            .field("entries", &self.entries.len())
            .field("filters", &self.filters)
            .field("without_inference", &self.without_inference)
            .field("layers", &self.layers.len())
            .field("upcasts", &self.upcasts)
            .field("features", &self.features.len())
            .field("errors", &self.errors)
            .finish_non_exhaustive()
    }
}
