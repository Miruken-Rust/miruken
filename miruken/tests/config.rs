//! Port of miruken-go `config/koanf/test/provider_test.go` (the scenarios that don't
//! depend on koanf), over `ValueProvider`. Its "Env" case is in `config_rs.rs`.
#![cfg(feature = "config")]

use std::sync::{Arc, Mutex};

use miruken::config::{self, convert_slices, Load, Provider, Settings, ValueProvider};
use miruken::{block_on, handler, Composer, Error, Setup};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AppConfig {
    env: String,
    databases: Vec<DatabaseConfig>,
    services: ServiceConfig,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct ServiceConfig {
    event_store_url: String,
    customer_url: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct DatabaseConfig {
    name: String,
    connection_string: String,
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

fn app_config() -> Value {
    json!({
        "env": "develop",
        "databases": [{
            "name": "mongo",
            "connectionString": "mongodb://mongodb0.example.com:27017",
            "timeout": "5h30m40s"
        }, {
            "name": "sql",
            "connectionString": "Server=localhost;Database=Customers;User Id=user",
            "timeout": "1h10m20s"
        }],
        "services": {
            "eventStoreUrl": "http://gateway/events",
            "customerUrl": "http://gateway/customer"
        }
    })
}

fn setup() -> Setup {
    Setup::new().install(config::Feature::new(ValueProvider::new(app_config())))
}

// --- handlers ----------------------------------------------------------------

struct CreateCustomer;
struct CustomerCreated;
struct LoadCustomer;

struct EventStore {
    cfg: Load<AppConfig>,
    published: Mutex<Vec<String>>,
}

#[handler(single)]
impl EventStore {
    /// Go: `Constructor(_ *struct{ config.Load }, cfg AppConfig)`
    #[constructor]
    fn new(cfg: Load<AppConfig>) -> Self {
        EventStore {
            cfg,
            published: Mutex::new(Vec::new()),
        }
    }

    /// Go: `Publish(_ *struct{ handles.It }, _ CustomerCreated, _ *struct{ config.Load }, cfg map[string]any)`
    #[handles]
    fn publish(&self, _: &CustomerCreated, cfg: Load<Value>) {
        let url = cfg["services"]["eventStoreUrl"]
            .as_str()
            .unwrap_or_default();
        self.published.lock().unwrap().push(url.to_owned());
    }
}

#[derive(Default)]
struct Gateway;

#[handler]
impl Gateway {
    #[handles]
    async fn create_customer(
        _: &CreateCustomer,
        cfg: Load<AppConfig>,
        composer: Composer,
    ) -> Result<String, Error> {
        composer.command(&CustomerCreated).await?;
        Ok(cfg.services.customer_url.clone())
    }
}

#[derive(Debug, Deserialize)]
struct Databases {
    databases: Vec<DatabaseConfig>,
}

impl Settings for Databases {}

#[derive(Default)]
struct Repository;

#[handler]
impl Repository {
    /// Go: `config.Load `path:",flat"`` and `config.Load `path:"env"``
    #[handles]
    fn load_customer(
        _: &LoadCustomer,
        #[meta(config::Flat)] cfg: Load<Databases>,
        #[meta(config::Path("env"))] env: Load<String>,
    ) -> String {
        format!("({}) {}", *env, cfg.databases[0].name)
    }
}

// --- Load --------------------------------------------------------------------

#[test]
fn load_resolve() {
    block_on(async {
        let ctx = setup().build();
        let cfg = ctx.config::<AppConfig>("").await.unwrap();
        assert_eq!(cfg.env, "develop");
        assert_eq!(cfg.databases.len(), 2);
        assert_eq!(cfg.databases[1].name, "sql");
        assert_eq!(cfg.databases[0].timeout, "5h30m40s");
        assert_eq!(
            cfg.databases[1].connection_string,
            "Server=localhost;Database=Customers;User Id=user"
        );
    });
}

#[test]
fn load_constructor() {
    block_on(async {
        let ctx = setup().handler::<EventStore>().build();
        let es = ctx.require::<EventStore>().await.unwrap();
        assert_eq!(es.cfg.env, "develop");
    });
}

#[test]
fn load_method() {
    block_on(async {
        let ctx = setup().handler::<Gateway>().handler::<EventStore>().build();
        let url: String = ctx.request(&CreateCustomer).await.unwrap();
        assert_eq!(url, "http://gateway/customer");
        let es = ctx.require::<EventStore>().await.unwrap();
        assert_eq!(*es.published.lock().unwrap(), ["http://gateway/events"]);
    });
}

#[test]
fn load_validate() {
    block_on(async {
        let ctx = setup().build();
        // Go loads the empty configuration at a missing path and fails validation.
        // Here a present path without `env` fails validation the same way.
        let err = ctx.config::<AppConfig>("services").await.unwrap_err();
        assert!(matches!(&err, Error::Config(msg) if msg == "environment is missing"));
        assert_eq!(err.to_string(), "config: environment is missing");
    });
}

#[test]
fn validation_failure_fails_the_handler() {
    #[derive(Default)]
    struct Strict;

    #[handler]
    impl Strict {
        #[handles]
        fn handle(_: &LoadCustomer, #[meta(config::Path("services"))] _cfg: Load<AppConfig>) {}
    }

    block_on(async {
        let ctx = setup().handler::<Strict>().build();
        let err = ctx.command(&LoadCustomer).await.unwrap_err();
        assert!(matches!(err, Error::Config(_)), "{err}");
    });
}

// --- Partial -----------------------------------------------------------------

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UrlConfig {
    event_store_url: String,
    customer_url: String,
}

impl Settings for UrlConfig {}

#[test]
fn partial_path() {
    block_on(async {
        let ctx = setup().build();
        let cfg = ctx.config::<UrlConfig>("services").await.unwrap();
        assert_eq!(cfg.event_store_url, "http://gateway/events");
        assert_eq!(cfg.customer_url, "http://gateway/customer");

        let name = ctx.config::<String>("databases.1.name").await.unwrap();
        assert_eq!(*name, "sql");
    });
}

#[test]
fn partial_flat() {
    #[derive(Debug, Deserialize)]
    struct FlatUrls {
        #[serde(rename = "services.eventStoreUrl")]
        event_store_url: String,
        #[serde(rename = "services.customerUrl")]
        customer_url: String,
    }

    impl Settings for FlatUrls {}

    block_on(async {
        let ctx = setup().build();
        let cfg = ctx.config_flat::<FlatUrls>("").await.unwrap();
        assert_eq!(cfg.event_store_url, "http://gateway/events");
        assert_eq!(cfg.customer_url, "http://gateway/customer");
    });
}

#[test]
fn partial_method() {
    block_on(async {
        let ctx = setup().handler::<Repository>().build();
        let reply: String = ctx.request(&LoadCustomer).await.unwrap();
        assert_eq!(reply, "(develop) mongo");
    });
}

#[test]
fn flat_keeps_arrays_as_values() {
    let provider = ValueProvider::new(app_config());
    let flat = provider.get(None, true).unwrap();
    let keys: Vec<&str> = flat
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "env",
            "databases",
            "services.eventStoreUrl",
            "services.customerUrl"
        ]
    );
    let services = provider.get(Some("services"), true).unwrap();
    assert_eq!(services["customerUrl"], "http://gateway/customer");
}

// --- caching -----------------------------------------------------------------

#[test]
fn caches_per_type_path_and_flatness() {
    block_on(async {
        let ctx = setup().build();
        let a = ctx.config::<AppConfig>("").await.unwrap();
        let b = ctx.config::<AppConfig>("").await.unwrap();
        assert!(Arc::ptr_eq(&a, &b));

        let urls = ctx.config::<UrlConfig>("services").await.unwrap();
        let again = ctx.config::<UrlConfig>("services").await.unwrap();
        assert!(Arc::ptr_eq(&urls, &again));

        let root = ctx.config::<Value>("").await.unwrap();
        let flat = ctx.config_flat::<Value>("").await.unwrap();
        assert!(!Arc::ptr_eq(&root, &flat));
        assert!(flat.get("services.customerUrl").is_some());
    });
}

#[test]
fn load_parameters_share_the_cached_instance() {
    struct Both(Load<AppConfig>, Load<AppConfig>);

    #[derive(Default)]
    struct Twice;

    #[handler]
    impl Twice {
        #[provides]
        fn both(a: Load<AppConfig>, b: Load<AppConfig>) -> Both {
            Both(a, b)
        }
    }

    block_on(async {
        let ctx = setup().handler::<Twice>().build();
        let both = ctx.require::<Both>().await.unwrap();
        let direct = ctx.config::<AppConfig>("").await.unwrap();
        assert!(Arc::ptr_eq(both.0.arc(), both.1.arc()));
        assert!(Arc::ptr_eq(both.0.arc(), &direct));
    });
}

// --- missing configuration ---------------------------------------------------

#[test]
fn unknown_path_is_a_config_error() {
    block_on(async {
        let ctx = setup().build();
        let err = ctx.config::<UrlConfig>("missing").await.unwrap_err();
        let Error::Config(msg) = &err else {
            panic!("expected Error::Config, got {err:?}");
        };
        assert!(msg.contains("`missing`"), "{msg}");

        // A type that accepts `null` loads from a missing path.
        let none = ctx.config::<Option<UrlConfig>>("missing").await.unwrap();
        assert!(none.is_none());
    });
}

#[test]
fn without_the_feature_load_is_unresolved() {
    block_on(async {
        let ctx = Setup::new().handler::<Repository>().build();
        let err = ctx.request::<String>(&LoadCustomer).await.unwrap_err();
        assert!(matches!(err, Error::NotHandled { .. }), "{err}");
        let err = ctx.config::<AppConfig>("").await.unwrap_err();
        assert!(matches!(err, Error::NotHandled { .. }), "{err}");
    });
}

// --- Slices (Go's koanf `ConvertSlices`) -------------------------------------

#[test]
fn slices_nothing() {
    let mut value = json!({ "Name": "John" });
    convert_slices(&mut value);
    assert_eq!(value, json!({ "Name": "John" }));
}

#[test]
fn slices_simple() {
    let mut value = json!({ "0": 12, "2": 22, "1": 37 });
    convert_slices(&mut value);
    assert_eq!(value, json!([12, 37, 22]));
}

#[test]
fn slices_sparse() {
    let mut value = json!({ "10": 42, "6": 19, "15": 100 });
    convert_slices(&mut value);
    let items = value.as_array().unwrap();
    assert_eq!(items.len(), 16);
    assert_eq!(items[10], 42);
    assert_eq!(items[6], 19);
    assert_eq!(items[15], 100);
    assert_eq!(items[0], Value::Null);
}

#[test]
fn slices_nested() {
    let mut value = json!({
        "Databases": {
            "0": { "Name": "mongo" },
            "1": { "Name": "sql" },
            "2": { "Name": "postgres" }
        }
    });
    convert_slices(&mut value);
    assert_eq!(
        value,
        json!({
            "Databases": [
                { "Name": "mongo" },
                { "Name": "sql" },
                { "Name": "postgres" }
            ]
        })
    );
}

#[test]
fn slices_mixed_keys_stay_objects() {
    let mut value = json!({ "0": "a", "name": "b", "list": { "1": "x" } });
    convert_slices(&mut value);
    assert_eq!(value, json!({ "0": "a", "name": "b", "list": [null, "x"] }));
}
