//! Contextual providers: port of Go's `provides/test/for_test.go` (Default,
//! Constructor, Method, Interface, Hierarchy) plus `for_type` on a trait the parent
//! implements.

use std::sync::Arc;

use miruken::constraint::{For, ForGraph};
use miruken::{block_on, handler, Context, Setup};

trait Worker: Send + Sync {
    fn work(&self) -> String;
}

struct ApiClient {
    name: &'static str,
}

struct ApiClientRetry {
    client: Arc<ApiClient>,
}

#[handler]
impl ApiClientRetry {
    #[constructor]
    fn new(client: Arc<ApiClient>) -> Self {
        ApiClientRetry { client }
    }
}

macro_rules! service {
    ($name:ident) => {
        struct $name {
            client: Arc<ApiClient>,
        }

        impl Worker for $name {
            fn work(&self) -> String {
                format!("{} for {}", self.client.name, stringify!($name))
            }
        }

        #[handler(implements(dyn Worker))]
        impl $name {
            #[constructor]
            fn new(client: Arc<ApiClient>) -> Self {
                $name { client }
            }
        }
    };
}

service!(ApiService);
service!(ApiService1);
service!(ApiService2);

struct ApiService3 {
    client: Arc<ApiClientRetry>,
}

impl Worker for ApiService3 {
    fn work(&self) -> String {
        format!("{} for ApiService3", self.client.client.name)
    }
}

struct ApiCluster {
    workers: Vec<Arc<dyn Worker>>,
}

#[handler]
impl ApiCluster {
    #[constructor]
    fn new(workers: Vec<Arc<dyn Worker>>) -> Self {
        ApiCluster { workers }
    }
}

struct ApiProvider {
    def: Arc<ApiClient>,
    client1: Arc<ApiClient>,
    client2: Arc<ApiClient>,
    client3: Arc<ApiClient>,
}

impl Default for ApiProvider {
    fn default() -> Self {
        ApiProvider {
            def: Arc::new(ApiClient { name: "default" }),
            client1: Arc::new(ApiClient { name: "Client1" }),
            client2: Arc::new(ApiClient { name: "Client2" }),
            client3: Arc::new(ApiClient { name: "Client3" }),
        }
    }
}

#[handler]
impl ApiProvider {
    #[provides(for_type = ApiService1)]
    fn client_for_service1(&self) -> Arc<ApiClient> {
        self.client1.clone()
    }

    #[provides(for_type = ApiService2)]
    fn client_for_service2(&self) -> Arc<ApiClient> {
        self.client2.clone()
    }

    #[provides(for_graph = ApiService3)]
    fn client_for_service3(&self) -> Arc<ApiClient> {
        self.client3.clone()
    }

    /// Last, so the contextual providers are tried first (Go prefixes it with `Z`).
    #[provides]
    fn default_client(&self) -> Arc<ApiClient> {
        self.def.clone()
    }

    #[provides]
    fn api_service3(client: Arc<ApiClientRetry>) -> ApiService3 {
        ApiService3 { client }
    }
}

fn setup() -> Context {
    Setup::new()
        .handler::<ApiClientRetry>()
        .handler::<ApiService>()
        .handler::<ApiService1>()
        .handler::<ApiService2>()
        .handler::<ApiCluster>()
        .handler::<ApiProvider>()
        .build()
}

#[test]
fn default() {
    let ctx = setup();
    let svc = block_on(ctx.require::<ApiService>()).unwrap();
    assert_eq!(svc.work(), "default for ApiService");
}

#[test]
fn constructor() {
    let ctx = setup();
    let svc1 = block_on(ctx.require::<ApiService1>()).unwrap();
    assert_eq!(svc1.work(), "Client1 for ApiService1");
    let svc2 = block_on(ctx.require::<ApiService2>()).unwrap();
    assert_eq!(svc2.work(), "Client2 for ApiService2");
}

#[test]
fn method() {
    let ctx = setup();
    let svc3 = block_on(ctx.require::<ApiService3>()).unwrap();
    assert_eq!(svc3.work(), "Client3 for ApiService3");
}

#[test]
fn direct_requests_get_the_default() {
    let ctx = setup();
    let retry = block_on(ctx.require::<ApiClientRetry>()).unwrap();
    assert_eq!(retry.client.name, "default");
    // Asked for directly, no contextual provider applies.
    let client = block_on(ctx.require::<ApiClient>()).unwrap();
    assert_eq!(client.name, "default");
    assert_eq!(block_on(ctx.resolve_all::<ApiClient>()).unwrap().len(), 1);
}

#[test]
fn interface() {
    let ctx = Setup::new()
        .handler::<ApiService2>()
        .handler::<ApiProvider>()
        .build();
    let worker = block_on(ctx.require::<dyn Worker>()).unwrap();
    assert_eq!(worker.work(), "Client2 for ApiService2");
}

#[test]
fn hierarchy() {
    let ctx = setup();
    let cluster = block_on(ctx.require::<ApiCluster>()).unwrap();
    let mut work: Vec<String> = cluster.workers.iter().map(|w| w.work()).collect();
    work.sort();
    // Go also finds `ApiService3` (its provider returns a type implementing `Worker`);
    // Rust matches keys exactly, so only the `implements(dyn Worker)` handlers are here.
    assert_eq!(
        work,
        [
            "Client1 for ApiService1",
            "Client2 for ApiService2",
            "default for ApiService",
        ]
    );
}

// --- `for_type` naming a trait the parent implements ----------------------------

trait Greeter: Send + Sync {
    fn greet(&self) -> String;
}

struct Name(&'static str);

struct English {
    name: Arc<Name>,
}

impl Greeter for English {
    fn greet(&self) -> String {
        format!("Hello, {}", self.name.0)
    }
}

#[handler(implements(dyn Greeter))]
impl English {
    #[constructor]
    fn new(name: Arc<Name>) -> Self {
        English { name }
    }
}

struct Plain {
    name: Arc<Name>,
}

#[handler]
impl Plain {
    #[constructor]
    fn new(name: Arc<Name>) -> Self {
        Plain { name }
    }
}

#[derive(Default)]
struct Names;

#[handler]
impl Names {
    #[provides(for_type = dyn Greeter)]
    fn for_greeters() -> Name {
        Name("greeter")
    }

    #[provides(for_type = Outer)]
    fn for_outer() -> Name {
        Name("outer")
    }

    #[provides(for_graph = Graph)]
    fn for_graph() -> Name {
        Name("graph")
    }

    #[provides]
    fn anyone() -> Name {
        Name("anyone")
    }
}

/// Builds a `Plain`, which asks for the `Name`.
struct Outer {
    plain: Arc<Plain>,
}

#[handler]
impl Outer {
    #[constructor]
    fn new(plain: Arc<Plain>) -> Self {
        Outer { plain }
    }
}

struct Graph {
    plain: Arc<Plain>,
}

#[handler]
impl Graph {
    #[constructor]
    fn new(plain: Arc<Plain>) -> Self {
        Graph { plain }
    }
}

#[test]
fn for_type_is_the_immediate_parent_and_for_graph_any_ancestor() {
    let ctx = Setup::new()
        .handler::<Plain>()
        .handler::<Outer>()
        .handler::<Graph>()
        .handler::<Names>()
        .build();
    // `Outer` is the grandparent of the `Name`: `for_type = Outer` doesn't apply.
    let outer = block_on(ctx.require::<Outer>()).unwrap();
    assert_eq!(outer.plain.name.0, "anyone");
    // `for_graph = Graph` does.
    let graph = block_on(ctx.require::<Graph>()).unwrap();
    assert_eq!(graph.plain.name.0, "graph");
}

#[test]
fn for_type_matches_implemented_traits() {
    let ctx = Setup::new()
        .handler::<English>()
        .handler::<Plain>()
        .handler::<Names>()
        .build();
    // Through the trait, or the handler type itself: either way an `English`, which
    // implements `dyn Greeter`, is being built.
    let greeter = block_on(ctx.require::<dyn Greeter>()).unwrap();
    assert_eq!(greeter.greet(), "Hello, greeter");
    let english = block_on(ctx.require::<English>()).unwrap();
    assert_eq!(english.name.0, "greeter");
    let plain = block_on(ctx.require::<Plain>()).unwrap();
    assert_eq!(plain.name.0, "anyone");
}

#[test]
fn for_constraints_are_implied_and_required() {
    use miruken::Constraint;
    let for_type = For::<ApiService1>::new();
    let for_graph = ForGraph::<dyn Worker>::new();
    assert!(for_type.required() && for_type.implied());
    assert!(for_graph.required() && for_graph.implied());
    assert_eq!(
        format!("{for_type:?}"),
        format!("For<{}>", std::any::type_name::<ApiService1>())
    );
}
