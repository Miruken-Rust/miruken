//! Scoped lifestyle and child contexts (Go's `provides.Scoped` and `context.Context`).

#![allow(clippy::disallowed_names)]

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};

use common::*;
use miruken::{
    block_on, handler, Binding, BindingKind, Context, Describe, Error, HandlerDescriptor, Instance,
    Key, Lazy, Outcome, PolicyRef, Provides, Setup,
};

// --- scoped handler types ------------------------------------------------------------

/// Per-request data put into a child context with `Context::store`.
struct RequestId(u32);

/// One per context.
#[derive(Default)]
struct UnitOfWork(Counted);

#[handler(scoped)]
impl UnitOfWork {}

/// Scoped, built from per-request data.
struct RequestLog {
    id: u32,
    work: Arc<UnitOfWork>,
}

#[handler]
impl RequestLog {
    #[constructor(scoped)]
    fn new(id: Arc<RequestId>, work: Arc<UnitOfWork>) -> Self {
        RequestLog { id: id.0, work }
    }
}

/// Transient: a new one each time, but sharing the scoped unit of work.
struct Repository {
    work: Arc<UnitOfWork>,
}

#[handler]
impl Repository {
    #[constructor]
    fn new(work: Arc<UnitOfWork>) -> Self {
        Repository { work }
    }
}

/// `#[provides(scoped)]` on a method.
#[derive(Default)]
struct ConnectionFactory(AtomicUsize);

#[handler(single)]
impl ConnectionFactory {
    #[provides(scoped)]
    async fn connection(&self) -> Connection {
        Connection(self.0.fetch_add(1, Ordering::SeqCst) + 1)
    }
}

struct Connection(usize);

fn setup() -> Setup {
    Setup::new()
        .handler::<UnitOfWork>()
        .handler::<RequestLog>()
        .handler::<Repository>()
        .handler::<ConnectionFactory>()
}

#[test]
fn scoped_instances_are_shared_within_a_context() {
    block_on(async {
        let root = setup().build();
        let a = root.require::<UnitOfWork>().await.unwrap();
        let b = root.require::<UnitOfWork>().await.unwrap();
        assert!(Arc::ptr_eq(&a, &b), "the root context is a scope too");

        let repo1 = root.require::<Repository>().await.unwrap();
        let repo2 = root.require::<Repository>().await.unwrap();
        assert!(!Arc::ptr_eq(&repo1, &repo2), "repositories are transient");
        assert!(
            Arc::ptr_eq(&repo1.work, &a),
            "but share the scoped unit of work"
        );
    })
}

#[test]
fn each_child_context_gets_its_own_instances() {
    block_on(async {
        let root = setup().build();
        let child1 = root.child();
        let child2 = root.child();
        let grandchild = child1.child();

        let in_root = root.require::<UnitOfWork>().await.unwrap();
        let in_child1 = child1.require::<UnitOfWork>().await.unwrap();
        let in_child2 = child2.require::<UnitOfWork>().await.unwrap();
        let in_grandchild = grandchild.require::<UnitOfWork>().await.unwrap();

        assert!(!Arc::ptr_eq(&in_root, &in_child1));
        assert!(!Arc::ptr_eq(&in_child1, &in_child2));
        assert!(!Arc::ptr_eq(&in_child1, &in_grandchild));
        assert!(Arc::ptr_eq(
            &in_child1,
            &child1.require::<UnitOfWork>().await.unwrap()
        ));

        let c1 = child1.require::<Connection>().await.unwrap();
        let c2 = child2.require::<Connection>().await.unwrap();
        assert_eq!((c1.0, c2.0), (1, 2));
        assert_eq!(child1.require::<Connection>().await.unwrap().0, 1);
    })
}

#[test]
fn stored_values_are_visible_to_descendants_only() {
    block_on(async {
        let root = setup().build();
        let request = root.child();
        request.store(RequestId(7));
        let nested = request.child();
        let sibling = root.child();

        assert_eq!(request.require::<RequestId>().await.unwrap().0, 7);
        assert_eq!(nested.require::<RequestId>().await.unwrap().0, 7);
        assert!(root.resolve::<RequestId>().await.unwrap().is_none());
        assert!(sibling.resolve::<RequestId>().await.unwrap().is_none());

        // Nearest value wins.
        nested.store(RequestId(8));
        assert_eq!(nested.require::<RequestId>().await.unwrap().0, 8);
        assert_eq!(request.require::<RequestId>().await.unwrap().0, 7);
    })
}

#[test]
fn scoped_instances_use_per_request_data() {
    block_on(async {
        let root = setup().build();
        assert!(
            root.resolve::<RequestLog>().await.unwrap().is_none(),
            "no RequestId in the root"
        );
        for id in [1, 2] {
            let request = root.child();
            request.store(RequestId(id));
            let log = request.require::<RequestLog>().await.unwrap();
            let work = request.require::<UnitOfWork>().await.unwrap();
            assert_eq!(log.id, id);
            assert!(Arc::ptr_eq(&log.work, &work));
            log.work.0.inc();
            assert_eq!(work.0.count(), 1);
        }
    })
}

// --- captive dependencies -------------------------------------------------------------

/// A single may not hold a scoped instance: it would outlive the context.
struct Captive {
    _work: Arc<UnitOfWork>,
}

#[handler(single)]
impl Captive {
    #[constructor]
    fn new(work: Arc<UnitOfWork>) -> Self {
        Captive { _work: work }
    }
}

/// Indirectly, through a transient.
struct IndirectCaptive {
    _repo: Arc<Repository>,
}

#[handler(single)]
impl IndirectCaptive {
    #[constructor]
    fn new(repo: Arc<Repository>) -> Self {
        IndirectCaptive { _repo: repo }
    }
}

/// Or a value stored in a context.
struct StoredCaptive;

#[handler(single)]
impl StoredCaptive {
    #[constructor]
    fn new(_id: Arc<RequestId>) -> Self {
        StoredCaptive
    }
}

#[test]
fn singles_cannot_capture_scoped_dependencies() {
    block_on(async {
        let root = setup()
            .handler::<Captive>()
            .handler::<IndirectCaptive>()
            .handler::<StoredCaptive>()
            .build();
        let request = root.child();
        request.store(RequestId(1));

        let err = request.resolve::<Captive>().await.map(|_| ()).unwrap_err();
        assert!(
            matches!(&err, Error::Captive { dependency, stored: false, .. } if dependency.ends_with("UnitOfWork")),
            "{err}"
        );
        let err = request
            .resolve::<IndirectCaptive>()
            .await
            .map(|_| ())
            .unwrap_err();
        assert!(
            matches!(&err, Error::Captive { single, .. } if single.ends_with("IndirectCaptive")),
            "{err}"
        );
        let err = request
            .resolve::<StoredCaptive>()
            .await
            .map(|_| ())
            .unwrap_err();
        assert!(
            matches!(&err, Error::Captive { dependency, stored: true, .. } if dependency.ends_with("RequestId")),
            "{err}"
        );

        // A scoped instance may depend on a single.
        request.require::<Connection>().await.unwrap();
    })
}

// --- ending contexts ------------------------------------------------------------------

static DROPPED: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct Tracked;

impl Drop for Tracked {
    fn drop(&mut self) {
        DROPPED.fetch_add(1, Ordering::SeqCst);
    }
}

#[handler(scoped)]
impl Tracked {}

#[test]
fn ending_a_context_releases_its_instances_and_descendants() {
    block_on(async {
        let root = Setup::new().handler::<Tracked>().build();
        let child = root.child();
        let grandchild = child.child();
        let weak_child: Weak<Tracked> = Arc::downgrade(&child.require::<Tracked>().await.unwrap());
        let weak_grand = Arc::downgrade(&grandchild.require::<Tracked>().await.unwrap());
        child.store(RequestId(3));
        let in_root = root.require::<Tracked>().await.unwrap();

        child.end();
        assert!(child.is_ended() && grandchild.is_ended() && !root.is_ended());
        assert!(weak_child.upgrade().is_none());
        assert!(weak_grand.upgrade().is_none());
        assert!(matches!(
            grandchild.resolve::<Tracked>().await,
            Err(Error::ContextEnded { .. })
        ));
        assert!(
            child.child().is_ended(),
            "children of an ended context start ended"
        );

        // The root is untouched.
        assert!(Arc::ptr_eq(
            &in_root,
            &root.require::<Tracked>().await.unwrap()
        ));
    })
}

#[test]
fn dropping_a_context_releases_its_instances() {
    block_on(async {
        let root = Setup::new().handler::<Tracked>().build();
        let child = root.child();
        let weak = Arc::downgrade(&child.require::<Tracked>().await.unwrap());
        assert!(weak.upgrade().is_some());
        drop(child);
        assert!(weak.upgrade().is_none());
    })
}

// --- context injection ------------------------------------------------------------------

#[derive(Default)]
struct RequestHandler;

#[handler]
impl RequestHandler {
    /// Each request runs in its own child context.
    #[handles]
    async fn handle(foo: &Foo, ctx: Context) -> Result<usize, Error> {
        let request = ctx.child();
        request.store(RequestId(foo.inc() as u32));
        let log = request.require::<RequestLog>().await?;
        Ok(log.id as usize)
    }
}

#[test]
fn handlers_can_create_child_contexts() {
    block_on(async {
        let root = setup().handler::<RequestHandler>().build();
        let foo = Foo::default();
        assert_eq!(root.request::<usize>(&foo).await.unwrap(), 1);
        assert_eq!(root.request::<usize>(&foo).await.unwrap(), 2);
        assert!(root.resolve::<RequestId>().await.unwrap().is_none());
        assert!(root.child().parent().is_some() && root.parent().is_none());
    })
}

// --- rooted lifestyle (Go's `context.Rooted`) -------------------------------------------

/// Provided by a hand-written descriptor, without the macro.
#[derive(Default)]
struct Thing;

struct ThingProvider;

impl Describe for ThingProvider {
    fn describe() -> HandlerDescriptor {
        HandlerDescriptor::new::<Self>()
            .binding(
                Binding::new(
                    PolicyRef::of::<Provides>(),
                    Key::of::<Thing>(),
                    "thing",
                    |_inv| Box::pin(async { Ok(Outcome::Value(Instance::new(Thing))) }),
                )
                .rooted(),
            )
            // Registered by type, the provider is resolved before `thing` runs.
            .binding(
                Binding::new(
                    PolicyRef::of::<Provides>(),
                    Key::of::<Self>(),
                    "constructor",
                    |_inv| Box::pin(async { Ok(Outcome::Value(Instance::new(ThingProvider))) }),
                )
                .kind(BindingKind::Constructor),
            )
    }
}

#[test]
fn rooted_binding_is_shared_by_every_child() {
    block_on(async {
        let root = Setup::new().handler::<ThingProvider>().build();
        let child1 = root.child();
        let child2 = root.child();
        let a = child1.require::<Thing>().await.unwrap();
        let b = child2.require::<Thing>().await.unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert!(Arc::ptr_eq(&a, &root.require::<Thing>().await.unwrap()));
    })
}

/// `#[handler(rooted)]`.
#[derive(Default)]
struct Settings;

#[handler(rooted)]
impl Settings {}

/// `#[constructor(rooted)]`, depending on another rooted instance.
struct Catalog {
    settings: Arc<Settings>,
}

#[handler]
impl Catalog {
    #[constructor(rooted)]
    fn new(settings: Arc<Settings>) -> Self {
        Catalog { settings }
    }
}

/// `#[provides(rooted)]` on a method.
#[derive(Default)]
struct PoolFactory(AtomicUsize);

#[handler(single)]
impl PoolFactory {
    #[provides(rooted)]
    fn pool(&self) -> Pool {
        Pool(self.0.fetch_add(1, Ordering::SeqCst) + 1)
    }
}

struct Pool(usize);

/// A single may not hold a rooted instance either: the root context can end.
struct RootedCaptive {
    _settings: Arc<Settings>,
}

#[handler(single)]
impl RootedCaptive {
    #[constructor]
    fn new(settings: Arc<Settings>) -> Self {
        RootedCaptive {
            _settings: settings,
        }
    }
}

fn rooted_setup() -> Setup {
    Setup::new()
        .handler::<Settings>()
        .handler::<Catalog>()
        .handler::<PoolFactory>()
        .handler::<RootedCaptive>()
}

#[test]
fn rooted_instances_are_shared_with_the_root() {
    block_on(async {
        let root = rooted_setup().build();
        let child1 = root.child();
        let child2 = root.child();
        let grandchild = child1.child();

        // Resolved first from a child: it still lands in the root.
        let in_child1 = child1.require::<Settings>().await.unwrap();
        let in_child2 = child2.require::<Settings>().await.unwrap();
        let in_grand = grandchild.require::<Settings>().await.unwrap();
        let in_root = root.require::<Settings>().await.unwrap();
        assert!(Arc::ptr_eq(&in_child1, &in_child2));
        assert!(Arc::ptr_eq(&in_child1, &in_grand));
        assert!(Arc::ptr_eq(&in_child1, &in_root));

        let catalog1 = child1.require::<Catalog>().await.unwrap();
        let catalog2 = child2.require::<Catalog>().await.unwrap();
        assert!(Arc::ptr_eq(&catalog1, &catalog2));
        assert!(Arc::ptr_eq(&catalog1.settings, &in_root));

        let pool1 = child1.require::<Pool>().await.unwrap();
        let pool2 = child2.require::<Pool>().await.unwrap();
        assert!(Arc::ptr_eq(&pool1, &pool2));
        assert_eq!(pool1.0, 1);

        // Ending a child leaves the rooted instance alone.
        child1.end();
        assert!(Arc::ptr_eq(
            &in_root,
            &child2.require::<Settings>().await.unwrap()
        ));
    })
}

#[test]
fn rooted_instances_are_released_when_the_root_ends() {
    block_on(async {
        let root = Setup::new().handler::<Settings>().build();
        let child = root.child();
        let weak = Arc::downgrade(&child.require::<Settings>().await.unwrap());
        child.end();
        assert!(weak.upgrade().is_some(), "ending a child keeps it");
        root.end();
        assert!(weak.upgrade().is_none());
    })
}

#[test]
fn singles_cannot_capture_rooted_dependencies() {
    block_on(async {
        let root = rooted_setup().build();
        let err = root
            .resolve::<RootedCaptive>()
            .await
            .map(|_| ())
            .unwrap_err();
        assert!(
            matches!(&err, Error::Captive { dependency, stored: false, .. } if dependency.ends_with("Settings")),
            "{err}"
        );
    })
}

// --- handlers added to a context (Go's `context.AddHandlers`) ---------------------------

struct Audit(&'static str);

/// Added to a context as an instance; records the audits it handled.
#[derive(Default)]
struct AuditLog(std::sync::Mutex<Vec<&'static str>>);

#[handler]
impl AuditLog {
    #[handles]
    fn audit(&self, audit: &Audit) {
        self.0.lock().unwrap().push(audit.0);
    }
}

/// Supplies a per-context tenant.
struct Tenant(&'static str);

struct TenantProvider(&'static str);

/// Only ever added as an instance, so it needs no constructor.
#[handler(no_constructor)]
impl TenantProvider {
    #[provides]
    fn tenant(&self) -> Tenant {
        Tenant(self.0)
    }
}

/// A registered transient that depends on the tenant.
struct TenantReport {
    tenant: Arc<Tenant>,
}

#[handler]
impl TenantReport {
    #[constructor]
    fn new(tenant: Arc<Tenant>) -> Self {
        TenantReport { tenant }
    }
}

/// A single may not capture a value from a context-added handler.
struct TenantCaptive;

#[handler(single)]
impl TenantCaptive {
    #[constructor]
    fn new(_tenant: Arc<Tenant>) -> Self {
        TenantCaptive
    }
}

#[test]
fn handlers_added_to_a_child_are_visible_to_it_and_descendants_only() {
    block_on(async {
        let root = Setup::new().build();
        let child = root.child();
        let grandchild = child.child();
        let sibling = root.child();
        let log = Arc::new(AuditLog::default());
        child.add_shared_handler(log.clone());

        child.command(&Audit("child")).await.unwrap();
        grandchild.command(&Audit("grandchild")).await.unwrap();
        assert!(matches!(
            root.command(&Audit("root")).await,
            Err(Error::NotHandled { .. })
        ));
        assert!(matches!(
            sibling.command(&Audit("sibling")).await,
            Err(Error::NotHandled { .. })
        ));
        assert_eq!(*log.0.lock().unwrap(), ["child", "grandchild"]);
    })
}

#[test]
fn providers_added_to_a_child_supply_dependencies() {
    block_on(async {
        let root = Setup::new()
            .handler::<TenantReport>()
            .handler::<TenantCaptive>()
            .build();
        let acme = root.child();
        acme.add_handler(TenantProvider("acme"));
        let globex = root.child();
        globex.add_handler(TenantProvider("globex"));
        let nested = acme.child();
        nested.add_handler(TenantProvider("acme-eu"));

        assert_eq!(
            acme.require::<TenantReport>().await.unwrap().tenant.0,
            "acme"
        );
        assert_eq!(globex.require::<Tenant>().await.unwrap().0, "globex");
        // The nearest context's handler answers first.
        assert_eq!(nested.require::<Tenant>().await.unwrap().0, "acme-eu");
        let all = nested.resolve_all::<Tenant>().await.unwrap();
        let names: Vec<_> = all.iter().map(|t| t.0).collect();
        assert_eq!(names, ["acme-eu", "acme"]);
        assert!(root.resolve::<TenantReport>().await.unwrap().is_none());

        let err = acme
            .resolve::<TenantCaptive>()
            .await
            .map(|_| ())
            .unwrap_err();
        assert!(
            matches!(&err, Error::Captive { dependency, stored: true, .. } if dependency.ends_with("Tenant")),
            "{err}"
        );
    })
}

#[test]
fn handlers_added_to_a_context_are_released_when_it_ends() {
    block_on(async {
        let root = Setup::new().build();
        let child = root.child();
        let log = Arc::new(AuditLog::default());
        child.add_shared_handler(log.clone());
        let weak = Arc::downgrade(&log);
        drop(log);
        assert!(weak.upgrade().is_some());
        child.end();
        assert!(weak.upgrade().is_none());
        assert!(matches!(
            child.command(&Audit("late")).await,
            Err(Error::ContextEnded { .. })
        ));
    })
}

// --- captives of rooted instances and of `Lazy` (Go's `isCompatibleWithParent`) ----------

/// A rooted instance may not hold a scoped one: the context it came from ends first.
struct RootedHoldsScoped {
    _work: Arc<UnitOfWork>,
}

#[handler]
impl RootedHoldsScoped {
    #[constructor(rooted)]
    fn new(work: Arc<UnitOfWork>) -> Self {
        RootedHoldsScoped { _work: work }
    }
}

/// Nor indirectly, through a transient.
struct RootedHoldsRepository {
    _repo: Arc<Repository>,
}

#[handler(rooted)]
impl RootedHoldsRepository {
    #[constructor]
    fn new(repo: Arc<Repository>) -> Self {
        RootedHoldsRepository { _repo: repo }
    }
}

/// A rooted instance built from a stored value: only the root's will do.
struct RootedHoldsStored {
    id: u32,
}

#[handler]
impl RootedHoldsStored {
    #[constructor(rooted)]
    fn new(id: Arc<RequestId>) -> Self {
        RootedHoldsStored { id: id.0 }
    }
}

/// A rooted instance built from a value a context-added handler provides.
struct RootedHoldsTenant {
    tenant: &'static str,
}

#[handler(rooted)]
impl RootedHoldsTenant {
    #[constructor]
    fn new(tenant: Arc<Tenant>) -> Self {
        RootedHoldsTenant { tenant: tenant.0 }
    }
}

fn assert_rooted_captive(err: &Error, dependency: &str, holder: &str, stored: bool) {
    assert!(
        matches!(err, Error::Captive { dependency: d, single, stored: s, rooted: true }
            if d.ends_with(dependency) && single.ends_with(holder) && *s == stored),
        "{err:?}"
    );
    assert!(err.to_string().contains("rooted"), "{err}");
}

#[test]
fn rooted_cannot_capture_scoped_dependencies() {
    block_on(async {
        let root = Setup::new()
            .handler::<UnitOfWork>()
            .handler::<Repository>()
            .handler::<RootedHoldsScoped>()
            .handler::<RootedHoldsRepository>()
            .build();
        let child = root.child();
        for ctx in [&child, &root] {
            // From the root too, as in Go: what it gets must not depend on who asks first.
            let err = ctx
                .resolve::<RootedHoldsScoped>()
                .await
                .map(|_| ())
                .unwrap_err();
            assert_rooted_captive(&err, "UnitOfWork", "RootedHoldsScoped", false);
            let err = ctx
                .resolve::<RootedHoldsRepository>()
                .await
                .map(|_| ())
                .unwrap_err();
            assert_rooted_captive(&err, "UnitOfWork", "RootedHoldsRepository", false);
        }
        // The scoped instance still resolves on its own.
        assert!(child.resolve::<UnitOfWork>().await.unwrap().is_some());
    })
}

#[test]
fn rooted_can_hold_rooted_and_single_dependencies() {
    block_on(async {
        let root = rooted_setup().build();
        let child = root.child();
        let catalog = child.require::<Catalog>().await.unwrap();
        assert!(Arc::ptr_eq(
            &catalog.settings,
            &root.require::<Settings>().await.unwrap()
        ));
        // `Pool` is rooted, provided by a single.
        assert_eq!(child.require::<Pool>().await.unwrap().0, 1);
    })
}

#[test]
fn rooted_takes_values_stored_in_the_root_only() {
    block_on(async {
        let setup = || Setup::new().handler::<RootedHoldsStored>();

        // Stored in the root: shared by the whole tree, resolved from a child.
        let root = setup().build();
        root.store(RequestId(1));
        let child = root.child();
        assert_eq!(child.require::<RootedHoldsStored>().await.unwrap().id, 1);

        // Stored only in the child.
        let root = setup().build();
        let child = root.child();
        child.store(RequestId(2));
        let err = child
            .resolve::<RootedHoldsStored>()
            .await
            .map(|_| ())
            .unwrap_err();
        assert_rooted_captive(&err, "RequestId", "RootedHoldsStored", true);

        // A child's value hiding the root's.
        let root = setup().build();
        root.store(RequestId(1));
        let child = root.child();
        child.store(RequestId(2));
        let err = child
            .resolve::<RootedHoldsStored>()
            .await
            .map(|_| ())
            .unwrap_err();
        assert_rooted_captive(&err, "RequestId", "RootedHoldsStored", true);

        // A per-call value, even on the root.
        let root = setup().build();
        let err = root
            .with(RequestId(3))
            .resolve::<RootedHoldsStored>()
            .await
            .map(|_| ())
            .unwrap_err();
        assert_rooted_captive(&err, "RequestId", "RootedHoldsStored", true);
    })
}

/// A `single` that needs a value stored in the root can't have it, unless something
/// registered provides it: that comes first.
#[test]
fn singles_take_registered_providers_before_values_of_the_root() {
    block_on(async {
        let root = Setup::new().handler::<TenantCaptive>().build();
        root.store(Tenant("stored"));
        let err = root.require::<TenantCaptive>().await.map(|_| ());
        assert!(matches!(err, Err(Error::Captive { stored: true, .. })));

        let setup = || {
            Setup::new()
                .handler::<TenantCaptive>()
                .instance(TenantProvider("registered"))
        };
        let root = setup().build();
        root.store(Tenant("stored"));
        root.add_handler(TenantProvider("added"));
        assert!(root.require::<TenantCaptive>().await.is_ok());

        // The nearest value is the captive one, and the only one reported.
        let root = setup().build();
        root.store(Tenant("root"));
        let child = root.child();
        child.store(Tenant("child"));
        child.add_handler(TenantProvider("child"));
        let err = child.require::<TenantCaptive>().await.map(|_| ());
        assert!(matches!(err, Err(Error::Captive { stored: true, .. })));
    })
}

#[test]
fn rooted_takes_values_from_handlers_added_to_the_root_only() {
    block_on(async {
        let root = Setup::new().handler::<RootedHoldsTenant>().build();
        root.add_handler(TenantProvider("acme"));
        let child = root.child();
        assert_eq!(
            child.require::<RootedHoldsTenant>().await.unwrap().tenant,
            "acme"
        );

        let root = Setup::new().handler::<RootedHoldsTenant>().build();
        let child = root.child();
        child.add_handler(TenantProvider("globex"));
        let err = child
            .resolve::<RootedHoldsTenant>()
            .await
            .map(|_| ())
            .unwrap_err();
        assert_rooted_captive(&err, "Tenant", "RootedHoldsTenant", true);
    })
}

/// A single holding a `Lazy` of a scoped type.
struct SingleHoldsLazy {
    work: Lazy<UnitOfWork>,
}

#[handler(single)]
impl SingleHoldsLazy {
    #[constructor]
    fn new(work: Lazy<UnitOfWork>) -> Self {
        SingleHoldsLazy { work }
    }
}

/// A rooted instance holding a `Lazy` of a scoped type.
struct RootedHoldsLazy {
    work: Lazy<UnitOfWork>,
}

#[handler(rooted)]
impl RootedHoldsLazy {
    #[constructor]
    fn new(work: Lazy<UnitOfWork>) -> Self {
        RootedHoldsLazy { work }
    }
}

/// A transient holding a `Lazy` of a scoped type: nothing outlives the context.
struct TransientHoldsLazy {
    work: Lazy<UnitOfWork>,
}

#[handler]
impl TransientHoldsLazy {
    #[constructor]
    fn new(work: Lazy<UnitOfWork>) -> Self {
        TransientHoldsLazy { work }
    }
}

/// A single holding a `Lazy` of a stored value.
struct SingleHoldsLazyStored {
    id: Lazy<RequestId>,
}

#[handler(single)]
impl SingleHoldsLazyStored {
    #[constructor]
    fn new(id: Lazy<RequestId>) -> Self {
        SingleHoldsLazyStored { id }
    }
}

#[test]
fn lazy_keeps_the_captive_check() {
    block_on(async {
        let root = Setup::new()
            .handler::<UnitOfWork>()
            .handler::<SingleHoldsLazy>()
            .handler::<RootedHoldsLazy>()
            .handler::<TransientHoldsLazy>()
            .handler::<SingleHoldsLazyStored>()
            .build();
        let child = root.child();
        child.store(RequestId(5));

        // Building the holders succeeds; forcing the `Lazy` fails.
        let single = child.require::<SingleHoldsLazy>().await.unwrap();
        let err = single.work.get().await.map(|_| ()).unwrap_err();
        assert!(
            matches!(&err, Error::Captive { dependency, single, stored: false, rooted: false }
                if dependency.ends_with("UnitOfWork") && single.ends_with("SingleHoldsLazy")),
            "{err:?}"
        );

        let rooted = child.require::<RootedHoldsLazy>().await.unwrap();
        let err = rooted.work.get().await.map(|_| ()).unwrap_err();
        assert_rooted_captive(&err, "UnitOfWork", "RootedHoldsLazy", false);

        let stored = child.require::<SingleHoldsLazyStored>().await.unwrap();
        let err = stored.id.get().await.map(|_| ()).unwrap_err();
        assert!(
            matches!(
                &err,
                Error::Captive {
                    stored: true,
                    rooted: false,
                    ..
                }
            ),
            "{err:?}"
        );

        let transient = child.require::<TransientHoldsLazy>().await.unwrap();
        assert!(Arc::ptr_eq(
            &transient.work.get().await.unwrap(),
            &child.require::<UnitOfWork>().await.unwrap()
        ));
    })
}

/// A rooted instance whose constructor resolves along an axis itself.
struct RootedSearchesChildren {
    id: Option<u32>,
}

#[handler]
impl RootedSearchesChildren {
    #[constructor(rooted)]
    async fn new(composer: miruken::Composer) -> Result<Self, Error> {
        let id = composer
            .axis(miruken::TraversingAxis::SelfOrChild)
            .resolve::<RequestId>()
            .await?;
        Ok(RootedSearchesChildren {
            id: id.map(|id| id.0),
        })
    }
}

#[test]
fn rooted_takes_values_along_an_axis_from_the_root_only() {
    block_on(async {
        let root = Setup::new().handler::<RootedSearchesChildren>().build();
        root.store(RequestId(6));
        let child = root.child();
        child.store(RequestId(7));
        // The root itself comes first on the axis.
        assert_eq!(
            root.require::<RootedSearchesChildren>().await.unwrap().id,
            Some(6)
        );

        let root = Setup::new().handler::<RootedSearchesChildren>().build();
        let child = root.child();
        child.store(RequestId(7));
        let err = root
            .resolve::<RootedSearchesChildren>()
            .await
            .map(|_| ())
            .unwrap_err();
        assert_rooted_captive(&err, "RequestId", "RootedSearchesChildren", true);
    })
}
