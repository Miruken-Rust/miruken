//! Handler methods without `self`: `#[handles]`, `#[provides]` and policy methods may be
//! associated functions. The handler instance is not resolved for them.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use miruken::{block_on, handler, Setup};

struct Greet(&'static str);

struct Prefix(&'static str);

/// A handler with no state: every method is an associated function.
#[derive(Default)]
struct Greeter;

#[handler]
impl Greeter {
    #[handles]
    fn greet(cmd: &Greet, prefix: Arc<Prefix>) -> String {
        format!("{} {}", prefix.0, cmd.0)
    }

    #[provides(single)]
    fn prefix() -> Prefix {
        Prefix("Hello")
    }
}

#[test]
fn handles_and_provides_without_self() {
    block_on(async {
        let ctx = Setup::new().handler::<Greeter>().build();
        let reply: String = ctx.request(&Greet("World")).await.unwrap();
        assert_eq!(reply, "Hello World");
    })
}

struct Shout(&'static str);

#[derive(Default)]
struct AsyncGreeter;

#[handler]
impl AsyncGreeter {
    #[handles]
    async fn shout(cmd: &Shout) -> String {
        cmd.0.to_uppercase()
    }
}

#[test]
fn async_method_without_self() {
    block_on(async {
        let ctx = Setup::new().handler::<AsyncGreeter>().build();
        assert_eq!(ctx.request::<String>(&Shout("hey")).await.unwrap(), "HEY");
    })
}

static BUILT: AtomicUsize = AtomicUsize::new(0);

struct Stateless(&'static str);

struct Stateful(&'static str);

/// Counts how often the handler itself is constructed.
struct Counting {
    suffix: &'static str,
}

#[handler]
impl Counting {
    #[constructor]
    fn new() -> Self {
        BUILT.fetch_add(1, Ordering::SeqCst);
        Counting { suffix: "!" }
    }

    #[handles]
    fn stateless(cmd: &Stateless) -> String {
        cmd.0.to_string()
    }

    #[handles]
    fn stateful(&self, cmd: &Stateful) -> String {
        format!("{}{}", cmd.0, self.suffix)
    }
}

#[test]
fn handler_instance_is_only_built_for_methods_with_self() {
    block_on(async {
        let ctx = Setup::new().handler::<Counting>().build();

        assert_eq!(ctx.request::<String>(&Stateless("a")).await.unwrap(), "a");
        assert_eq!(BUILT.load(Ordering::SeqCst), 0, "no instance needed");

        assert_eq!(ctx.request::<String>(&Stateful("b")).await.unwrap(), "b!");
        assert_eq!(BUILT.load(Ordering::SeqCst), 1, "built for `&self` method");
    })
}

/// A handler type that cannot be constructed at all still works when it has no `self`.
struct NoConstructor;

#[handler(no_constructor)]
impl NoConstructor {
    #[handles]
    fn double(cmd: &Double) -> u32 {
        cmd.0 * 2
    }
}

struct Double(u32);

#[test]
fn handler_without_constructor_needs_no_self() {
    block_on(async {
        let ctx = Setup::new().handler::<NoConstructor>().build();
        assert_eq!(ctx.request::<u32>(&Double(21)).await.unwrap(), 42);
    })
}

struct Celsius(f64);

#[derive(Debug, PartialEq)]
struct Fahrenheit(f64);

struct Converter;

#[handler(no_constructor)]
impl Converter {
    #[maps]
    fn to_fahrenheit(celsius: &Celsius) -> Fahrenheit {
        Fahrenheit(celsius.0 * 9.0 / 5.0 + 32.0)
    }
}

#[test]
fn policy_method_without_self() {
    block_on(async {
        let ctx = Setup::new().handler::<Converter>().build();
        let out: Fahrenheit = ctx.map(&Celsius(100.0)).await.unwrap();
        assert_eq!(out, Fahrenheit(212.0));
    })
}
