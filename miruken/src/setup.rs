use std::any::TypeId;
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::sync::Arc;

use crate::binding::{BindingKind, Rank, Source};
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
    /// A hand-written handler that takes its turn as a type whose bindings accept anything
    /// would: see [`Setup::catch_all`].
    CatchAll(Box<dyn DynHandler>),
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

    /// Registers an existing handler instance. Instances are offered a callback before the
    /// handler types, in registration order (Go's `Handlers`).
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

    /// Registers a hand-written [`Handler`], which takes its turn with the
    /// [instances](Self::instance), before the handler types.
    pub fn raw(mut self, handler: impl Handler) -> Self {
        self.entries.push(Entry::Raw(Box::new(handler)));
        self
    }

    /// Registers a hand-written [`Handler`] that comes with the handler types, among their
    /// least specific bindings. It is for the validators Go registers as a spec taking
    /// `any`: the application's own rules come first.
    pub(crate) fn catch_all(mut self, handler: impl Handler) -> Self {
        self.entries.push(Entry::CatchAll(Box::new(handler)));
        self
    }

    /// Validates `T` with its own [`ValidateMe`] rules, alongside its `#[validates]`
    /// methods (Go's `OpenValidator`, which finds such types at runtime). It has no
    /// group, so a validation that asks for groups skips it. Registering a type again does
    /// nothing.
    pub fn validate_me<T: ValidateMe + 'static>(mut self) -> Self {
        if self.types.insert(TypeId::of::<SelfValidator<T>>()) {
            self.catch_all(SelfValidator::<T>::new())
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
type Position = (usize, usize);

/// A candidate for a callback. They sort in dispatch order.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Slot {
    /// Where the entry comes: at its own position, except that the types come together,
    /// after everything else.
    place: usize,
    rank: Rank,
    entry: usize,
    binding: usize,
}

/// The bindings of one policy.
#[derive(Default)]
struct PolicyIndex {
    /// By key, for keys matched by equality.
    exact: HashMap<Key, Vec<Position>>,
    /// Bindings whose key holds [`Key::Any`]: they are checked for every key.
    wild: Vec<(Rank, Position)>,
}

/// Dispatches callbacks to the registered handlers.
///
/// Instances and raw handlers come first, in registration order, then the types, as in Go
/// (`setup.Builder`: "Context overrides"). The types act as one handler, whose bindings are tried from the most specific
/// to the least: the callback's own key, then those related by a declared upcast, then
/// [`Key::Any`]. Equals keep their registration order. They are dispatched through
/// inference (Go's `inferenceHandler`, `infer.go`): see [`Registry::infer`].
///
/// Bindings are indexed by policy and key, so a callback visits only those that can
/// match it, plus the raw handlers.
struct Registry {
    entries: Vec<Entry>,
    filters: Arc<[FilterSpec]>,
    index: HashMap<PolicyRef, PolicyIndex>,
    /// The entries of raw handlers, which see every callback.
    raw: Vec<usize>,
}

impl Registry {
    fn new(entries: Vec<Entry>, filters: Arc<[FilterSpec]>, infer: bool) -> Self {
        let mut index: HashMap<PolicyRef, PolicyIndex> = HashMap::new();
        let mut raw = Vec::new();
        for (e, entry) in entries.iter().enumerate() {
            let (descriptor, by_type) = match entry {
                Entry::Instance { descriptor, .. } => (descriptor, false),
                Entry::Type { descriptor } => (descriptor, true),
                Entry::Raw(_) | Entry::CatchAll(_) => {
                    raw.push(e);
                    continue;
                }
            };
            for (b, binding) in descriptor.bindings().iter().enumerate() {
                if by_type && !infer && binding.binding_kind() != BindingKind::Constructor {
                    continue;
                }
                let policy = index.entry(binding.policy()).or_default();
                match Rank::accepting(binding.key()) {
                    rank @ Rank::Wild(_) => policy.wild.push((rank, (e, b))),
                    _ => policy
                        .exact
                        .entry(binding.key().clone())
                        .or_default()
                        .push((e, b)),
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

    /// The slots that may match `cb`, in dispatch order: those of its key, of the keys
    /// related to it by a declared upcast and of the keys with an `Any`, and the raw
    /// handlers. The slots of an instance are consecutive; those of a type may not be.
    fn candidates(&self, cb: &Callback<'_>, composer: &Composer) -> Vec<Slot> {
        let slot = |rank, (entry, binding)| Slot {
            place: match self.entries.get(entry) {
                Some(Entry::Type { .. } | Entry::CatchAll(_)) => self.entries.len(),
                _ => entry,
            },
            rank,
            entry,
            binding,
        };
        let mut slots: Vec<Slot> = self
            .raw
            .iter()
            .map(|&entry| match self.entries.get(entry) {
                Some(Entry::CatchAll(_)) => slot(Rank::Wild(1), (entry, 0)),
                _ => slot(Rank::Exact, (entry, 0)),
            })
            .collect();
        if let Some(policy) = self.index.get(&cb.policy()) {
            let keyed = |key: &Key, rank| {
                let positions = policy.exact.get(key).into_iter().flatten();
                positions.map(move |&position| slot(rank, position))
            };
            slots.extend(keyed(cb.key(), Rank::Exact));
            let upcasts = composer.upcasts();
            if !upcasts.is_empty() {
                for key in upcasts.related(cb.policy().variance(), cb.key()) {
                    slots.extend(keyed(&key, Rank::Upcast));
                }
            }
            slots.extend(policy.wild.iter().map(|&(rank, at)| slot(rank, at)));
        }
        if slots.len() > 1 {
            slots.sort_unstable();
        }
        slots
    }

    /// The next thing to offer `cb` to, taken from the front of `slots`. `all` holds every
    /// candidate, and `inferred` the types already inferred in this dispatch that have
    /// slots left.
    fn next_step<'a>(
        &'a self,
        slots: &mut &[Slot],
        all: &[Slot],
        inferred: &mut Vec<usize>,
        cb: &Callback<'_>,
        greedy: bool,
        composer: &Composer,
    ) -> Option<Step<'a>> {
        while let Some((&slot, rest)) = slots.split_first() {
            let step = match self.entries.get(slot.entry)? {
                Entry::Raw(handler) | Entry::CatchAll(handler) => {
                    *slots = rest;
                    Some(Step::Raw(handler.as_ref()))
                }
                Entry::Instance {
                    descriptor,
                    instance,
                } => {
                    let run = slots.iter().take_while(|s| s.entry == slot.entry);
                    let bindings: Vec<usize> = run.map(|s| s.binding).collect();
                    *slots = &slots[bindings.len()..];
                    Some(Step::Instance(descriptor, instance, bindings))
                }
                Entry::Type { descriptor } => {
                    *slots = rest;
                    if inferred.contains(&slot.entry) {
                        continue;
                    }
                    let step = self.type_step(descriptor, slot, all, cb, greedy, composer);
                    let again = || rest.iter().any(|s| s.entry == slot.entry);
                    if matches!(step, Some(Step::Infer(..))) && again() {
                        inferred.push(slot.entry);
                    }
                    step
                }
            };
            if step.is_some() {
                return step;
            }
        }
        None
    }

    /// What to do for the binding of a handler type at `slot`, if it matches `cb`. A
    /// constructor binding runs directly: it creates the handler. Any other makes the
    /// registry infer the handler, which offers `cb` to all the type's methods among the
    /// candidates, so it happens once per dispatch (Go's `inferenceGuard`).
    fn type_step<'a>(
        &self,
        descriptor: &'a HandlerDescriptor,
        slot: Slot,
        all: &[Slot],
        cb: &Callback<'_>,
        greedy: bool,
        composer: &Composer,
    ) -> Option<Step<'a>> {
        let bindings = descriptor.bindings();
        let is_constructor = |index: usize| {
            bindings
                .get(index)
                .is_some_and(|b| b.binding_kind() == BindingKind::Constructor)
        };
        let binding = bindings.get(slot.binding)?;
        if !binding.matches(cb, composer, descriptor.type_name(), greedy) {
            return None;
        }
        if is_constructor(slot.binding) {
            return Some(Step::Construct(descriptor, slot.binding));
        }
        if cb.policy().is::<Provides>() {
            // Only constructors answer for the handler's own type: inferring it would
            // resolve the type to provide itself.
            if cb.key() == &descriptor.own_key() {
                return None;
            }
            match descriptor.provides_guard(binding, cb, composer) {
                Ok(true) => {}
                Ok(false) => return None,
                Err(e) => return Some(Step::Fail(e)),
            }
        }
        let methods = all
            .iter()
            .filter(|s| s.entry == slot.entry && !is_constructor(s.binding))
            .map(|s| s.binding)
            .collect();
        Some(Step::Infer(descriptor, binding, methods))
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

/// One thing [`Registry::handle`] offers a callback to. Binding indices are in dispatch
/// order.
enum Step<'a> {
    Raw(&'a dyn DynHandler),
    /// The bindings at these indices, on a registered instance.
    Instance(&'a HandlerDescriptor, &'a Instance, Vec<usize>),
    /// The constructor binding of a type at this index.
    Construct(&'a HandlerDescriptor, usize),
    /// The methods of a type at these indices, on its inferred instances; the binding is
    /// the one that needs them.
    Infer(&'a HandlerDescriptor, &'a Binding, Vec<usize>),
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
        let entry = slots.first().map(|s| s.entry);
        let forks = greedy && slots.iter().any(|s| Some(s.entry) != entry);
        let mut rest = slots.as_slice();
        let mut inferred = Vec::new();
        offer_each!(
            cb,
            greedy: greedy,
            forks: forks,
            next: |cb| self.next_step(&mut rest, &slots, &mut inferred, cb, greedy, composer),
            offer: |step, cb| match step {
                Step::Raw(handler) => handler.dyn_handle(cb, greedy, composer).await,
                Step::Instance(descriptor, instance, bindings) => {
                    let source = Source::Instance(instance.clone());
                    let bindings = bindings.into_iter();
                    descriptor
                        .dispatch_bindings(bindings, &source, cb, greedy, composer, &self.filters)
                        .await
                }
                Step::Construct(descriptor, index) => {
                    let source = Source::Construct;
                    let binding = std::iter::once(index);
                    descriptor
                        .dispatch_bindings(binding, &source, cb, greedy, composer, &self.filters)
                        .await
                }
                Step::Infer(descriptor, binding, methods) => {
                    self.infer(descriptor, binding, &methods, cb, greedy, composer)
                        .await
                }
                Step::Fail(e) => HandleResult::NOT_HANDLED.with_error(e),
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
