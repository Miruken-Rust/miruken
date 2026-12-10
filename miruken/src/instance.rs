use std::any::{type_name, Any, TypeId};
use std::fmt;
use std::sync::Arc;

/// A type-erased, shareable value produced by a binding.
///
/// Internally it always stores an `Arc<T>` (boxed once more as `dyn Any`), which is what
/// lets unsized values like `Arc<dyn Logging>` travel through the untyped pipeline and
/// be recovered with [`Instance::get`].
#[derive(Clone)]
pub struct Instance {
    value: Arc<dyn Any + Send + Sync>,
    type_id: TypeId,
    type_name: &'static str,
    /// Reaches the `T` inside for sized values (set by [`Instance::new`]).
    deref: Option<Deref>,
}

type Deref = fn(&(dyn Any + Send + Sync)) -> &(dyn Any + Send + Sync);

fn deref_arc<T: Any + Send + Sync>(value: &(dyn Any + Send + Sync)) -> &(dyn Any + Send + Sync) {
    match value.downcast_ref::<Arc<T>>() {
        Some(inner) => &**inner,
        None => value,
    }
}

impl Instance {
    /// Wraps an existing `Arc`, which may point to a trait object.
    pub fn of<T: ?Sized + Send + Sync + 'static>(value: Arc<T>) -> Self {
        Instance {
            value: Arc::new(value),
            type_id: TypeId::of::<T>(),
            type_name: type_name::<T>(),
            deref: None,
        }
    }

    /// Wraps an owned value.
    pub fn new<T: Send + Sync + 'static>(value: T) -> Self {
        Instance {
            deref: Some(deref_arc::<T>),
            ..Self::of(Arc::new(value))
        }
    }

    /// The value as `&dyn Any` (with its concrete type), when it was created from an
    /// owned value. Used to send results on as callbacks, e.g. output validation.
    pub fn value_any(&self) -> Option<&(dyn Any + Send + Sync)> {
        self.deref.map(|deref| deref(self.value.as_ref()))
    }

    /// Returns a shared handle if this instance holds a `T`.
    pub fn get<T: ?Sized + Send + Sync + 'static>(&self) -> Option<Arc<T>> {
        self.value.downcast_ref::<Arc<T>>().cloned()
    }

    pub fn is<T: ?Sized + Send + Sync + 'static>(&self) -> bool {
        self.value.is::<Arc<T>>()
    }

    /// Takes ownership of the value if this is the only reference to it.
    pub fn take<T: Send + Sync + 'static>(self) -> Result<T, Instance> {
        let (type_id, type_name, deref) = (self.type_id, self.type_name, self.deref);
        let outer = match self.value.downcast::<Arc<T>>() {
            Ok(outer) => outer,
            Err(value) => {
                return Err(Instance {
                    value,
                    type_id,
                    type_name,
                    deref,
                })
            }
        };
        let inner = match Arc::try_unwrap(outer) {
            Ok(inner) => inner,
            Err(outer) => {
                return Err(Instance {
                    value: outer,
                    type_id,
                    type_name,
                    deref,
                })
            }
        };
        Arc::try_unwrap(inner).map_err(Instance::of)
    }

    pub fn type_name(&self) -> &'static str {
        self.type_name
    }

    /// The [`Key`](crate::Key) of the type this instance holds.
    pub fn key(&self) -> crate::Key {
        crate::Key::Type {
            id: self.type_id,
            name: self.type_name,
        }
    }
}

impl fmt::Debug for Instance {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Instance<{}>", self.type_name)
    }
}
