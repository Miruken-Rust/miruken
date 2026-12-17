use std::any::{type_name, TypeId};
use std::borrow::Cow;
use std::fmt;
use std::hash::{Hash, Hasher};

/// Identifies what a binding handles or provides.
///
/// Go miruken keys bindings by `reflect.Type` or by an arbitrary value (usually a
/// string from a `key:"..."` tag). Rust has no runtime reflection, so types are keyed
/// by [`TypeId`] (which also works for trait objects such as `dyn Logging`).
#[derive(Clone)]
#[non_exhaustive]
pub enum Key {
    /// A concrete or trait-object type.
    Type { id: TypeId, name: &'static str },
    /// A string key, e.g. `#[provides(key = "Foo")]`.
    Name(Cow<'static, str>),
    /// A (source, target) pair for bivariant policies such as `#[maps]`.
    Pair(Box<Key>, Box<Key>),
    /// On a binding, matches any key ("handle everything", open providers); inside a
    /// pair, matches any part.
    Any,
}

impl Key {
    pub fn of<T: ?Sized + 'static>() -> Self {
        Key::Type {
            id: TypeId::of::<T>(),
            name: type_name::<T>(),
        }
    }

    /// The key of `value`'s type.
    pub fn of_val<T: ?Sized + 'static>(_value: &T) -> Self {
        Self::of::<T>()
    }

    pub fn name(name: impl Into<Cow<'static, str>>) -> Self {
        Key::Name(name.into())
    }

    pub fn pair(source: Key, target: Key) -> Self {
        Key::Pair(Box::new(source), Box::new(target))
    }

    pub fn is<T: ?Sized + 'static>(&self) -> bool {
        matches!(self, Key::Type { id, .. } if *id == TypeId::of::<T>())
    }

    /// Whether a binding with this key answers a callback with `requested`:
    /// [`Key::Any`] is a wildcard, pairs match part by part, anything else by equality.
    pub fn accepts(&self, requested: &Key) -> bool {
        match (self, requested) {
            (Key::Any, _) => true,
            (Key::Pair(s1, t1), Key::Pair(s2, t2)) => s1.accepts(s2) && t1.accepts(t2),
            _ => self == requested,
        }
    }

    /// How many parts of the key are [`Key::Any`].
    pub(crate) fn wildcards(&self) -> u8 {
        match self {
            Key::Any => 1,
            Key::Pair(source, target) => source.wildcards().saturating_add(target.wildcards()),
            _ => 0,
        }
    }
}

/// A string key: `"total".into()` is `Key::name("total")`.
impl From<&'static str> for Key {
    fn from(name: &'static str) -> Self {
        Key::name(name)
    }
}

impl From<String> for Key {
    fn from(name: String) -> Self {
        Key::name(name)
    }
}

impl From<Cow<'static, str>> for Key {
    fn from(name: Cow<'static, str>) -> Self {
        Key::Name(name)
    }
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Key::Type { id: a, .. }, Key::Type { id: b, .. }) => a == b,
            (Key::Name(a), Key::Name(b)) => a == b,
            (Key::Pair(s1, t1), Key::Pair(s2, t2)) => s1 == s2 && t1 == t2,
            (Key::Any, Key::Any) => true,
            _ => false,
        }
    }
}

impl Eq for Key {}

impl Hash for Key {
    fn hash<H: Hasher>(&self, state: &mut H) {
        match self {
            Key::Type { id, .. } => (0u8, id).hash(state),
            Key::Name(n) => (1u8, n).hash(state),
            Key::Any => 2u8.hash(state),
            Key::Pair(s, t) => (3u8, s, t).hash(state),
        }
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Key::Type { name, .. } => f.write_str(name),
            Key::Name(n) => write!(f, "{n:?}"),
            Key::Any => f.write_str("*"),
            Key::Pair(s, t) => write!(f, "{s} -> {t}"),
        }
    }
}
