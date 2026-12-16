//! Features, install order, errors, hooks, exclusion, observation and bootstraps: a
//! port of miruken-go's `setup/test/setup_test.go` (WithoutInference is in
//! `inference.rs`), plus what the port adds. The `feature_test.go` files next to Go's tests
//! are generated handler lists without cases.

#![allow(clippy::disallowed_names)]

use std::future::pending;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use miruken::rt::{BoxFuture, Spawn};
use miruken::{
    block_on, handler, provides, BindingKind, Bootstrap, BootstrapOptions, Composer, Context,
    DynBootstrap, DynFeature, Error, Feature, HandleResult, Handles, Key, Provides, Setup,
};

struct Foo;
struct Bar;
struct Baz;

#[derive(Default)]
struct MultiHandler;

#[handler]
impl MultiHandler {
    #[handles]
    async fn foo(_foo: &Foo, composer: Composer) -> Result<(), Error> {
        composer.command(&Bar).await
    }

    #[handles]
    fn bar(_bar: &Bar) {}
}

#[derive(Default)]
struct EverythingHandler;

#[handler]
impl EverythingHandler {
    #[handles]
    fn everything(callback: &(dyn std::any::Any + Send + Sync)) -> HandleResult {
        callback.is::<Foo>().into()
    }
}

/// Go's `TestFeature`.
fn test_feature(setup: Setup) -> Setup {
    setup
        .handler::<EverythingHandler>()
        .handler::<MultiHandler>()
        .bootstrap(MyBootstrap)
}

struct MyBootstrap;

impl Bootstrap for MyBootstrap {}

/// What happened, in order.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<String>>>);

impl Log {
    fn add(&self, entry: impl Into<String>) {
        self.0.lock().unwrap().push(entry.into());
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap())
    }
}

/// Go's `MyInstaller`: counts its installations.
struct MyInstaller(Arc<AtomicUsize>);

impl Feature for MyInstaller {
    fn install(self, setup: Setup) -> Setup {
        self.0.fetch_add(1, Ordering::Relaxed);
        setup.handler::<MultiHandler>()
    }
}

/// Go's `RootInstaller`: depends on a `MyInstaller` with the count it is given.
struct RootInstaller(Arc<AtomicUsize>);

impl Feature for RootInstaller {
    fn install(self, setup: Setup) -> Setup {
        setup
    }

    fn depends_on(&self) -> Vec<Box<dyn DynFeature>> {
        vec![Box::new(MyInstaller(self.0.clone()))]
    }
}

/// Go's `BadInstaller`.
struct BadInstaller;

impl Feature for BadInstaller {
    fn install(self, setup: Setup) -> Setup {
        setup
            .fail(Error::Invalid("insufficient resources".into()))
            .after_install(|_| Err(Error::Invalid("process failed to start".into())))
    }
}

/// Logs its name when installed; any number may be installed.
struct Named(&'static str, Log, Vec<&'static str>);

impl Feature for Named {
    fn install(self, setup: Setup) -> Setup {
        self.1.add(self.0);
        setup
    }

    fn depends_on(&self) -> Vec<Box<dyn DynFeature>> {
        let named = |name: &&'static str| -> Box<dyn DynFeature> {
            Box::new(Named(name, self.1.clone(), Vec::new()))
        };
        self.2.iter().map(named).collect()
    }

    fn tag(&self) -> Option<Key> {
        Some(Key::name(self.0))
    }
}

// --- features ---------------------------------------------------------------

#[test]
fn specs() {
    block_on(async {
        let ctx = Setup::new().install(test_feature).build();
        ctx.command(&Foo).await.unwrap();
        let err = ctx.command(&Baz).await.unwrap_err();
        assert!(matches!(err, Error::NotHandled { .. }));
    });
}

#[test]
fn installs_once() {
    let first = Arc::new(AtomicUsize::new(0));
    let second = Arc::new(AtomicUsize::new(0));
    let ctx = Setup::new()
        .install(MyInstaller(first.clone()))
        .install(MyInstaller(second.clone()))
        .build();
    assert_eq!(first.load(Ordering::Relaxed), 1);
    assert_eq!(second.load(Ordering::Relaxed), 0);
    block_on(ctx.command(&Foo)).unwrap();
}

#[test]
fn installs_dependencies() {
    block_on(async {
        let count = Arc::new(AtomicUsize::new(0));
        let ctx = Setup::new().install(RootInstaller(count.clone())).build();
        assert_eq!(count.load(Ordering::Relaxed), 1);
        ctx.command(&Foo).await.unwrap();
        assert!(ctx.resolve::<MultiHandler>().await.unwrap().is_some());
    });
}

#[test]
fn overrides_dependencies_in_any_order() {
    for root_first in [true, false] {
        let default = Arc::new(AtomicUsize::new(0));
        let own = Arc::new(AtomicUsize::new(10));
        let (root, installer) = (RootInstaller(default.clone()), MyInstaller(own.clone()));
        let setup = if root_first {
            Setup::new().install(root).install(installer)
        } else {
            Setup::new().install(installer).install(root)
        };
        setup.build();
        assert_eq!(default.load(Ordering::Relaxed), 0);
        assert_eq!(own.load(Ordering::Relaxed), 11);
    }
}

#[test]
fn installs_breadth_first_by_tag() {
    let log = Log::default();
    let named = |name, deps| Named(name, log.clone(), deps);
    Setup::new()
        .install(named("a", vec!["c", "d"]))
        .install(named("b", vec!["d", "a"]))
        .build();
    assert_eq!(log.take(), ["a", "b", "c", "d"]);
}

#[test]
fn a_duplicate_drops_its_dependencies() {
    let log = Log::default();
    Setup::new()
        .install(Named("a", log.clone(), vec![]))
        .install(Named("a", log.clone(), vec!["b"]))
        .build();
    assert_eq!(log.take(), ["a"]);
}

#[test]
fn closures_always_install() {
    fn logs(log: &Log, name: &'static str) -> impl Feature {
        let log = log.clone();
        move |setup: Setup| {
            log.add(name);
            setup
        }
    }
    let log = Log::default();
    Setup::new()
        .install(logs(&log, "one"))
        .install(logs(&log, "two"))
        .build();
    assert_eq!(log.take(), ["one", "two"]);
}

#[test]
fn feature_sets() {
    let log = Log::default();
    let named = |name| Named(name, log.clone(), vec![]);
    let dynamic: Vec<Box<dyn DynFeature>> = vec![
        Box::new(named("c")),
        Box::new(named("a")), // already installed by the tuple
        Box::new(|setup: Setup| setup.handler::<MultiHandler>()),
    ];
    let ctx = Setup::new()
        .install((named("a"), named("b")))
        .install(dynamic)
        .build();
    assert_eq!(log.take(), ["a", "b", "c"]);
    block_on(ctx.command(&Foo)).unwrap();
}

#[test]
fn direct_registrations_come_before_features() {
    #[provides(key = "name")]
    fn by_feature() -> &'static str {
        "feature"
    }
    #[provides(key = "name")]
    fn by_application() -> &'static str {
        "application"
    }
    let ctx = Setup::new()
        .install(|setup: Setup| setup.handler::<by_feature>())
        .handler::<by_application>()
        .build();
    let name = block_on(ctx.resolve_key::<&'static str>("name")).unwrap();
    assert_eq!(*name.unwrap(), "application");
}

// --- errors and hooks ---------------------------------------------------------

#[test]
fn errors_are_joined() {
    let err = Setup::new().install(BadInstaller).try_build().unwrap_err();
    assert_eq!(
        err.to_string(),
        "insufficient resources\nprocess failed to start"
    );
    assert!(matches!(err, Error::Multiple(errors) if errors.len() == 2));
}

#[test]
fn one_error_is_returned_as_is() {
    let err = Setup::new()
        .install(|setup: Setup| setup.fail(Error::NoInput))
        .try_build()
        .unwrap_err();
    assert!(matches!(err, Error::NoInput));
}

#[test]
#[should_panic(expected = "setup failed: insufficient resources")]
fn build_panics_on_errors() {
    Setup::new().install(BadInstaller).build();
}

#[test]
fn after_install_sees_the_context() {
    let ctx = Setup::new()
        .install(|setup: Setup| {
            setup.after_install(|ctx| {
                block_on(ctx.command(&Foo))?;
                ctx.store(7_u8);
                Ok(())
            })
        })
        .handler::<MultiHandler>()
        .try_build()
        .unwrap();
    assert_eq!(*block_on(ctx.require::<u8>()).unwrap(), 7);
}

#[test]
fn a_failed_setup_ends_its_context() {
    let kept = Arc::new(Mutex::new(None));
    let slot = kept.clone();
    let failed = Setup::new()
        .after_install(move |ctx| {
            *slot.lock().unwrap() = Some(ctx.clone());
            Err(Error::NoInput)
        })
        .try_build();
    assert!(failed.is_err());
    assert!(kept.lock().unwrap().as_ref().unwrap().is_ended());
}

// --- exclude and observe --------------------------------------------------------

#[test]
fn exclude_specs() {
    block_on(async {
        let ctx = Setup::new()
            .install(test_feature)
            .exclude(|h| h.type_name().ends_with("::MultiHandler"))
            .exclude(|h| h.is::<EverythingHandler>())
            .build();
        assert!(ctx.resolve::<MultiHandler>().await.unwrap().is_none());
        assert!(ctx.resolve::<EverythingHandler>().await.unwrap().is_none());
        assert!(ctx.command(&Foo).await.is_err());
    });
}

#[test]
fn exclude_keeps_instances() {
    let ctx = Setup::new()
        .instance(MultiHandler)
        .exclude(|_| true)
        .build();
    block_on(ctx.command(&Foo)).unwrap();
}

#[test]
fn observes_bindings() {
    let log = Log::default();
    let seen = log.clone();
    Setup::new()
        .observe(move |handler| {
            for b in handler.bindings() {
                let policy = if b.policy().is::<Handles>() {
                    "handles"
                } else {
                    assert!(b.policy().is::<Provides>());
                    assert_eq!(b.binding_kind(), BindingKind::Constructor);
                    "provides"
                };
                let handler = handler.type_name().rsplit("::").next().unwrap();
                let bar = b.key().is::<Bar>();
                seen.add(format!("{handler} {policy} {} {bar}", b.name()));
            }
        })
        .install(|setup: Setup| setup.handler::<EverythingHandler>())
        .instance(MultiHandler)
        .exclude(|h| h.is::<EverythingHandler>())
        .build();
    let mut seen = log.take();
    seen.retain(|s| s.contains(" handles "));
    assert_eq!(
        seen,
        [
            "MultiHandler handles foo false",
            "MultiHandler handles bar true"
        ]
    );
}

#[test]
fn observers_run_before_after_install() {
    let count = Arc::new(AtomicUsize::new(0));
    let (counting, counted) = (count.clone(), count.clone());
    Setup::new()
        .after_install(move |_| {
            assert_eq!(counted.load(Ordering::Relaxed), 2);
            Ok(())
        })
        .observe(move |_| {
            counting.fetch_add(1, Ordering::Relaxed);
        })
        .handler::<EverythingHandler>()
        .handler::<MultiHandler>()
        .build();
}

// --- bootstrap --------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq)]
enum Behavior {
    Succeed,
    FailStartup,
    HangStartup,
    FailShutdown,
    HangShutdown,
}

struct Service(&'static str, Behavior, Log);

impl Bootstrap for Service {
    async fn startup(&self, _ctx: &Context) -> Result<(), Error> {
        match self.1 {
            Behavior::FailStartup => return Err(Error::Invalid(format!("{} broke", self.0))),
            Behavior::HangStartup => pending().await,
            _ => {}
        }
        self.2.add(format!("{} up", self.0));
        Ok(())
    }

    async fn shutdown(&self) -> Result<(), Error> {
        self.2.add(format!("{} down", self.0));
        match self.1 {
            Behavior::FailShutdown => Err(Error::Invalid(format!("{} stuck", self.0))),
            Behavior::HangShutdown => pending().await,
            _ => Ok(()),
        }
    }
}

fn services(log: &Log, all: &[(&'static str, Behavior)]) -> Setup {
    all.iter().fold(Setup::new(), |setup, &(name, behavior)| {
        setup.bootstrap(Service(name, behavior, log.clone()))
    })
}

use Behavior::{FailShutdown, FailStartup, HangShutdown, HangStartup, Succeed};

#[test]
fn starts_and_shuts_down_in_reverse() {
    block_on(async {
        let log = Log::default();
        let ctx = services(&log, &[("a", Succeed), ("b", Succeed)])
            .start()
            .await
            .unwrap();
        assert_eq!(log.take(), ["a up", "b up"]);
        // From a child: the whole application stops.
        ctx.child().shutdown().await.unwrap();
        assert_eq!(log.take(), ["b down", "a down"]);
        assert!(ctx.is_ended());
        ctx.shutdown().await.unwrap();
        assert!(log.take().is_empty());
    });
}

#[test]
fn startups_run_concurrently() {
    /// Each side waits for the other.
    struct Meet(Mutex<Option<Sides>>);
    type Sides = (
        futures::channel::oneshot::Sender<()>,
        futures::channel::oneshot::Receiver<()>,
    );

    impl Bootstrap for Meet {
        async fn startup(&self, _ctx: &Context) -> Result<(), Error> {
            let (here, there) = self.0.lock().unwrap().take().unwrap();
            here.send(()).unwrap();
            there.await.map_err(Error::failed)
        }
    }

    let (a, at_a) = futures::channel::oneshot::channel();
    let (b, at_b) = futures::channel::oneshot::channel();
    let setup = Setup::new()
        .bootstrap(Meet(Mutex::new(Some((a, at_b)))))
        .bootstrap(Meet(Mutex::new(Some((b, at_a)))));
    block_on(setup.start()).unwrap();
}

#[test]
fn build_does_not_bootstrap() {
    let log = Log::default();
    let ctx = services(&log, &[("a", Succeed)]).build();
    block_on(ctx.shutdown()).unwrap();
    assert!(log.take().is_empty());
    assert!(ctx.is_ended());
}

#[test]
fn startup_failure_shuts_down_what_started() {
    let log = Log::default();
    let err = block_on(
        services(
            &log,
            &[
                ("a", Succeed),
                ("b", FailStartup),
                ("c", FailShutdown),
                ("d", FailStartup),
            ],
        )
        .start(),
    )
    .unwrap_err();
    assert_eq!(err.to_string(), "b broke\nd broke\nc stuck");
    assert_eq!(log.take(), ["a up", "c up", "c down", "a down"]);
}

#[test]
fn startup_timeout() {
    let log = Log::default();
    let err = block_on(
        services(&log, &[("a", Succeed), ("b", HangStartup)])
            .with_options(BootstrapOptions::new().startup_timeout(Duration::from_millis(5)))
            .start(),
    )
    .unwrap_err();
    assert_eq!(err.to_string(), "startup timed out after 5ms");
    assert_eq!(log.take(), ["a up", "a down"]);
}

#[test]
fn shutdown_timeout() {
    block_on(async {
        let log = Log::default();
        let ctx = services(&log, &[("a", Succeed), ("b", HangShutdown)])
            .with_options(BootstrapOptions::new().shutdown_timeout(Duration::from_millis(5)))
            .start()
            .await
            .unwrap();
        log.take();
        let err = ctx.shutdown().await.unwrap_err();
        assert!(matches!(
            err,
            Error::Timeout {
                operation: "shutdown",
                ..
            }
        ));
        // One hanging doesn't keep the others from shutting down.
        assert_eq!(log.take(), ["b down", "a down"]);
        assert!(ctx.is_ended());
    });
}

#[test]
fn unused_timeouts_do_not_delay() {
    block_on(async {
        let hour = Duration::from_secs(3600);
        let options = BootstrapOptions::new()
            .startup_timeout(hour)
            .shutdown_timeout(hour);
        let log = Log::default();
        let ctx = services(&log, &[("a", Succeed)])
            .with_options(options)
            .start()
            .await
            .unwrap();
        ctx.shutdown().await.unwrap();
    });
}

#[test]
fn setup_errors_prevent_startup() {
    let log = Log::default();
    let setup = services(&log, &[("a", Succeed)]).install(BadInstaller);
    assert!(block_on(setup.start()).is_err());
    assert!(log.take().is_empty());
}

#[test]
fn a_handler_bootstrap_has_dependencies() {
    struct Pool {
        log: Arc<Log>,
    }

    #[handler(scoped, implements(dyn DynBootstrap))]
    impl Pool {
        #[constructor]
        fn new(log: Arc<Log>) -> Self {
            Pool { log }
        }
    }

    impl Bootstrap for Pool {
        async fn startup(&self, ctx: &Context) -> Result<(), Error> {
            ctx.command(&Foo).await?;
            self.log.add("up");
            Ok(())
        }

        async fn shutdown(&self) -> Result<(), Error> {
            self.log.add("down");
            Ok(())
        }
    }

    block_on(async {
        let log = Log::default();
        let ctx = Setup::new()
            .with(log.clone())
            .handler::<Pool>()
            .handler::<MultiHandler>()
            .start()
            .await
            .unwrap();
        ctx.shutdown().await.unwrap();
        assert_eq!(log.take(), ["up", "down"]);
    });
}

#[test]
fn ending_the_root_shuts_down() {
    // Inside `block_on`, where blocking on another executor would panic.
    block_on(async {
        let log = Log::default();
        let ctx = services(&log, &[("a", Succeed), ("b", FailShutdown)])
            .start()
            .await
            .unwrap();
        ctx.child().end();
        assert_eq!(log.take(), ["a up", "b up"]);
        ctx.end();
        assert_eq!(log.take(), ["b down", "a down"]);
        ctx.shutdown().await.unwrap();
        assert!(log.take().is_empty());
    });
}

#[test]
fn ending_the_root_uses_the_spawn_service() {
    #[derive(Default)]
    struct Queue(Mutex<Vec<BoxFuture<'static, ()>>>);

    impl Spawn for Queue {
        fn spawn(&self, future: BoxFuture<'static, ()>) {
            self.0.lock().unwrap().push(future);
        }
    }

    block_on(async {
        let log = Log::default();
        let queue = Arc::new(Queue::default());
        let ctx = services(&log, &[("a", Succeed)])
            .with_shared::<dyn Spawn>(queue.clone())
            .start()
            .await
            .unwrap();
        log.take();
        ctx.end();
        assert!(log.take().is_empty());
        let work = queue.0.lock().unwrap().pop().unwrap();
        work.await;
        assert_eq!(log.take(), ["a down"]);
    });
}
