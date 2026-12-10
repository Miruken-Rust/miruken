//! The `config` crate adapter (Go's `config/koanf`).
#![cfg(feature = "config-rs")]

use std::collections::HashMap;

use config_rs::{Config, Environment, File, FileFormat};
use miruken::config::{self, ConfigRsProvider, Load, Settings};
use miruken::{block_on, handler, Error, Setup};
use serde::Deserialize;

fn env(vars: &[(&str, &str)]) -> HashMap<String, String> {
    vars.iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect()
}

fn setup(config: Config) -> Setup {
    Setup::new().install(config::Feature::new(ConfigRsProvider::new(config)))
}

#[derive(Debug, Deserialize)]
struct Server {
    port: u16,
}

impl Settings for Server {}

#[test]
fn environment_source() {
    block_on(async {
        let source = Config::builder()
            .add_source(
                Environment::with_prefix("APP")
                    .separator("__")
                    .try_parsing(true)
                    .source(Some(env(&[("APP__SERVER__PORT", "8080")]))),
            )
            .build()
            .unwrap();
        let ctx = setup(source).build();
        let server = ctx.config::<Server>("server").await.unwrap();
        assert_eq!(server.port, 8080);
    });
}

// Go's `Env` scenario. The `config` crate lowercases environment keys.
#[derive(Debug, Deserialize)]
struct AppConfig {
    env: String,
    databases: Vec<DatabaseConfig>,
    services: ServiceConfig,
}

#[derive(Debug, Deserialize)]
struct ServiceConfig {
    eventstoreurl: String,
    customerurl: String,
}

#[derive(Debug, Deserialize)]
struct DatabaseConfig {
    name: String,
    connectionstring: String,
    timeout: String,
}

impl Settings for AppConfig {
    fn validate(&self) -> Result<(), String> {
        if self.env.is_empty() {
            return Err("environment is missing".into());
        }
        Ok(())
    }
}

#[test]
fn environment_with_indexed_arrays() {
    block_on(async {
        let vars = env(&[
            ("Miruken__Env", "local"),
            ("Miruken__Services__EventStoreUrl", "http://gateway/events"),
            ("Miruken__Services__CustomerUrl", "http://gateway/customer"),
            ("Miruken__Databases__0__Name", "mongo"),
            (
                "Miruken__Databases__0__ConnectionString",
                "mongodb://mongodb0.example.com:27017",
            ),
            ("Miruken__Databases__0__Timeout", "5h30m40s"),
            ("Miruken__Databases__1__Name", "sql"),
            (
                "Miruken__Databases__1__ConnectionString",
                "Server=localhost;Database=Customers;User Id=user",
            ),
            ("Miruken__Databases__1__Timeout", "1h10m20s"),
        ]);
        let source = Config::builder()
            .add_source(Environment::default().separator("__").source(Some(vars)))
            .build()
            .unwrap();
        let ctx = setup(source).build();
        let cfg = ctx.config::<AppConfig>("miruken").await.unwrap();
        assert_eq!(cfg.env, "local");
        assert_eq!(cfg.services.eventstoreurl, "http://gateway/events");
        assert_eq!(cfg.services.customerurl, "http://gateway/customer");
        assert_eq!(cfg.databases.len(), 2);
        assert_eq!(cfg.databases[0].name, "mongo");
        assert_eq!(cfg.databases[1].timeout, "1h10m20s");
        assert_eq!(
            cfg.databases[0].connectionstring,
            "mongodb://mongodb0.example.com:27017"
        );
    });
}

const APP_JSON: &str = r#"{
  "env": "develop",
  "services": { "eventStoreUrl": "http://gateway/events", "customerUrl": "http://gateway/customer" }
}"#;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UrlConfig {
    event_store_url: String,
    customer_url: String,
}

impl Settings for UrlConfig {}

#[derive(Default)]
struct Urls;

#[handler]
impl Urls {
    #[provides]
    fn customer(#[meta(config::Path("services"))] urls: Load<UrlConfig>) -> String {
        urls.customer_url.clone()
    }
}

#[test]
fn file_source_and_overrides() {
    block_on(async {
        let source = Config::builder()
            .add_source(File::from_str(APP_JSON, FileFormat::Json))
            .add_source(
                Environment::with_prefix("APP")
                    .separator("__")
                    .source(Some(env(&[("APP__ENV", "staging")]))),
            )
            .build()
            .unwrap();
        let ctx = setup(source).handler::<Urls>().build();

        let env = ctx.config::<String>("env").await.unwrap();
        assert_eq!(*env, "staging");
        let urls = ctx.config::<UrlConfig>("services").await.unwrap();
        assert_eq!(urls.event_store_url, "http://gateway/events");
        let customer = ctx.require::<String>().await.unwrap();
        assert_eq!(*customer, "http://gateway/customer");

        let flat = ctx.config_flat::<serde_json::Value>("").await.unwrap();
        assert_eq!(flat["services.customerUrl"], "http://gateway/customer");
    });
}

#[test]
fn missing_path_is_a_config_error() {
    block_on(async {
        let source = Config::builder()
            .add_source(File::from_str(APP_JSON, FileFormat::Json))
            .build()
            .unwrap();
        let ctx = setup(source).build();
        let err = ctx.config::<Server>("server").await.unwrap_err();
        assert!(matches!(err, Error::Config(_)), "{err}");
        let none = ctx.config::<Option<Server>>("server").await.unwrap();
        assert!(none.is_none());
    });
}
