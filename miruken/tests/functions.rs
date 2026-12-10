//! Role attributes on free functions: `#[handles]`, `#[provides]`, `#[maps]`, `#[validates]`
//! and `#[policy]` turn a function into a handler type of the same name.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use miruken::validates::Validation;
use miruken::{
    block_on, handler, handles, maps, provides, validates, Error, Filter, HandleContext, Next,
    Outcome, Setup,
};

struct Greet(&'static str);

struct Prefix(&'static str);

#[handles]
fn greet(cmd: &Greet, prefix: Arc<Prefix>) -> String {
    format!("{} {}", prefix.0, cmd.0)
}

#[provides(single)]
fn prefix() -> Prefix {
    Prefix("Hello")
}

#[test]
fn free_functions_handle_and_provide() {
    block_on(async {
        let ctx = Setup::new().handler::<greet>().handler::<prefix>().build();
        let reply: String = ctx.request(&Greet("World")).await.unwrap();
        assert_eq!(reply, "Hello World");
    })
}

#[test]
fn the_function_is_still_callable_through_its_type() {
    assert_eq!(
        greet::greet(&Greet("Rust"), Arc::new(Prefix("Hi"))),
        "Hi Rust"
    );
}

struct Shout(&'static str);

#[handles]
async fn shout(cmd: &Shout) -> String {
    cmd.0.to_uppercase()
}

#[test]
fn async_free_function() {
    block_on(async {
        let ctx = Setup::new().handler::<shout>().build();
        assert_eq!(ctx.request::<String>(&Shout("hey")).await.unwrap(), "HEY");
    })
}

static BUILT: AtomicUsize = AtomicUsize::new(0);

struct Token(usize);

#[provides(single)]
fn token() -> Token {
    Token(BUILT.fetch_add(1, Ordering::SeqCst) + 1)
}

#[test]
fn lifestyle_options_apply() {
    block_on(async {
        let ctx = Setup::new().handler::<token>().build();
        let a = ctx.require::<Token>().await.unwrap();
        let b = ctx.require::<Token>().await.unwrap();
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(a.0, 1);
    })
}

struct Celsius(f64);

#[derive(Debug, PartialEq)]
struct Fahrenheit(f64);

#[maps]
fn to_fahrenheit(celsius: &Celsius) -> Fahrenheit {
    Fahrenheit(celsius.0 * 9.0 / 5.0 + 32.0)
}

#[test]
fn maps_free_function() {
    block_on(async {
        let ctx = Setup::new().handler::<to_fahrenheit>().build();
        let out: Fahrenheit = ctx.map(&Celsius(100.0)).await.unwrap();
        assert_eq!(out, Fahrenheit(212.0));
    })
}

struct Signup {
    name: &'static str,
}

#[validates]
fn name_required(signup: &Signup, it: &Validation) {
    if signup.name.is_empty() {
        it.add_error("Name", "name is required");
    }
}

#[test]
fn validates_free_function() {
    block_on(async {
        let ctx = Setup::new().handler::<name_required>().build();
        let outcome = ctx.validate(&Signup { name: "" }).await.unwrap();
        assert_eq!(outcome.to_string(), "Name: name is required");
        assert!(ctx
            .validate(&Signup { name: "Ann" })
            .await
            .unwrap()
            .is_valid());
    })
}

static FILTERED: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct Tracing;

impl Filter for Tracing {
    fn order(&self) -> i32 {
        1
    }
    async fn next(&self, _ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        FILTERED.fetch_add(1, Ordering::SeqCst);
        next.pipe().await
    }
}

#[handler]
impl Tracing {}

struct Audited;

/// Doc comments and other attributes stay on the function.
#[handles]
#[filter(Tracing)]
fn audited(_cmd: &Audited) -> &'static str {
    "done"
}

#[test]
fn filters_and_docs_stack_on_free_functions() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<audited>()
            .handler::<Tracing>()
            .build();
        assert_eq!(ctx.request::<&str>(&Audited).await.unwrap(), "done");
        assert_eq!(FILTERED.load(Ordering::SeqCst), 1, "the filter ran once");
    })
}

#[cfg(feature = "discover")]
#[test]
fn discovery_finds_free_functions() {
    block_on(async {
        let ctx = Setup::new().discover().build();
        let reply: String = ctx.request(&Greet("discovered")).await.unwrap();
        assert_eq!(reply, "Hello discovered");
    })
}
