//! Task D2: building and sending callbacks, and reading their results. Ports
//! miruken-go `test/callback_test.go`.

use std::sync::{Arc, Mutex};

use miruken::{
    block_on, handler, Callback, Composer, HandleResult, Handler, Handles, Instance, Key, Outcome,
    PolicyRef, Provides, Setup,
};

// --- #Result (Go's CallbackBase.AddResult / Result) ----------------------------

#[test]
fn result_single() {
    let mut cb = Callback::provides(Key::of::<&str>());
    cb.respond(Instance::new("Hello"));
    cb.respond(Instance::new("Goodbye"));
    assert_eq!(cb.result_count(), 2);
    assert_eq!(cb.result::<&str>().as_deref(), Some(&"Hello"));
}

#[test]
fn result_multiple() {
    let mut cb = Callback::provides(Key::of::<&str>()).many();
    cb.respond(Instance::new("Hello"));
    cb.respond(Instance::new("Goodbye"));
    assert_eq!(cb.result_count(), 2);
    let all: Vec<&str> = cb.results_of::<&str>().iter().map(|s| **s).collect();
    assert_eq!(all, ["Hello", "Goodbye"]);
}

#[test]
fn result_of_another_type_is_none() {
    let mut cb = Callback::provides(Key::of::<&str>());
    cb.respond(Instance::new(42_i32));
    cb.respond(Instance::new("Hello"));
    assert!(cb.result::<&str>().is_none());
    assert_eq!(*cb.result::<i32>().unwrap(), 42);
    assert_eq!(cb.results_of::<&str>().len(), 1);
}

#[test]
fn no_result() {
    let cb = Callback::provides(Key::of::<&str>());
    assert_eq!(cb.result_count(), 0);
    assert!(cb.result::<&str>().is_none());
    assert!(cb.results_of::<&str>().is_empty());
}

// --- Async #Result -------------------------------------------------------------
//
// Go's results can be promises that `Result` awaits. Rust handlers are `async fn`s
// awaited during dispatch, so a callback only ever holds finished values: these
// cases check that results from async handlers arrive, in order.

#[derive(Default)]
struct Greetings;

#[handler]
impl Greetings {
    #[provides]
    async fn hello() -> &'static str {
        futures::future::ready(()).await;
        "Hello"
    }
}

#[derive(Default)]
struct Farewells;

#[handler]
impl Farewells {
    #[provides]
    async fn goodbye() -> &'static str {
        "Goodbye"
    }
}

#[test]
fn async_result_single() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<Greetings>()
            .handler::<Farewells>()
            .build();
        let mut cb = Callback::builder(PolicyRef::of::<Provides>(), Key::of::<&str>()).build();
        let result = ctx.handle(&mut cb, false).await;
        assert!(result.is_handled());
        assert_eq!(cb.result_count(), 1);
        assert_eq!(cb.result::<&str>().as_deref(), Some(&"Hello"));
    })
}

#[test]
fn async_result_multiple() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<Greetings>()
            .handler::<Farewells>()
            .build();
        let mut cb = Callback::builder(PolicyRef::of::<Provides>(), Key::of::<&str>())
            .many()
            .build();
        let result = ctx.handle(&mut cb, true).await;
        assert!(result.is_handled());
        let all: Vec<&str> = cb.results_of::<&str>().iter().map(|s| **s).collect();
        assert_eq!(all, ["Hello", "Goodbye"]);
    })
}

// --- #ReceiveResult --------------------------------------------------------------

#[test]
fn receive_value() {
    let mut cb = Callback::provides(Key::of::<i32>());
    assert!(cb.receive(Outcome::Value(Instance::new(1_i32))));
    assert_eq!(*cb.result::<i32>().unwrap(), 1);
}

#[test]
fn receive_many_keeps_first_unless_many() {
    let values = || Outcome::Many(vec![Instance::new(1_i32), Instance::new(2_i32)]);

    let mut single = Callback::provides(Key::of::<i32>());
    assert!(single.receive(values()));
    assert_eq!(single.result_count(), 1);

    let mut many = Callback::provides(Key::of::<i32>()).many();
    assert!(many.receive(values()));
    assert_eq!(many.result_count(), 2);
}

#[test]
fn receive_unit_counts_only_for_commands() {
    struct Cmd;
    let mut command = Callback::handles(&Cmd);
    assert!(command.receive(Outcome::Unit));
    assert_eq!(command.result_count(), 0);

    let mut provides = Callback::provides(Key::of::<i32>());
    assert!(!provides.receive(Outcome::Unit));
}

#[test]
fn receive_stop_and_not_handled() {
    let mut cb = Callback::provides(Key::of::<i32>());
    assert!(!cb.receive(Outcome::NotHandled));
    assert!(
        cb.receive(Outcome::Stop(Box::new(Outcome::Value(Instance::new(
            3_i32
        )))))
    );
    assert_eq!(*cb.result::<i32>().unwrap(), 3);
}

#[test]
fn receive_empty_many_is_not_handled() {
    let mut cb = Callback::provides(Key::of::<i32>()).many();
    assert!(!cb.receive(Outcome::Many(Vec::new())));
}

// --- the builder ----------------------------------------------------------------

struct Add(i32, i32);

#[derive(Default)]
struct Calculator;

#[handler]
impl Calculator {
    #[handles]
    fn add(add: &Add) -> i32 {
        add.0 + add.1
    }

    #[provides(named = "answer")]
    fn answer() -> i32 {
        42
    }

    #[provides]
    fn zero() -> i32 {
        0
    }
}

#[test]
fn builder_sends_a_command() {
    block_on(async {
        let ctx = Setup::new().handler::<Calculator>().build();
        let add = Add(2, 3);
        let mut cb = Callback::builder(PolicyRef::of::<Handles>(), Key::of::<Add>())
            .input(&add)
            .build();
        assert_eq!(cb.key(), &Key::of::<Add>());
        assert!(cb.input::<Add>().is_some());
        assert!(ctx.handle(&mut cb, false).await.is_handled());
        assert_eq!(*cb.result::<i32>().unwrap(), 5);
    })
}

#[test]
fn builder_with_erased_input() {
    block_on(async {
        let ctx = Setup::new().handler::<Calculator>().build();
        let add = Add(4, 4);
        let erased: &(dyn std::any::Any + Send + Sync) = &add;
        let mut cb = Callback::builder(PolicyRef::of::<Handles>(), Key::of::<Add>())
            .input_any(erased)
            .build();
        assert!(ctx.handle(&mut cb, false).await.is_handled());
        assert_eq!(*cb.result::<i32>().unwrap(), 8);
    })
}

#[test]
fn builder_named_and_many() {
    block_on(async {
        let ctx = Setup::new().handler::<Calculator>().build();
        let mut cb = Callback::builder(PolicyRef::of::<Provides>(), Key::of::<i32>())
            .named("answer")
            .many()
            .build();
        assert!(cb.is_many());
        assert_eq!(cb.name_constraint(), Some("answer"));
        assert!(ctx.handle(&mut cb, true).await.is_handled());
        let all: Vec<i32> = cb.results_of::<i32>().iter().map(|i| **i).collect();
        assert_eq!(all, [42]);
    })
}

#[test]
fn builder_attaches_and_groups() {
    let state = String::from("state");
    let cb = Callback::builder(PolicyRef::of::<Provides>(), Key::of::<i32>())
        .group("a")
        .group("b")
        .attach(&state)
        .build();
    assert_eq!(cb.groups(), ["a", "b"]);
    assert_eq!(cb.attachment::<String>(), Some(&state));
}

#[test]
fn not_handled_is_a_result_not_an_error() {
    block_on(async {
        let ctx = Setup::new().build();
        let mut cb = Callback::builder(PolicyRef::of::<Provides>(), Key::of::<i32>()).build();
        let result = ctx.handle(&mut cb, false).await;
        assert!(!result.is_handled());
        assert!(result.error().is_none());
        assert_eq!(cb.result_count(), 0);
    })
}

// --- hand-written handlers -------------------------------------------------------

/// Answers every `i32` request twice, with `respond`.
struct Twice;

impl Handler for Twice {
    async fn handle(
        &self,
        cb: &mut Callback<'_>,
        _greedy: bool,
        _composer: &Composer,
    ) -> HandleResult {
        if cb.policy().is::<Provides>() && cb.key() == &Key::of::<i32>() {
            cb.respond(Instance::new(1_i32));
            cb.respond(Instance::new(2_i32));
            return HandleResult::HANDLED;
        }
        HandleResult::NOT_HANDLED
    }
}

#[test]
fn hand_written_handler_responds() {
    block_on(async {
        let ctx = Setup::new().raw(Twice).build();
        let mut cb = Callback::builder(PolicyRef::of::<Provides>(), Key::of::<i32>()).build();
        assert!(ctx.handle(&mut cb, false).await.is_handled());
        let all: Vec<Arc<i32>> = cb.results_of::<i32>();
        assert_eq!(all.iter().map(|i| **i).collect::<Vec<_>>(), [1, 2]);
    })
}

// --- greedy calls ------------------------------------------------------------------

struct Collect;

/// Answers with its number, and notes how many results it found first.
struct Numbered(i32, Arc<Mutex<Vec<usize>>>);

impl Handler for Numbered {
    async fn handle(&self, cb: &mut Callback<'_>, _greedy: bool, _c: &Composer) -> HandleResult {
        if cb.input::<Collect>().is_none() {
            return HandleResult::NOT_HANDLED;
        }
        self.1.lock().unwrap().push(cb.result_count());
        cb.respond(Instance::new(self.0));
        HandleResult::HANDLED
    }
}

/// Two methods on an inferred type.
#[derive(Default)]
struct Inferred;

#[handler]
impl Inferred {
    #[handles]
    fn first(_: &Collect) -> i32 {
        20
    }

    #[handles]
    async fn second(_: &Collect) -> i32 {
        21
    }
}

struct Instanced(i32);

#[handler(no_constructor)]
impl Instanced {
    #[handles]
    fn collect(&self, _: &Collect) -> i32 {
        self.0
    }
}

/// Layers, then contexts (nearest first), then at the root the registered handlers
/// (instances and raw handlers before types) and those added to it.
#[test]
fn greedy_results_keep_the_dispatch_order() {
    block_on(async {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let root = Setup::new()
            .raw(Numbered(10, seen.clone()))
            .handler::<Inferred>()
            .instance(Instanced(30))
            .raw(Numbered(40, seen.clone()))
            .build();
        root.add_handler(Instanced(3));
        let child = root.child();
        child.add_handler(Instanced(2));
        let composer = child.with_handler(Instanced(1));

        let all: Vec<i32> = composer.request_all(&Collect).await.unwrap();
        assert_eq!(all, [1, 2, 10, 30, 40, 20, 21, 3]);
        // The last one didn't find the results of those before it.
        assert_eq!(*seen.lock().unwrap(), [0, 0]);
    })
}
