//! Handler methods without `self`: `#[handles]`, `#[provides]` and policy methods may be
//! associated functions. They behave exactly like a method with an unused `&self`.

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

/// Counts how often the handler itself is constructed (the default lifestyle is transient).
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
fn omitting_self_does_not_change_how_the_handler_is_built() {
    block_on(async {
        let ctx = Setup::new().handler::<Counting>().build();

        assert_eq!(ctx.request::<String>(&Stateless("a")).await.unwrap(), "a");
        assert_eq!(
            BUILT.load(Ordering::SeqCst),
            1,
            "built, as with an unused `&self`"
        );

        assert_eq!(ctx.request::<String>(&Stateful("b")).await.unwrap(), "b!");
        assert_eq!(BUILT.load(Ordering::SeqCst), 2, "transient: built per call");
    })
}

static SINGLES: AtomicUsize = AtomicUsize::new(0);

struct Ping;

/// A `single` handler is built once, however many methods without `self` run.
struct Shared;

#[handler(single)]
impl Shared {
    #[constructor]
    fn new() -> Self {
        SINGLES.fetch_add(1, Ordering::SeqCst);
        Shared
    }

    #[handles]
    fn ping(_ping: &Ping) -> u32 {
        7
    }
}

#[test]
fn single_lifestyle_applies_to_methods_without_self() {
    block_on(async {
        let ctx = Setup::new().handler::<Shared>().build();
        for _ in 0..3 {
            assert_eq!(ctx.request::<u32>(&Ping).await.unwrap(), 7);
        }
        assert_eq!(SINGLES.load(Ordering::SeqCst), 1);
    })
}

struct Celsius(f64);

#[derive(Debug, PartialEq)]
struct Fahrenheit(f64);

#[derive(Default)]
struct Converter;

#[handler]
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

#[derive(Debug, PartialEq)]
struct Ticket(u32);

#[derive(Default)]
struct TicketFactory;

#[handler]
impl TicketFactory {
    #[creates]
    fn ticket() -> Ticket {
        Ticket(42)
    }
}

#[test]
fn creates_without_self() {
    block_on(async {
        let ctx = Setup::new().handler::<TicketFactory>().build();
        assert_eq!(*ctx.create::<Ticket>().await.unwrap(), Ticket(42));
    })
}
