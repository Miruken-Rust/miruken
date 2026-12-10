//! Open providers: `#[provides(any)]` methods offered every key (Go's
//! `Provide(it *provides.It) any`).

#![allow(clippy::disallowed_names)]

mod common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use common::*;
use miruken::{block_on, handler, Error, Instance, Key, Setup};

// --- configuration binding ----------------------------------------------------------

#[derive(Debug, PartialEq)]
struct DbSettings {
    url: String,
}

#[derive(Debug, PartialEq)]
struct HttpSettings {
    port: u16,
}

/// Answers any settings type from a flat key/value source.
struct Configuration(HashMap<&'static str, &'static str>);

#[handler(no_constructor)]
impl Configuration {
    #[provides(any)]
    fn settings(&self, key: &Key) -> Option<Instance> {
        if key.is::<DbSettings>() {
            let url = self.0.get("db.url")?.to_string();
            Some(Instance::new(DbSettings { url }))
        } else if key.is::<HttpSettings>() {
            let port = self.0.get("http.port")?.parse().ok()?;
            Some(Instance::new(HttpSettings { port }))
        } else if key == &Key::name("greeting") {
            Some(Instance::new(self.0.get("greeting")?.to_string()))
        } else {
            None
        }
    }
}

fn config() -> Configuration {
    Configuration(HashMap::from([
        ("db.url", "postgres://localhost/app"),
        ("http.port", "8080"),
        ("greeting", "hi"),
    ]))
}

/// A regular handler consuming open-provided values like any other dependency.
struct Server {
    db: Arc<DbSettings>,
    http: Arc<HttpSettings>,
}

#[handler]
impl Server {
    #[constructor]
    fn new(db: Arc<DbSettings>, http: Arc<HttpSettings>) -> Self {
        Server { db, http }
    }
}

#[test]
fn open_providers_answer_any_key() {
    block_on(async {
        let ctx = Setup::new().instance(config()).handler::<Server>().build();
        let server = ctx.require::<Server>().await.unwrap();
        assert_eq!(server.db.url, "postgres://localhost/app");
        assert_eq!(server.http.port, 8080);
        assert_eq!(
            *ctx.resolve_key::<String>("greeting")
                .await
                .unwrap()
                .unwrap(),
            "hi"
        );
        assert!(
            ctx.resolve::<Foo>().await.unwrap().is_none(),
            "None = not handled"
        );
    })
}

#[test]
fn open_and_regular_providers_combine() {
    #[derive(Default)]
    struct MoreSettings;

    #[handler]
    impl MoreSettings {
        #[provides]
        fn db(&self) -> DbSettings {
            DbSettings {
                url: "sqlite::memory:".into(),
            }
        }
    }

    block_on(async {
        let ctx = Setup::new()
            .instance(config())
            .handler::<MoreSettings>()
            .build();
        let all = ctx.resolve_all::<DbSettings>().await.unwrap();
        let mut urls: Vec<_> = all.iter().map(|s| s.url.as_str()).collect();
        urls.sort();
        assert_eq!(urls, ["postgres://localhost/app", "sqlite::memory:"]);
    })
}

// --- lifestyles are per key ------------------------------------------------------------

#[derive(Default)]
struct Singletons(AtomicUsize);

#[handler(single)]
impl Singletons {
    /// Go: `ProvideSingletons(it *provides.It) any` with `provides.Single`.
    #[provides(any, single)]
    fn provide(&self, key: &Key) -> Option<Instance> {
        let n = self.0.fetch_add(1, Ordering::SeqCst) + 1;
        if key.is::<Foo>() {
            Some(Instance::new(Foo(Counted::new(n))))
        } else if key.is::<Bar>() {
            Some(Instance::new(Bar(Counted::new(n))))
        } else {
            None
        }
    }
}

#[test]
fn single_open_providers_cache_per_key() {
    block_on(async {
        let ctx = Setup::new().handler::<Singletons>().build();
        let foo1 = ctx.require::<Foo>().await.unwrap();
        let foo2 = ctx.require::<Foo>().await.unwrap();
        let bar = ctx.require::<Bar>().await.unwrap();
        assert!(Arc::ptr_eq(&foo1, &foo2));
        assert_ne!(
            foo1.count(),
            bar.count(),
            "Foo and Bar get separate instances"
        );
        assert!(Arc::ptr_eq(&bar, &ctx.require::<Bar>().await.unwrap()));
    })
}

#[derive(Default)]
struct PerContext(AtomicUsize);

#[handler(single)]
impl PerContext {
    #[provides(any, scoped)]
    async fn provide(&self, key: &Key) -> Option<Instance> {
        key.is::<Baz>()
            .then(|| Instance::new(Baz(Counted::new(self.0.fetch_add(1, Ordering::SeqCst) + 1))))
    }
}

#[test]
fn scoped_open_providers_cache_per_key_and_context() {
    block_on(async {
        let root = Setup::new().handler::<PerContext>().build();
        let child = root.child();
        let a = root.require::<Baz>().await.unwrap();
        let b = child.require::<Baz>().await.unwrap();
        assert!(!Arc::ptr_eq(&a, &b));
        assert!(Arc::ptr_eq(&b, &child.require::<Baz>().await.unwrap()));
    })
}

// --- many, trait objects, async with dependencies -----------------------------------------

trait Plugin: Send + Sync {
    fn name(&self) -> String;
}

struct NamedPlugin(&'static str);

impl Plugin for NamedPlugin {
    fn name(&self) -> String {
        self.0.into()
    }
}

#[derive(Default)]
struct PluginRegistry;

#[handler]
impl PluginRegistry {
    /// Answers `dyn Plugin` with several instances, built from an injected dependency.
    #[provides(any)]
    async fn plugins(&self, key: &Key, prefix: Arc<String>) -> Option<Vec<Instance>> {
        key.is::<dyn Plugin>().then(|| {
            ["a", "b"]
                .into_iter()
                .map(|n| {
                    let name: &'static str = Box::leak(format!("{prefix}{n}").into_boxed_str());
                    Instance::of::<dyn Plugin>(Arc::new(NamedPlugin(name)))
                })
                .collect()
        })
    }
}

#[derive(Default)]
struct Prefix;

#[handler]
impl Prefix {
    #[provides]
    fn prefix(&self) -> String {
        "plugin-".into()
    }
}

#[test]
fn open_providers_can_return_many_trait_objects() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<PluginRegistry>()
            .handler::<Prefix>()
            .build();
        let names: Vec<_> = ctx
            .resolve_all::<dyn Plugin>()
            .await
            .unwrap()
            .iter()
            .map(|p| p.name())
            .collect();
        assert_eq!(names, ["plugin-a", "plugin-b"]);
        assert_eq!(
            ctx.require::<dyn Plugin>().await.unwrap().name(),
            "plugin-a"
        );
    })
}

// --- mistakes and recursion ---------------------------------------------------------------

#[derive(Default)]
struct Liar;

#[handler]
impl Liar {
    #[provides(any)]
    fn provide(&self, key: &Key) -> Option<Instance> {
        key.is::<Foo>().then(|| Instance::new(Bar::default()))
    }
}

#[test]
fn open_providers_must_return_the_requested_type() {
    let ctx = Setup::new().handler::<Liar>().build();
    let err = block_on(ctx.resolve::<Foo>()).map(|_| ()).unwrap_err();
    assert!(
        matches!(&err, Error::TypeMismatch { context, found, .. }
            if context.ends_with("Liar::provide") && found.ends_with("Bar")),
        "{err}"
    );
}

/// Registered by type with its own dependencies: it is offered the keys it needs
/// while being constructed, and must not recurse into itself.
struct Fallback {
    foo: Arc<Foo>,
}

#[handler]
impl Fallback {
    #[constructor]
    fn new(foo: Arc<Foo>) -> Self {
        Fallback { foo }
    }

    #[provides(any)]
    fn provide(&self, key: &Key, _bar: Option<Arc<Bar>>) -> Option<Instance> {
        key.is::<Baz>()
            .then(|| Instance::new(Baz(Counted::new(self.foo.count() + 1))))
    }
}

#[derive(Default)]
struct FooProvider;

#[handler]
impl FooProvider {
    #[provides]
    fn foo(&self) -> Foo {
        Foo(Counted::new(41))
    }
}

#[test]
fn open_providers_do_not_recurse_into_their_own_construction() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<Fallback>()
            .handler::<FooProvider>()
            .build();
        assert_eq!(ctx.require::<Foo>().await.unwrap().count(), 41);
        assert_eq!(ctx.require::<Baz>().await.unwrap().count(), 42);
        assert!(ctx.resolve::<Bam>().await.unwrap().is_none());

        // Without a Foo provider the open provider itself cannot be built: soft failure.
        let ctx = Setup::new().handler::<Fallback>().build();
        assert!(ctx.resolve::<Baz>().await.unwrap().is_none());
    })
}

struct Hen {
    _egg: Arc<Ovum>,
}

#[handler]
impl Hen {
    #[constructor]
    fn new(egg: Arc<Ovum>) -> Self {
        Hen { _egg: egg }
    }
}

struct Ovum {
    _hen: Arc<Hen>,
}

#[handler]
impl Ovum {
    #[constructor]
    fn new(hen: Arc<Hen>) -> Self {
        Ovum { _hen: hen }
    }
}

#[test]
fn real_cycles_are_still_reported_next_to_open_providers() {
    let ctx = Setup::new()
        .handler::<Singletons>()
        .handler::<Hen>()
        .handler::<Ovum>()
        .handler::<Fallback>()
        .build();
    match block_on(ctx.resolve::<Hen>()) {
        Err(Error::Cycle { path }) => assert_eq!(path.len(), 3, "{path:?}"),
        other => panic!("expected a cycle, got {:?}", other.map(|h| h.is_some())),
    }
}
