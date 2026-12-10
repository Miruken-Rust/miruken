use std::any::TypeId;
use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;

use crate::binding::Source;
use crate::composer::DynHandler;
use crate::{
    Callback, Composer, Context, Describe, Filter, FilterSpec, HandleResult, Handler,
    HandlerDescriptor, Instance,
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

    /// Registers every `#[handler]` type linked into the binary.
    #[cfg(feature = "discover")]
    pub fn discover(mut self) -> Self {
        for registration in inventory::iter::<crate::__private::Registration> {
            if self.types.insert((registration.type_id)()) {
                self.entries.push(Entry::Type {
                    descriptor: (registration.describe)(),
                });
            }
        }
        self
    }

    /// The root [`Context`].
    pub fn build(self) -> Context {
        let filters: Arc<[FilterSpec]> = self.filters.into();
        let registry = Registry {
            entries: self.entries,
            filters: filters.clone(),
        };
        Context::from_composer(Composer::new(registry).with_filters(filters))
    }
}

struct Registry {
    entries: Vec<Entry>,
    filters: Arc<[FilterSpec]>,
}

impl Handler for Registry {
    async fn handle(
        &self,
        cb: &mut Callback<'_>,
        greedy: bool,
        composer: &Composer,
    ) -> HandleResult {
        {
            let mut result = HandleResult::NotHandled;
            for entry in &self.entries {
                if result.is_failed() || (result.is_handled() && !greedy) {
                    break;
                }
                let r = match entry {
                    Entry::Instance {
                        descriptor,
                        instance,
                    } => {
                        let source = Source::Instance(instance.clone());
                        descriptor
                            .dispatch(&source, cb, greedy, composer, &self.filters)
                            .await
                    }
                    Entry::Type { descriptor } => {
                        descriptor
                            .dispatch(&Source::Resolve, cb, greedy, composer, &self.filters)
                            .await
                    }
                    Entry::Raw(handler) => handler.dyn_handle(cb, greedy, composer).await,
                };
                result = result.or(r);
            }
            result
        }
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
            .finish_non_exhaustive()
    }
}
