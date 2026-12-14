//! Deterministic disposal of scoped and rooted instances (Go's `Disposable` and the
//! context lifestyle's disposal on end).

use std::sync::{Arc, Mutex, Weak};

use miruken::{block_on, handler, Context, ContextState, Disposable, EndReason, Setup};

/// Shared record of what was disposed, stored in the root context.
#[derive(Default)]
struct Log(Mutex<Vec<&'static str>>);

impl Log {
    fn push(&self, name: &'static str) {
        self.0.lock().unwrap().push(name);
    }
    fn entries(&self) -> Vec<&'static str> {
        self.0.lock().unwrap().clone()
    }
}

/// Created first: the others depend on it.
struct Connection(Arc<Log>);

#[handler(scoped, disposable)]
impl Connection {
    #[constructor]
    fn new(log: Arc<Log>) -> Self {
        Connection(log)
    }
}

impl Disposable for Connection {
    fn dispose(&self) {
        self.0.push("connection");
    }
}

struct UnitOfWork {
    log: Arc<Log>,
    _connection: Arc<Connection>,
}

#[handler(scoped, disposable)]
impl UnitOfWork {
    #[constructor]
    fn new(log: Arc<Log>, connection: Arc<Connection>) -> Self {
        UnitOfWork {
            log,
            _connection: connection,
        }
    }
}

impl Disposable for UnitOfWork {
    fn dispose(&self) {
        self.log.push("unit of work");
    }
}

struct Settings(Arc<Log>);

#[handler(rooted, disposable)]
impl Settings {
    #[constructor]
    fn new(log: Arc<Log>) -> Self {
        Settings(log)
    }
}

impl Disposable for Settings {
    fn dispose(&self) {
        self.0.push("settings");
    }
}

/// Transient: never managed, so never disposed by a context.
struct Scratch(Arc<Log>);

#[handler(disposable)]
impl Scratch {
    #[constructor]
    fn new(log: Arc<Log>) -> Self {
        Scratch(log)
    }
}

impl Disposable for Scratch {
    fn dispose(&self) {
        self.0.push("scratch");
    }
}

/// A scoped instance holding its own context: a reference cycle until the end.
struct Holder {
    _ctx: Context,
}

#[handler(scoped)]
impl Holder {
    #[constructor]
    fn new(ctx: Context) -> Self {
        Holder { _ctx: ctx }
    }
}

fn root() -> (Context, Arc<Log>) {
    let log = Arc::new(Log::default());
    let root = Setup::new()
        .handler::<Connection>()
        .handler::<UnitOfWork>()
        .handler::<Settings>()
        .handler::<Scratch>()
        .handler::<Holder>()
        .build();
    root.store_shared(log.clone());
    (root, log)
}

#[test]
fn instances_are_disposed_in_reverse_creation_order() {
    let (root, log) = root();
    block_on(root.require::<UnitOfWork>()).unwrap();
    assert!(log.entries().is_empty());
    root.end();
    assert_eq!(log.entries(), ["unit of work", "connection"]);
}

#[test]
fn instances_are_disposed_once() {
    let (root, log) = root();
    block_on(root.require::<Connection>()).unwrap();
    block_on(root.require::<Connection>()).unwrap();
    root.end();
    root.end();
    assert_eq!(log.entries(), ["connection"]);
}

#[test]
fn ending_a_child_disposes_its_instances_only() {
    let (root, log) = root();
    let child = root.child();
    block_on(root.require::<Connection>()).unwrap();
    block_on(child.require::<UnitOfWork>()).unwrap();
    child.end();
    assert_eq!(log.entries(), ["unit of work", "connection"]);
    root.end();
    assert_eq!(log.entries(), ["unit of work", "connection", "connection"]);
}

#[test]
fn ending_a_parent_disposes_its_descendants_first() {
    let (root, log) = root();
    let child = root.child();
    block_on(root.require::<Connection>()).unwrap();
    block_on(child.require::<UnitOfWork>()).unwrap();
    root.end();
    assert_eq!(log.entries(), ["unit of work", "connection", "connection"]);
}

#[test]
fn rooted_instances_are_disposed_with_the_root() {
    let (root, log) = root();
    let child = root.child();
    block_on(child.require::<Settings>()).unwrap();
    child.end();
    assert!(log.entries().is_empty());
    root.end();
    assert_eq!(log.entries(), ["settings"]);
}

#[test]
fn transient_instances_are_not_disposed() {
    let (root, log) = root();
    block_on(root.require::<Scratch>()).unwrap();
    root.end();
    assert!(log.entries().is_empty());
}

#[test]
fn dropping_a_context_disposes_its_instances() {
    let (root, log) = root();
    let child = root.child();
    block_on(child.require::<UnitOfWork>()).unwrap();
    drop(child);
    assert_eq!(log.entries(), ["unit of work", "connection"]);
}

#[test]
fn disposable_handlers_resolve_as_trait_objects() {
    let (root, log) = root();
    block_on(root.require::<Connection>()).unwrap();
    let disposable = block_on(root.require::<dyn Disposable>()).unwrap();
    disposable.dispose();
    assert_eq!(log.entries(), ["connection"]);
}

#[test]
fn a_scoped_instance_holding_its_context_is_freed_after_end() {
    let (root, _) = root();
    let child = root.child();
    let holder: Weak<Holder> = Arc::downgrade(&block_on(child.require::<Holder>()).unwrap());
    assert!(holder.upgrade().is_some());
    child.end();
    assert!(holder.upgrade().is_none());
}

#[test]
fn dispose_ends_the_context() {
    let (root, log) = root();
    let child = root.child();
    block_on(child.require::<Connection>()).unwrap();
    child.dispose();
    assert_eq!(child.state(), ContextState::Ended);
    assert_eq!(child.end_reason(), Some(EndReason::Disposed));
    assert_eq!(log.entries(), ["connection"]);
}

#[test]
fn a_context_is_disposable() {
    let (root, _) = root();
    let child = root.child();
    let disposable: &dyn Disposable = &child;
    disposable.dispose();
    assert_eq!(child.end_reason(), Some(EndReason::Disposed));
}
