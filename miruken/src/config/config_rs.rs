//! A [`Provider`] over the `config` crate (Go's `config/koanf`).

use std::fmt;

use serde_json::Value;

use super::{convert_slices, flatten, Provider};
use crate::Error;

/// A [`Provider`] over a [`config::Config`](::config_rs::Config) (files, environment
/// and the other sources of the `config` crate), the analogue of Go's `koanf.P(k)`.
///
/// Objects whose keys are all integers are turned into arrays with
/// [`convert_slices`](super::convert_slices), so `APP__DATABASES__0__NAME` loads into
/// a `Vec` (Go applies `ConvertSlices` through koanf's merge function). The `config`
/// crate lowercases environment keys, and reads environment values as strings unless
/// `Environment::try_parsing(true)` is set.
///
/// ```
/// use miruken::config::{self, ConfigRsProvider, Settings};
/// use miruken::{block_on, Setup};
/// use serde::Deserialize;
///
/// #[derive(Deserialize)]
/// struct Server {
///     port: u16,
/// }
///
/// impl Settings for Server {}
///
/// let env = [("APP__SERVER__PORT".to_owned(), "8080".to_owned())].into();
/// let source = config_rs::Config::builder()
///     .add_source(
///         config_rs::Environment::with_prefix("APP")
///             .separator("__")
///             .try_parsing(true)
///             .source(Some(env)),
///     )
///     .build()?;
/// let ctx = Setup::new()
///     .install(config::Feature::new(ConfigRsProvider::new(source)))
///     .build();
/// let server = block_on(ctx.config::<Server>("server"))?;
/// assert_eq!(server.port, 8080);
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub struct ConfigRsProvider(pub ::config_rs::Config);

impl ConfigRsProvider {
    pub fn new(config: ::config_rs::Config) -> Self {
        ConfigRsProvider(config)
    }
}

impl Provider for ConfigRsProvider {
    fn get(&self, path: Option<&str>, flat: bool) -> Result<Value, Error> {
        let result = match path {
            None => self.0.clone().try_deserialize::<Value>(),
            Some(path) => self.0.get::<Value>(path),
        };
        let mut value = match result {
            Ok(value) => value,
            Err(::config_rs::ConfigError::NotFound(_)) => Value::Null,
            Err(e) => return Err(Error::Config(e.to_string())),
        };
        convert_slices(&mut value);
        Ok(if flat { flatten(value) } else { value })
    }
}

impl fmt::Debug for ConfigRsProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ConfigRsProvider").field(&self.0).finish()
    }
}

impl From<::config_rs::Config> for ConfigRsProvider {
    fn from(config: ::config_rs::Config) -> Self {
        ConfigRsProvider(config)
    }
}
