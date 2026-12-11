//! Constraints: port of Go's `test/constraint_test.go` (No Constraints, Named,
//! Metadata, Qualifier) plus the Rust surface (`with_constraint`, `#[constraint]`,
//! custom and implied constraints).

use std::sync::Arc;

use miruken::constraint::{Group, Metadata, Named, Qualifier};
use miruken::{block_on, handler, Constraint, Context, Error, HandleContext, Handles, Setup};

trait Person: Send + Sync {
    fn first_name(&self) -> &str;
    fn last_name(&self) -> &str;
}

struct PersonData {
    first_name: &'static str,
    last_name: &'static str,
}

impl Person for PersonData {
    fn first_name(&self) -> &str {
        self.first_name
    }

    fn last_name(&self) -> &str {
        self.last_name
    }
}

/// Go's `Doctor` (a struct embedding `Metadata` set to `{"Job": "Doctor"}`).
fn doctor() -> Metadata {
    Metadata::new().with("Job", "Doctor")
}

/// Go's `Programmer` (`Qualifier[Programmer]`): a marker type.
struct Programmer;

#[derive(Default)]
struct PersonProvider;

#[handler]
impl PersonProvider {
    #[provides(single, meta(Job = "Doctor"))]
    fn doctor() -> Arc<dyn Person> {
        Arc::new(PersonData {
            first_name: "Jack",
            last_name: "Zigler",
        })
    }

    #[provides(single, qualifier = Programmer)]
    fn programmer() -> Arc<dyn Person> {
        Arc::new(PersonData {
            first_name: "Paul",
            last_name: "Allen",
        })
    }
}

#[derive(Default)]
struct NoConstraintProvider;

#[handler]
impl NoConstraintProvider {
    #[provides]
    fn person() -> Arc<dyn Person> {
        Arc::new(PersonData {
            first_name: "Benjamin",
            last_name: "Franklin",
        })
    }
}

trait AppSettings: Send + Sync {
    fn server_url(&self) -> &'static str;
}

struct LocalSettings;

impl AppSettings for LocalSettings {
    fn server_url(&self) -> &'static str {
        "http://localhost/Server"
    }
}

#[handler(implements(dyn AppSettings))]
impl LocalSettings {
    #[constructor(single, named = "local")]
    fn new() -> Self {
        LocalSettings
    }
}

struct RemoteSettings;

impl AppSettings for RemoteSettings {
    fn server_url(&self) -> &'static str {
        "https://remote/Server"
    }
}

#[handler(implements(dyn AppSettings))]
impl RemoteSettings {
    #[constructor(single, named = "remote")]
    fn new() -> Self {
        RemoteSettings
    }
}

struct Hospital {
    doctor: Arc<dyn Person>,
    programmer: Arc<dyn Person>,
}

#[handler]
impl Hospital {
    #[constructor]
    fn new(
        #[constraint(doctor())] doctor: Arc<dyn Person>,
        #[constraint(Qualifier::<Programmer>::new())] programmer: Arc<dyn Person>,
    ) -> Self {
        Hospital { doctor, programmer }
    }
}

struct Client {
    local: Arc<dyn AppSettings>,
    remote: Arc<dyn AppSettings>,
}

#[handler]
impl Client {
    #[constructor]
    fn new(
        #[named("local")] local: Arc<dyn AppSettings>,
        #[named("remote")] remote: Arc<dyn AppSettings>,
    ) -> Self {
        Client { local, remote }
    }
}

fn setup() -> Context {
    Setup::new()
        .handler::<PersonProvider>()
        .handler::<LocalSettings>()
        .handler::<RemoteSettings>()
        .handler::<Hospital>()
        .handler::<Client>()
        .build()
}

// --- No Constraints ------------------------------------------------------------

#[test]
fn no_constraints_resolve() {
    let ctx = setup();
    assert!(block_on(ctx.resolve::<dyn AppSettings>())
        .unwrap()
        .is_some());
}

#[test]
fn no_constraints_resolve_all() {
    let ctx = setup();
    assert_eq!(
        block_on(ctx.resolve_all::<dyn AppSettings>())
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn no_constraints_context() {
    let ctx = Setup::new().handler::<NoConstraintProvider>().build();
    let person = block_on(ctx.resolve::<dyn Person>()).unwrap().unwrap();
    assert_eq!(person.first_name(), "Benjamin");
    // A binding without constraints can't satisfy a required one.
    let person = block_on(ctx.with_constraint(doctor()).resolve::<dyn Person>()).unwrap();
    assert!(person.is_none());
}

// --- Named -----------------------------------------------------------------------

#[test]
fn named_resolve() {
    let ctx = setup();
    let local = block_on(ctx.resolve_named::<dyn AppSettings>("local"))
        .unwrap()
        .unwrap();
    assert_eq!(local.server_url(), "http://localhost/Server");
    let remote = block_on(
        ctx.with_constraint(Named::new("remote"))
            .resolve::<dyn AppSettings>(),
    )
    .unwrap()
    .unwrap();
    assert_eq!(remote.server_url(), "https://remote/Server");
}

#[test]
fn named_resolve_all() {
    let ctx = setup();
    let remote = block_on(
        ctx.with_constraint(Named::new("remote"))
            .resolve_all::<dyn AppSettings>(),
    )
    .unwrap();
    assert_eq!(remote.len(), 1);
    assert_eq!(remote[0].server_url(), "https://remote/Server");
}

#[test]
fn named_inject() {
    let ctx = setup();
    let client = block_on(ctx.require::<Client>()).unwrap();
    assert_eq!(client.local.server_url(), "http://localhost/Server");
    assert_eq!(client.remote.server_url(), "https://remote/Server");
}

// --- Metadata and Qualifier ------------------------------------------------------

#[test]
fn metadata_resolve() {
    let ctx = setup();
    let doctor = block_on(ctx.with_constraint(doctor()).require::<dyn Person>()).unwrap();
    assert_eq!(doctor.first_name(), "Jack");
    assert_eq!(doctor.last_name(), "Zigler");

    let programmer = block_on(
        ctx.with_constraint(Qualifier::<Programmer>::new())
            .require::<dyn Person>(),
    )
    .unwrap();
    assert_eq!(programmer.first_name(), "Paul");
    assert_eq!(programmer.last_name(), "Allen");
}

#[test]
fn metadata_resolve_all() {
    let ctx = setup();
    let programmers = block_on(
        ctx.with_constraint(Qualifier::<Programmer>::new())
            .resolve_all::<dyn Person>(),
    )
    .unwrap();
    assert_eq!(programmers.len(), 1);
}

#[test]
fn metadata_inject() {
    let ctx = setup();
    let hospital = block_on(ctx.require::<Hospital>()).unwrap();
    assert_eq!(hospital.doctor.first_name(), "Jack");
    assert_eq!(hospital.doctor.last_name(), "Zigler");
    assert_eq!(hospital.programmer.first_name(), "Paul");
    assert_eq!(hospital.programmer.last_name(), "Allen");
}

#[test]
fn metadata_must_match_every_pair() {
    let ctx = setup();
    let more = doctor().with("Shift", "Night");
    assert!(block_on(ctx.with_constraint(more).resolve::<dyn Person>())
        .unwrap()
        .is_none());
    assert!(
        block_on(ctx.with_constraint(Metadata::new()).resolve::<dyn Person>())
            .unwrap()
            .is_none()
    );
    let collected: Metadata = [("Job", "Doctor")].into_iter().collect();
    assert_eq!(collected, doctor());
}

#[test]
fn qualifiers_differ_by_type() {
    struct Manager;
    let ctx = setup();
    assert!(block_on(
        ctx.with_constraint(Qualifier::<Manager>::new())
            .resolve::<dyn Person>()
    )
    .unwrap()
    .is_none());
}

// --- Layers, stored values and nested calls ------------------------------------

struct Name(&'static str);

struct Greeting(String);

#[derive(Default)]
struct Greetings;

#[handler]
impl Greetings {
    #[provides]
    fn name() -> Name {
        Name("World")
    }

    #[provides(named = "greeting")]
    fn greeting(name: Arc<Name>) -> Greeting {
        Greeting(format!("Hello, {}", name.0))
    }
}

#[test]
fn constraints_do_not_reach_nested_calls() {
    let ctx = Setup::new().handler::<Greetings>().build();
    // `greeting` resolves `Name` without the caller's constraint.
    let greeting = block_on(
        ctx.with_constraint(Named::new("greeting"))
            .require::<Greeting>(),
    )
    .unwrap();
    assert_eq!(greeting.0, "Hello, World");
    // The unconstrained call matches the named binding too (Named isn't required).
    assert!(block_on(ctx.resolve::<Greeting>()).unwrap().is_some());
    // A different name doesn't.
    assert!(block_on(ctx.resolve_named::<Greeting>("other"))
        .unwrap()
        .is_none());
}

#[test]
fn stored_values_ignore_constrained_calls() {
    let ctx = Setup::new().build();
    ctx.store(Name("stored"));
    assert!(block_on(ctx.resolve::<Name>()).unwrap().is_some());
    assert!(
        block_on(ctx.with_constraint(Named::new("x")).resolve::<Name>())
            .unwrap()
            .is_none()
    );
    // Nor do per-call values.
    let with = ctx.with(Name("layer")).with_constraint(Named::new("x"));
    assert!(block_on(with.resolve::<Name>()).unwrap().is_none());
}

#[test]
fn layered_constraints_combine() {
    let ctx = setup();
    // Both constraints must be satisfied by one of the binding's.
    let both = ctx
        .with_constraint(doctor())
        .with_constraint(Qualifier::<Programmer>::new());
    assert!(block_on(both.resolve::<dyn Person>()).unwrap().is_none());
}

// --- Commands, custom and implied constraints ----------------------------------

/// A custom constraint: matches the same tenant.
#[derive(Debug, PartialEq)]
struct Tenant(&'static str);

impl Constraint for Tenant {
    fn satisfies(&self, required: Option<&dyn Constraint>, _ctx: &HandleContext<'_>) -> bool {
        required
            .and_then(|r| r.downcast_ref::<Tenant>())
            .is_some_and(|r| r == self)
    }
}

/// An implied, required constraint: only greedy calls.
#[derive(Debug)]
struct OnlyGreedy;

impl Constraint for OnlyGreedy {
    fn required(&self) -> bool {
        true
    }

    fn implied(&self) -> bool {
        true
    }

    fn satisfies(&self, _required: Option<&dyn Constraint>, ctx: &HandleContext<'_>) -> bool {
        ctx.greedy()
    }
}

/// A required constraint: callbacks must ask for it.
#[derive(Debug)]
struct Secret;

impl Constraint for Secret {
    fn required(&self) -> bool {
        true
    }

    fn satisfies(&self, required: Option<&dyn Constraint>, _ctx: &HandleContext<'_>) -> bool {
        required.is_some_and(|r| r.is::<Secret>())
    }
}

struct Ping;

#[derive(Default)]
struct Pinger;

#[handler]
impl Pinger {
    #[handles(constraint = Tenant("acme"))]
    fn acme(_ping: &Ping) -> &'static str {
        "acme"
    }

    #[handles(named = "fast")]
    fn fast(_ping: &Ping) -> &'static str {
        "fast"
    }

    #[handles(constraint = Secret)]
    fn secret(_ping: &Ping) -> &'static str {
        "secret"
    }

    #[handles(constraint = OnlyGreedy)]
    fn greedy(_ping: &Ping, ctx: &HandleContext<'_>) -> &'static str {
        assert!(ctx.greedy());
        "greedy"
    }
}

#[test]
fn constrained_commands() {
    let ctx = Setup::new().handler::<Pinger>().build();
    // Without constraints the first binding that doesn't require one answers.
    assert_eq!(block_on(ctx.request::<&str>(&Ping)).unwrap(), "acme");
    let tenant = ctx.with_constraint(Tenant("acme"));
    assert_eq!(block_on(tenant.request::<&str>(&Ping)).unwrap(), "acme");
    let other = ctx.with_constraint(Tenant("other"));
    assert!(matches!(
        block_on(other.request::<&str>(&Ping)),
        Err(Error::NotHandled { .. })
    ));
    let fast = ctx.with_constraint(Named::new("fast"));
    assert_eq!(block_on(fast.request::<&str>(&Ping)).unwrap(), "fast");
    let secret = ctx.with_constraint(Secret);
    assert_eq!(block_on(secret.request::<&str>(&Ping)).unwrap(), "secret");
}

#[test]
fn required_and_implied_constraints() {
    let ctx = Setup::new().handler::<Pinger>().build();
    // Greedy: every binding without a required constraint, plus the implied one.
    let mut cb = miruken::Callback::handles(&Ping);
    assert!(block_on(ctx.handle(&mut cb, true)).is_handled());
    let answers: Vec<&str> = cb.results_of::<&str>().iter().map(|s| **s).collect();
    assert_eq!(answers, ["acme", "fast", "greedy"]);
}

#[test]
fn callback_and_binding_constraints() {
    let cb = miruken::Callback::builder(
        miruken::PolicyRef::of::<Handles>(),
        miruken::Key::of::<Ping>(),
    )
    .named("fast")
    .constraint(Tenant("acme"))
    .build();
    assert_eq!(cb.name_constraint(), Some("fast"));
    assert_eq!(cb.constraints().len(), 2);
    assert_eq!(
        cb.constraints()[1].downcast_ref::<Tenant>(),
        Some(&Tenant("acme"))
    );

    let binding = miruken::Binding::new(
        miruken::PolicyRef::of::<Handles>(),
        miruken::Key::of::<Ping>(),
        "ping",
        |_| Box::pin(async { Ok(miruken::Outcome::Unit) }),
    )
    .named("fast")
    .group("a")
    .group("b");
    assert_eq!(binding.groups(), ["a", "b"]);
    assert_eq!(
        binding.find_constraint::<Named>().map(Named::name),
        Some("fast")
    );
    assert_eq!(
        binding.find_constraint::<Group>().unwrap().groups().len(),
        2
    );
    assert_eq!(binding.constraints().len(), 2);
}
