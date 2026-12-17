//! Objects bound to a context: port of Go's `TestContextual`
//! (`context/test/context_test.go`).

#![allow(clippy::disallowed_names)]

mod common;

use std::any::Any;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use common::Counted;
use miruken::{
    block_on, handler, Context, Contextual, ContextualBase, ContextualObserver, Disposable, Error,
    HandlerInstance, Implements, Setup,
};

trait Counter: Send + Sync {
    fn inc(&self) -> usize;
    fn count(&self) -> usize;
}

#[derive(Default, Implements)]
#[implements(dyn Counter)]
struct Foo(Counted);

impl Counter for Foo {
    fn inc(&self) -> usize {
        self.0.inc()
    }
    fn count(&self) -> usize {
        self.0.count()
    }
}

#[derive(Default)]
struct Bar(Counted);

impl Counter for Bar {
    fn inc(&self) -> usize {
        self.0.inc()
    }
    fn count(&self) -> usize {
        self.0.count()
    }
}

/// Go's `ScopedService`.
#[derive(Default)]
struct ScopedService {
    base: ContextualBase,
    disposed: AtomicBool,
    foo: Arc<Foo>,
}

#[handler(scoped, disposable, contextual)]
impl ScopedService {
    #[handles]
    fn count(&self, counter: &dyn Counter) {
        assert!(self.context().is_some(), "context not assigned");
        counter.inc();
    }

    #[provides]
    fn provide_foo(&self) -> Arc<Foo> {
        assert!(self.context().is_some(), "context not assigned");
        self.foo.inc();
        self.foo.clone()
    }
}

impl Contextual for ScopedService {
    fn contextual(&self) -> &ContextualBase {
        &self.base
    }
}

impl Disposable for ScopedService {
    fn dispose(&self) {
        self.disposed.store(true, Ordering::SeqCst);
    }
}

impl ScopedService {
    fn disposed(&self) -> bool {
        self.disposed.load(Ordering::SeqCst)
    }
}

impl RootedService {
    fn disposed(&self) -> bool {
        self.disposed.load(Ordering::SeqCst)
    }
}

/// Go's `RootedService`.
#[derive(Default)]
struct RootedService {
    base: ContextualBase,
    disposed: AtomicBool,
    bar: Arc<Bar>,
}

#[handler(rooted, disposable, contextual)]
impl RootedService {
    #[handles]
    fn handle_bar(&self, bar: &Bar) {
        assert!(self.context().is_some(), "context not assigned");
        bar.inc();
        bar.inc();
    }

    #[provides]
    fn provide_counter(&self) -> Arc<dyn Counter> {
        assert!(self.context().is_some(), "context not assigned");
        self.bar.inc();
        self.bar.inc();
        self.bar.clone()
    }
}

impl Contextual for RootedService {
    fn contextual(&self) -> &ContextualBase {
        &self.base
    }
}

impl Disposable for RootedService {
    fn dispose(&self) {
        self.disposed.store(true, Ordering::SeqCst);
    }
}

/// Go's `LifestyleMismatch`: a single depending on a scoped service.
struct LifestyleMismatch;

#[handler(single)]
impl LifestyleMismatch {
    #[constructor]
    fn new(_service: Arc<ScopedService>) -> Self {
        LifestyleMismatch
    }
}

fn root_context() -> Context {
    Setup::new()
        .implements::<Foo>()
        .handler::<ScopedService>()
        .handler::<RootedService>()
        .build()
}

fn address(contextual: &(dyn Any + Send + Sync)) -> usize {
    contextual as *const (dyn Any + Send + Sync) as *const () as usize
}

fn address_of<T>(service: &Arc<T>) -> usize {
    Arc::as_ptr(service) as *const () as usize
}

/// Go's `ContextualObserver`: index 0 is `changing`, 1 is `changed`.
#[derive(Default)]
struct Observed {
    contextual: [Option<usize>; 2],
    old: [Option<Context>; 2],
    new: [Option<Context>; 2],
}

#[derive(Default)]
struct Recorder {
    seen: Mutex<Observed>,
    use_ctx: Option<Context>,
}

impl ContextualObserver for Recorder {
    fn changing(
        &self,
        contextual: &(dyn Any + Send + Sync),
        old: Option<&Context>,
        new: &mut Option<Context>,
    ) {
        let mut seen = self.seen.lock().unwrap();
        seen.contextual[0] = Some(address(contextual));
        seen.old[0] = old.cloned();
        seen.new[0] = new.clone();
        if let Some(ctx) = &self.use_ctx {
            *new = Some(ctx.clone());
        }
    }

    fn changed(
        &self,
        contextual: &(dyn Any + Send + Sync),
        old: Option<&Context>,
        new: Option<&Context>,
    ) {
        let mut seen = self.seen.lock().unwrap();
        seen.contextual[1] = Some(address(contextual));
        seen.old[1] = old.cloned();
        seen.new[1] = new.cloned();
    }
}

#[test]
fn context_initially_empty() {
    let service = ScopedService::default();
    assert!(service.context().is_none());
}

#[test]
fn set_context() {
    let service = Arc::new(ScopedService::default());
    let root = Setup::new().build();
    service.set_context(Some(&root));
    assert_eq!(service.context(), Some(root));
}

#[test]
fn adds_contextual_to_context() {
    let service = Arc::new(ScopedService::default());
    let root = Setup::new().build();
    service.set_context(Some(&root));
    let services = block_on(root.resolve_all::<ScopedService>()).unwrap();
    assert_eq!(services.len(), 1);
    assert!(Arc::ptr_eq(&services[0], &service));
}

#[test]
fn removes_contextual_from_context() {
    let service = Arc::new(ScopedService::default());
    let root = Setup::new().build();
    service.set_context(Some(&root));
    let services = block_on(root.resolve_all::<ScopedService>()).unwrap();
    assert_eq!(services.len(), 1);
    assert!(Arc::ptr_eq(&services[0], &service));
    service.set_context(None);
    let services = block_on(root.resolve_all::<ScopedService>()).unwrap();
    assert!(services.is_empty());
    // Only the registered handlers are left.
    let handlers = root.handlers().handlers();
    assert!(handlers.iter().all(HandlerInstance::is_registry));
}

#[test]
fn observes_set_context() {
    let service = Arc::new(ScopedService::default());
    let observer = Arc::new(Recorder::default());
    let _sub = service.contextual().observe_shared(observer.clone());
    let root = Setup::new().build();
    service.set_context(Some(&root));
    assert_eq!(service.context(), Some(root.clone()));
    let seen = observer.seen.lock().unwrap();
    assert_eq!(seen.contextual, [Some(address_of(&service)); 2]);
    assert_eq!(seen.old, [None, None]);
    assert_eq!(seen.new, [Some(root.clone()), Some(root)]);
}

#[test]
fn observes_clear_context() {
    let service = Arc::new(ScopedService::default());
    let root = Setup::new().build();
    service.set_context(Some(&root));
    let observer = Arc::new(Recorder::default());
    let _sub = service.contextual().observe_shared(observer.clone());
    service.set_context(None);
    assert!(service.context().is_none());
    let seen = observer.seen.lock().unwrap();
    assert_eq!(seen.contextual, [Some(address_of(&service)); 2]);
    assert_eq!(seen.old, [Some(root.clone()), Some(root)]);
    assert_eq!(seen.new, [None, None]);
}

#[test]
fn observes_replace_context() {
    let service = Arc::new(ScopedService::default());
    let root = Setup::new().build();
    let child = root.child();
    let observer = Arc::new(Recorder {
        use_ctx: Some(child.clone()),
        ..Recorder::default()
    });
    let _sub = service.contextual().observe_shared(observer.clone());
    service.set_context(Some(&root));
    assert_eq!(service.context(), Some(child.clone()));
    let seen = observer.seen.lock().unwrap();
    assert_eq!(seen.contextual, [Some(address_of(&service)); 2]);
    assert_eq!(seen.old, [None, None]);
    assert_eq!(seen.new, [Some(root), Some(child.clone())]);
    // It went to the replacement's handlers.
    assert_eq!(child.handlers().len(), 1);
}

#[test]
fn unsubscribed_observer_hears_nothing() {
    let service = Arc::new(ScopedService::default());
    let observer = Arc::new(Recorder::default());
    service
        .contextual()
        .observe_shared(observer.clone())
        .unsubscribe();
    service.set_context(Some(&Setup::new().build()));
    assert_eq!(observer.seen.lock().unwrap().contextual, [None, None]);
}

#[test]
fn resolve_context_assigned() {
    let root = root_context();
    let service = block_on(root.require::<ScopedService>()).unwrap();
    assert_eq!(service.context(), Some(root.clone()));
    assert!(!service.disposed());
    let service2 = block_on(root.require::<ScopedService>()).unwrap();
    assert!(Arc::ptr_eq(&service, &service2));
}

#[test]
fn resolve_same_contextual_without_qualifier() {
    let root = root_context();
    let child = root.child();
    let service = block_on(root.require::<ScopedService>()).unwrap();
    assert_eq!(service.context(), Some(root.clone()));
    // The root's instance is among the root's handlers, so the child finds it.
    let child_service = block_on(child.require::<ScopedService>()).unwrap();
    assert!(Arc::ptr_eq(&service, &child_service));
}

#[test]
fn resolve_child_context_assigned() {
    let root = root_context();
    let child = root.child();
    let service = block_on(root.require::<ScopedService>()).unwrap();
    let child_service = block_on(child.resolve_explicit::<ScopedService>())
        .unwrap()
        .unwrap();
    assert_eq!(child_service.context(), Some(child.clone()));
    assert!(!Arc::ptr_eq(&service, &child_service));
    assert!(!child_service.disposed());
    child.end();
    assert!(child_service.disposed());
    assert!(child_service.context().is_none());
    assert!(!service.disposed());
    root.end();
    assert!(service.disposed());
}

#[test]
fn resolve_disposed_when_context_ends() {
    let root = root_context();
    let service = block_on(root.require::<ScopedService>()).unwrap();
    assert_eq!(service.context(), Some(root.clone()));
    assert!(!service.disposed());
    root.end();
    assert!(service.context().is_none());
    assert!(service.disposed());
    let err = block_on(root.resolve::<ScopedService>()).err().unwrap();
    assert!(matches!(err, Error::ContextEnded { .. }), "{err:?}");
}

#[test]
fn resolve_unmanaged_when_context_nil() {
    let root = root_context();
    let service = block_on(root.require::<ScopedService>()).unwrap();
    service.set_context(None);
    assert!(service.disposed());
    let service2 = block_on(root.require::<ScopedService>()).unwrap();
    assert!(!Arc::ptr_eq(&service, &service2));
    assert_eq!(service2.context(), Some(root.clone()));
    // The released instance is not disposed again when the context ends.
    root.end();
    assert!(service2.disposed());
}

#[test]
fn resolve_root_context_assigned() {
    let root = root_context();
    let child1 = root.child();
    let child2 = root.child();
    let service = block_on(child1.require::<RootedService>()).unwrap();
    assert_eq!(service.context(), Some(root.clone()));
    assert!(!service.disposed());
    let service2 = block_on(child2.require::<RootedService>()).unwrap();
    assert!(Arc::ptr_eq(&service, &service2));
    child1.end();
    assert!(!service.disposed());
    root.end();
    assert!(service.disposed());
    assert!(service.context().is_none());
}

#[test]
fn resolve_fail_if_context_changed_non_nil() {
    let root = root_context();
    let service = block_on(root.require::<ScopedService>()).unwrap();
    let child = root.child();
    let panic = catch_unwind(AssertUnwindSafe(|| service.set_context(Some(&child))))
        .expect_err("moving a managed instance should panic");
    let message = panic.downcast_ref::<&str>().copied().unwrap_or_default();
    assert_eq!(message, "managed instances cannot change context");
    // Nothing changed.
    assert_eq!(service.context(), Some(root.clone()));
    assert!(!service.disposed());
}

#[test]
fn infer_handles_invariant() {
    let root = root_context();
    let bar = Bar::default();
    block_on(root.command(&bar)).unwrap();
    assert_eq!(bar.count(), 2);
}

#[test]
fn infer_handles_contravariant() {
    let root = root_context();
    let foo = Foo::default();
    block_on(root.command(&foo)).unwrap();
    assert_eq!(foo.count(), 1);
}

#[test]
fn infer_build_invariant() {
    let root = root_context();
    let foo = block_on(root.require::<Foo>()).unwrap();
    assert_eq!(foo.count(), 1);
}

#[test]
fn infer_build_covariant() {
    let root = Setup::new().handler::<RootedService>().build();
    let counter = block_on(root.require::<dyn Counter>()).unwrap();
    assert_eq!(counter.count(), 2);
}

#[test]
fn infer_reject_scoped_dependency_in_singleton() {
    let root = Setup::new()
        .handler::<ScopedService>()
        .handler::<LifestyleMismatch>()
        .build();
    let err = block_on(root.resolve::<LifestyleMismatch>()).err().unwrap();
    assert!(matches!(err, Error::Captive { .. }), "{err:?}");
}

#[test]
fn contextual_is_resolvable_as_a_trait_object() {
    let root = root_context();
    let service = block_on(root.require::<ScopedService>()).unwrap();
    let contextual = block_on(root.require::<dyn Contextual>()).unwrap();
    assert_eq!(contextual.context(), Some(root.clone()));
    assert_eq!(
        Arc::as_ptr(&contextual) as *const () as usize,
        address_of(&service)
    );
}

#[test]
fn end_context_ends_the_context() {
    let root = root_context();
    let child = root.child();
    let service = block_on(child.resolve_explicit::<ScopedService>())
        .unwrap()
        .unwrap();
    service.end_context();
    assert!(child.is_ended());
    assert!(!root.is_ended());
    assert!(service.disposed());
}
