//! Typed configuration injected as dependencies (Go's `config` package).
//!
//! Install [`Feature`] with a [`Provider`] of configuration data, implement [`Settings`]
//! for your configuration structs, and ask for them with a [`Load<T>`] parameter.
//! `#[meta(config::Path("server"))]` loads from a dotted path instead of the root, and
//! `#[meta(config::Flat)]` lets the struct name dotted keys (`"services.url"`).
//!
//! Loaded configurations are deserialized with serde, checked with
//! [`Settings::validate`] and cached per type, path and flatness, so every `Load<T>` of
//! the same configuration shares one `Arc<T>`.
//!
//! ```
//! use miruken::config::{self, Load, Settings, ValueProvider};
//! use miruken::{block_on, handler, Setup};
//! use serde::Deserialize;
//!
//! #[derive(Deserialize)]
//! struct Server {
//!     port: u16,
//! }
//!
//! impl Settings for Server {
//!     fn validate(&self) -> Result<(), String> {
//!         if self.port == 0 { Err("port is missing".into()) } else { Ok(()) }
//!     }
//! }
//!
//! struct Ping;
//!
//! #[derive(Default)]
//! struct Pinger;
//!
//! #[handler]
//! impl Pinger {
//!     #[handles]
//!     fn ping(&self, _: &Ping, #[meta(config::Path("server"))] server: Load<Server>) -> u16 {
//!         server.port
//!     }
//! }
//!
//! let provider = ValueProvider::new(serde_json::json!({ "server": { "port": 8080 } }));
//! let ctx = Setup::new()
//!     .handler::<Pinger>()
//!     .install(config::Feature::new(provider))
//!     .build();
//! let port: u16 = block_on(ctx.request(&Ping))?;
//! assert_eq!(port, 8080);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

use std::any::{type_name, TypeId};
use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::ops::Deref;
use std::sync::{Arc, Mutex};

use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

use crate::{handler, Composer, DepSpec, Dependency, Error, Instance, Setup};

#[cfg(feature = "config-rs")]
mod config_rs;
#[cfg(feature = "config-rs")]
pub use self::config_rs::ConfigRsProvider;

// ==================================================================== provider

/// A source of configuration data (Go's `config.Provider`).
///
/// Go's providers unmarshal straight into the output; here they return the data as a
/// [`serde_json::Value`] and the factory deserializes it.
pub trait Provider: Send + Sync + 'static {
    /// The configuration at `path` (`.`-separated; `None` is the root).
    ///
    /// A path that doesn't exist returns [`Value::Null`]. With `flat`, the objects
    /// under `path` are flattened into dotted keys (`{"services.url": ..}`), so a
    /// struct can name nested values directly (Go's koanf `FlatPaths`); arrays are
    /// kept as values.
    fn get(&self, path: Option<&str>, flat: bool) -> Result<Value, Error>;
}

/// A [`Provider`] over an in-memory json value.
#[derive(Debug, Clone)]
pub struct ValueProvider(pub Value);

impl ValueProvider {
    pub fn new(value: Value) -> Self {
        ValueProvider(value)
    }
}

impl Provider for ValueProvider {
    fn get(&self, path: Option<&str>, flat: bool) -> Result<Value, Error> {
        let value = select(&self.0, path).cloned().unwrap_or(Value::Null);
        Ok(if flat { flatten(value) } else { value })
    }
}

/// The value at a `.`-separated path: object keys, or indices into arrays.
pub(crate) fn select<'a>(value: &'a Value, path: Option<&str>) -> Option<&'a Value> {
    let Some(path) = path.filter(|p| !p.is_empty()) else {
        return Some(value);
    };
    path.split('.')
        .try_fold(value, |current, segment| match current {
            Value::Object(map) => map.get(segment),
            Value::Array(items) => segment.parse::<usize>().ok().and_then(|i| items.get(i)),
            _ => None,
        })
}

/// Flattens nested objects into one object with dotted keys. Arrays and scalars are
/// leaves; a value that isn't an object is returned unchanged.
pub(crate) fn flatten(value: Value) -> Value {
    fn walk(prefix: &str, value: Value, out: &mut Map<String, Value>) {
        match value {
            Value::Object(map) if !map.is_empty() => {
                for (key, value) in map {
                    let key = if prefix.is_empty() {
                        key
                    } else {
                        format!("{prefix}.{key}")
                    };
                    walk(&key, value, out);
                }
            }
            other => {
                out.insert(prefix.to_owned(), other);
            }
        }
    }
    match value {
        Value::Object(map) => {
            let mut out = Map::new();
            for (key, value) in map {
                walk(&key, value, &mut out);
            }
            Value::Object(out)
        }
        other => other,
    }
}

/// Turns objects whose keys are all integers into arrays, recursively (Go's koanf
/// `ConvertSlices`).
///
/// Sources such as environment variables can only express arrays as indexed keys
/// (`APP__DATABASES__0__NAME`), which arrive as `{"databases": {"0": {..}}}`. Missing
/// indices of a sparse object are filled with `null`. Empty objects are left alone.
pub fn convert_slices(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.values_mut().for_each(convert_slices);
            if map.is_empty() {
                return;
            }
            let indices: Option<Vec<usize>> = map.keys().map(|k| k.parse().ok()).collect();
            let Some(indices) = indices else {
                return;
            };
            let len = indices.iter().max().map_or(0, |max| max + 1);
            let mut items = vec![Value::Null; len];
            let values = std::mem::take(map).into_iter().map(|(_, v)| v);
            for (index, item) in indices.into_iter().zip(values) {
                if let Some(slot) = items.get_mut(index) {
                    *slot = item;
                }
            }
            *value = Value::Array(items);
        }
        Value::Array(items) => items.iter_mut().for_each(convert_slices),
        _ => {}
    }
}

// ==================================================================== settings

/// A type that can be loaded as configuration.
///
/// [`validate`](Settings::validate) runs after deserializing (Go calls a `Validate()`
/// method when the configuration has one); an error becomes [`Error::Config`].
///
/// Implemented for strings, numbers, `bool`, [`serde_json::Value`] and json maps, and
/// for `Option`, `Vec`, `HashMap<String, _>` and `BTreeMap<String, _>` of settings.
/// `Option<T>` loads `None` from a missing path.
pub trait Settings: DeserializeOwned + Send + Sync + 'static {
    fn validate(&self) -> Result<(), String> {
        Ok(())
    }
}

macro_rules! plain_settings {
    ($($t:ty),* $(,)?) => {$(impl Settings for $t {})*};
}

plain_settings!(
    String,
    bool,
    i8,
    i16,
    i32,
    i64,
    i128,
    isize,
    u8,
    u16,
    u32,
    u64,
    u128,
    usize,
    f32,
    f64,
    Value,
    Map<String, Value>,
);

impl<T: Settings> Settings for Option<T> {
    fn validate(&self) -> Result<(), String> {
        self.as_ref().map_or(Ok(()), Settings::validate)
    }
}

impl<T: Settings> Settings for Vec<T> {
    fn validate(&self) -> Result<(), String> {
        self.iter().try_for_each(Settings::validate)
    }
}

impl<T: Settings> Settings for HashMap<String, T> {
    fn validate(&self) -> Result<(), String> {
        self.values().try_for_each(Settings::validate)
    }
}

impl<T: Settings> Settings for BTreeMap<String, T> {
    fn validate(&self) -> Result<(), String> {
        self.values().try_for_each(Settings::validate)
    }
}

// ==================================================================== metadata

/// Parameter metadata: load from this `.`-separated path instead of the root
/// (`#[meta(config::Path("server"))]`, Go's `config.Load `path:"server"``).
/// An empty path is the root.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Path(pub &'static str);

/// Parameter metadata: the configuration's keys are dotted paths
/// (`#[meta(config::Flat)]`, Go's `path:",flat"`). See [`Provider::get`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Flat;

// ==================================================================== load

/// A configuration dependency (Go's `_ *struct{ config.Load }; cfg T`).
///
/// It derefs to the loaded `T`. Its path comes from [`Path`] metadata, and [`Flat`]
/// metadata loads with dotted keys. Resolution fails with [`Error::Config`] when the
/// configuration doesn't deserialize or validate (including a path that doesn't
/// exist, unless `T` accepts `null`), and with a soft [`Error::Unresolved`] when the
/// [`Feature`] isn't installed.
pub struct Load<T>(Arc<T>);

impl<T> Load<T> {
    pub fn new(value: Arc<T>) -> Self {
        Load(value)
    }

    /// The shared configuration.
    pub fn arc(&self) -> &Arc<T> {
        &self.0
    }

    pub fn into_inner(self) -> Arc<T> {
        self.0
    }
}

impl<T> Deref for Load<T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.0
    }
}

impl<T> Clone for Load<T> {
    fn clone(&self) -> Self {
        Load(self.0.clone())
    }
}

impl<T: fmt::Debug> fmt::Debug for Load<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Load").field(&self.0).finish()
    }
}

impl<T: Settings> Dependency for Load<T> {
    async fn resolve(composer: &Composer, spec: &DepSpec) -> Result<Self, Error> {
        let path = spec.metadata::<Path>().map(|p| p.0);
        let flat = spec.metadata::<Flat>().is_some();
        let factory = composer.resolve::<ConfigFactory>().await?.ok_or_else(|| {
            Error::unresolved(
                format!("{} ({})", spec.name(), type_name::<T>()),
                "the config feature is not installed",
            )
        })?;
        factory.load::<T>(path, flat).map(Load)
    }
}

impl Composer {
    /// Loads the configuration at `path` (`""` is the root), as a [`Load<T>`]
    /// parameter would (Go's `provides.Type[T](h, &config.Load{Path: path})`).
    ///
    /// Fails with [`Error::NotHandled`] when the config [`Feature`] isn't installed.
    pub async fn config<T: Settings>(&self, path: &str) -> Result<Arc<T>, Error> {
        self.require::<ConfigFactory>()
            .await?
            .load(Some(path), false)
    }

    /// Like [`config`](Composer::config), but with dotted keys (see [`Flat`]).
    pub async fn config_flat<T: Settings>(&self, path: &str) -> Result<Arc<T>, Error> {
        self.require::<ConfigFactory>()
            .await?
            .load(Some(path), true)
    }
}

// ==================================================================== factory

type CacheKey = (TypeId, Option<String>, bool);

/// Loads, validates and caches configurations from a [`Provider`] (Go's
/// `config.Factory`). [`Feature`] makes it resolvable.
pub struct ConfigFactory {
    provider: Box<dyn Provider>,
    cache: Mutex<HashMap<CacheKey, Instance>>,
}

impl ConfigFactory {
    pub fn new(provider: impl Provider) -> Self {
        ConfigFactory {
            provider: Box::new(provider),
            cache: Mutex::new(HashMap::new()),
        }
    }

    /// Loads `T` at `path` (`None` or `""` is the root), from the cache if it was
    /// loaded before.
    pub fn load<T: Settings>(&self, path: Option<&str>, flat: bool) -> Result<Arc<T>, Error> {
        let path = path.filter(|p| !p.is_empty());
        let key = (TypeId::of::<T>(), path.map(str::to_owned), flat);
        if let Some(cached) = self.cached::<T>(&key) {
            return Ok(cached);
        }
        let value = self.provider.get(path, flat)?;
        let config: T = serde_json::from_value(value).map_err(|e| {
            Error::Config(format!(
                "{} at {}: {e}",
                type_name::<T>(),
                path.map_or_else(|| "the root".to_owned(), |p| format!("`{p}`"))
            ))
        })?;
        config.validate().map_err(Error::Config)?;
        let config = Arc::new(config);
        // Two loads racing both build it; the first one cached wins, so every caller
        // shares one instance.
        let mut cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let entry = cache
            .entry(key)
            .or_insert_with(|| Instance::of(config.clone()));
        Ok(entry.get::<T>().unwrap_or(config))
    }

    fn cached<T: Settings>(&self, key: &CacheKey) -> Option<Arc<T>> {
        let cache = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        cache.get(key).and_then(Instance::get::<T>)
    }
}

impl fmt::Debug for ConfigFactory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let cached = self.cache.lock().map_or(0, |c| c.len());
        f.debug_struct("ConfigFactory")
            .field("cached", &cached)
            .finish_non_exhaustive()
    }
}

/// Provides the [`ConfigFactory`].
struct Configs(Arc<ConfigFactory>);

#[handler(no_constructor)]
impl Configs {
    #[provides]
    fn factory(&self) -> Arc<ConfigFactory> {
        self.0.clone()
    }
}

/// Installs configuration support over a [`Provider`] (Go's `config.Feature`).
#[must_use]
pub struct Feature {
    factory: ConfigFactory,
}

impl Feature {
    pub fn new(provider: impl Provider) -> Self {
        Feature {
            factory: ConfigFactory::new(provider),
        }
    }
}

impl crate::Feature for Feature {
    fn install(self, setup: Setup) -> Setup {
        setup.instance(Configs(Arc::new(self.factory)))
    }
}

impl fmt::Debug for Feature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Feature")
            .field("factory", &self.factory)
            .finish()
    }
}
