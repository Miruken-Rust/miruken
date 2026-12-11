//! Task D3: binding metadata (Go's `Binding.Metadata()`, from struct tags) with
//! `#[meta(expr)]` on methods and `#[handler(meta(expr))]`.

use std::sync::{Arc, Mutex};

use miruken::{
    block_on, handler, Describe, Error, Filter, FilterSpec, HandleContext, Next, Outcome, Setup,
};

#[derive(Debug, PartialEq)]
struct Audit(&'static str);

#[derive(Debug, PartialEq)]
struct Timeout(u32);

#[derive(Debug, PartialEq)]
struct Owner(&'static str);

struct Ship;
struct Cancel;

#[derive(Default)]
#[allow(dead_code)]
struct Orders;

#[handler(meta(Owner("orders")), meta(Timeout(30)))]
impl Orders {
    #[handles]
    #[meta(Audit("ship"))]
    #[meta(Timeout(5))]
    fn ship(_cmd: &Ship) {}

    #[handles]
    fn cancel(_cmd: &Cancel) {}

    #[provides]
    #[meta(Audit("count"))]
    fn count() -> u32 {
        0
    }
}

fn with_binding<R>(name: &str, f: impl FnOnce(&miruken::Binding) -> R) -> R {
    let descriptor = Orders::describe();
    let binding = descriptor
        .bindings()
        .iter()
        .find(|b| b.name() == name)
        .unwrap();
    f(binding)
}

#[test]
fn metadata_on_a_method() {
    with_binding("ship", |b| {
        assert_eq!(b.metadata::<Audit>(), Some(&Audit("ship")));
        assert!(b.metadata::<String>().is_none());
    });
    with_binding("count", |b| {
        assert_eq!(b.metadata::<Audit>(), Some(&Audit("count")));
    });
}

#[test]
fn metadata_on_the_handler_reaches_every_binding() {
    for name in ["ship", "cancel", "count", "constructor"] {
        with_binding(name, |b| {
            assert_eq!(b.metadata::<Owner>(), Some(&Owner("orders")), "{name}");
        });
    }
    with_binding("cancel", |b| assert!(b.metadata::<Audit>().is_none()));
}

#[test]
fn method_metadata_comes_before_the_handler_metadata() {
    with_binding("ship", |b| {
        assert_eq!(b.metadata::<Timeout>(), Some(&Timeout(5)));
        let all: Vec<&Timeout> = b.metadata_all::<Timeout>().collect();
        assert_eq!(all, [&Timeout(5), &Timeout(30)]);
    });
    with_binding("cancel", |b| {
        assert_eq!(b.metadata::<Timeout>(), Some(&Timeout(30)));
    });
}

// --- filters read the binding's metadata ----------------------------------------

/// Records the `Audit` metadata of every binding it wraps.
#[derive(Clone, Default)]
struct Auditor(Arc<Mutex<Vec<&'static str>>>);

impl Filter for Auditor {
    async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        if let Some(audit) = ctx.binding().metadata::<Audit>() {
            self.0.lock().unwrap().push(audit.0);
        }
        next.pipe().await
    }
}

#[test]
fn filters_read_binding_metadata() {
    block_on(async {
        let auditor = Auditor::default();
        let ctx = Setup::new()
            .handler::<Orders>()
            .filter_spec(FilterSpec::instance(auditor.clone()))
            .build();
        ctx.command(&Ship).await.unwrap();
        ctx.command(&Cancel).await.unwrap();
        assert_eq!(*auditor.0.lock().unwrap(), ["ship"]);
    })
}

// A handler method reads its own binding's metadata.

struct Describe_;

#[miruken::handles]
#[meta(Audit("described"))]
fn describe_self(_cmd: &Describe_, ctx: &HandleContext<'_>) -> &'static str {
    ctx.binding().metadata::<Audit>().map_or("none", |a| a.0)
}

#[test]
fn handler_method_reads_its_metadata() {
    block_on(async {
        let ctx = Setup::new().handler::<describe_self>().build();
        let reply: &str = ctx.request(&Describe_).await.unwrap();
        assert_eq!(reply, "described");
    })
}
