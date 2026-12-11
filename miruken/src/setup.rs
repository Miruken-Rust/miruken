use std::any::TypeId;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

use crate::binding::{BindingKind, Source};
use crate::composer::DynHandler;
use crate::layer::Layer;
use crate::upcast::Upcasts;
use crate::{
    Binding, Callback, Composer, Context, Describe, Filter, FilterSpec, HandleResult, Handler,
    HandlerDescriptor, Implements, Instance, Key, Options, PolicyRef, Provides, Upcast,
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

    /// A filter applied to every `#[handles]` binding, resolved through the composer.
    pub fn filter<F: Filter>(self) -> Self {
        self.filter_spec(FilterSpec::of::<F>())
    }

    pub fn filter_spec(mut self, spec: FilterSpec) -> Self {
        self.filters.push(spec);
        self
    }

    /// Applies a [`Feature`] (Go's `setup.New(feature, ..)`), e.g. `miruken::api::Feature`.
    pub fn install(self, feature: impl Feature) -> Self {
        feature.install(self)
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

    /// The root [`Context`].
    pub fn build(self) -> Context {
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
        let mut result = HandleResult::NOT_HANDLED;
        let mut inferred = false;
        for &index in indices {
            if result.is_stop() || (result.is_handled() && !greedy) {
                break;
            }
            let Some(binding) = descriptor.bindings().get(index) else {
                continue;
            };
            if !binding.matches(cb, composer, descriptor.type_name(), greedy) {
                continue;
            }
            let r = if binding.binding_kind() == BindingKind::Constructor {
                descriptor
                    .dispatch_bindings(
                        [index],
                        &Source::Construct,
                        cb,
                        greedy,
                        composer,
                        &self.filters,
                    )
                    .await
            } else {
                if inferred {
                    continue;
                }
                if provides {
                    // Only constructors answer for the handler's own type: inferring
                    // it would resolve the type to provide itself.
                    if cb.key() == &descriptor.own_key() {
                        continue;
                    }
                    match descriptor.provides_guard(binding, cb, composer) {
                        Ok(true) => {}
                        Ok(false) => continue,
                        Err(e) => {
                            result = result.or(HandleResult::NOT_HANDLED.with_error(e));
                            continue;
                        }
                    }
                }
                inferred = true;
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
            };
            result = result.or(r);
        }
        result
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
        let mut result = HandleResult::NOT_HANDLED;
        for instance in resolves.into_results() {
            if result.is_stop() || (result.is_handled() && !greedy) {
                break;
            }
            let r = descriptor
                .dispatch_bindings(
                    methods.iter().copied(),
                    &Source::Instance(instance),
                    cb,
                    greedy,
                    composer,
                    &self.filters,
                )
                .await;
            result = result.or(r);
        }
        result
    }
}

impl Handler for Registry {
    async fn handle(
        &self,
        cb: &mut Callback<'_>,
        greedy: bool,
        composer: &Composer,
    ) -> HandleResult {
        let slots = self.candidates(cb, composer);
        let mut result = HandleResult::NOT_HANDLED;
        let mut rest = slots.as_slice();
        while let Some(&(e, _)) = rest.first() {
            if result.is_stop() || (result.is_handled() && !greedy) {
                break;
            }
            let len = rest.iter().take_while(|(entry, _)| *entry == e).count();
            let (group, tail) = rest.split_at(len);
            rest = tail;
            let indices: Vec<usize> = group.iter().map(|&(_, b)| b).collect();
            let Some(entry) = self.entries.get(e) else {
                continue;
            };
            let r = match entry {
                Entry::Instance {
                    descriptor,
                    instance,
                } => {
                    let source = Source::Instance(instance.clone());
                    descriptor
                        .dispatch_bindings(indices, &source, cb, greedy, composer, &self.filters)
                        .await
                }
                Entry::Type { descriptor } => {
                    self.dispatch_type(descriptor, &indices, cb, greedy, composer)
                        .await
                }
                Entry::Raw(handler) => handler.dyn_handle(cb, greedy, composer).await,
            };
            result = result.or(r);
        }
        result
    }
}

/// A reusable bundle of registrations (Go's `setup.Feature`).
pub trait Feature {
    fn install(self, setup: Setup) -> Setup;
}

impl fmt::Debug for Setup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Setup")
            .field("entries", &self.entries.len())
            .field("filters", &self.filters)
            .field("without_inference", &self.without_inference)
            .field("layers", &self.layers.len())
            .field("upcasts", &self.upcasts)
            .finish_non_exhaustive()
    }
}
