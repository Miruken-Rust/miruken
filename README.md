# miruken-rs

A Rust port of the core of [miruken-go](https://github.com/miruken-go/miruken). It provides callback-driven
handlers, dependency injection, filter pipelines, lifestyles and contexts, custom policies, effects,
batching and validation.

Go miruken discovers handlers by reflecting over method signatures. A method's first parameter is a policy
spec, such as `*handles.It` or `*struct{ provides.It; provides.Single }`, and its options come from struct
tags. Rust has no runtime reflection, so the port expresses the same information as **attributes**. A
proc-macro, `#[handler]`, turns them into handler descriptors at compile time. Many mistakes that Go
reports at runtime are compile errors here.

```rust
use std::sync::Arc;
use miruken::{block_on, handler, Setup};

struct Greet(String);
struct Prefix(&'static str);

#[derive(Default)]
struct Greeter;

#[handler]
impl Greeter {
    #[handles]
    async fn greet(&self, cmd: &Greet, prefix: Arc<Prefix>) -> String {
        format!("{} {}", prefix.0, cmd.0)
    }
}

#[derive(Default)]
struct Config;

#[handler]
impl Config {
    #[provides(single)]
    fn prefix(&self) -> Prefix {
        Prefix("Hello")
    }
}

let ctx = Setup::new().handler::<Greeter>().handler::<Config>().build();
let reply: String = block_on(ctx.request(&Greet("World".into()))).unwrap();
assert_eq!(reply, "Hello World");
```

## Status

| Area | State |
|---|---|
| Handles / provides, dependency injection, constructors, `#[init]` | Done |
| Filters (handler, method, global; ordering, `required`, `skip_filters`) | Done |
| Async (runtime-agnostic, `async fn` everywhere) | Done |
| Lifestyles: transient, `single`, `scoped`; child contexts | Done |
| Open providers (`#[provides(any)]`) | Done |
| Custom policies; built-in `Maps` and `Creates` | Done |
| Effects and cascades | Done |
| Batching | Done |
| Validation (`validates`) | Done |
| Link-time discovery (Go's `go:generate miruken`) | Done (`discover` feature) |
| `api`: messaging, stash, scheduling, routing | Done |
| `api/json` + `api/json/stdjson`: serde_json mapping, polymorphism, Go-compatible surrogates | Done (`json` feature) |
| `api`: mime parts, multipart | Not started (belongs with `http`) |
| Outer packages: `api/http`, `security`, `config`, `logs` | Not started |

There are 134 integration tests and 6 doctests. Clippy (`--all-targets`) and rustdoc report no warnings.

## Layout

```
miruken-rs/
├── Cargo.toml              workspace (resolver 2, edition 2021)
├── miruken/                the library
│   ├── src/
│   │   ├── lib.rs          crate docs, re-exports, __private helpers for generated code
│   │   ├── key.rs          Key: Type(TypeId) | Name(str) | Pair(source, target) | Any
│   │   ├── instance.rs     Instance: type-erased Arc<T> (T may be a trait object)
│   │   ├── callback.rs     Callback, Outcome (binding result)
│   │   ├── policy.rs       Policy trait, Variance, Handles/Provides/Maps/Creates
│   │   ├── binding.rs      Binding, Invocation, HandlerDescriptor, dispatch/invoke
│   │   ├── composer.rs     Composer (all async operations), PolicyCall
│   │   ├── dependency.rs   Dependency, DepSpec, Resolver, Lazy
│   │   ├── filter.rs       Filter, Next, HandleContext, FilterSpec
│   │   ├── context.rs      Context (scopes, child contexts, stored values)
│   │   ├── setup.rs        Setup builder, Registry
│   │   ├── effect.rs       Effect, Effects<T>, Cascade
│   │   ├── batch.rs        Composer::batch, Batcher, Deferred/Fulfill
│   │   ├── validates.rs    Validates policy, Validation, Outcome, filter
│   │   ├── api/            messaging (Go's api package)
│   │   │   ├── mod.rs      Message, post/send/publish, Feature, Panicked
│   │   │   ├── stash.rs    per-call stash
│   │   │   ├── schedule.rs Concurrent/SequentialBatch, Published, Scheduler
│   │   │   ├── route.rs    Routed, route_to, Routes filter, pass-through, batch router
│   │   │   └── json.rs     Json, TypeRegistry, Feature, surrogates (json feature)
│   │   ├── error.rs        Error, HandleResult
│   │   └── rt.rs           BoxFuture, block_on, SingleCell (async once-lock)
│   └── tests/              one file per feature area (see "Tests")
└── miruken-macros/         the #[handler] proc-macro (syn 2 / quote)
```

Dependencies: `miruken-macros`; `inventory` (optional, default `discover` feature); `serde` and
`serde_json` with `preserve_order` (optional, default `json` feature). There is no async runtime dependency.

```bash
cargo test
cargo test --no-default-features
cargo clippy --all-targets
cargo doc --no-deps -p miruken
```

---

## Guide

### Handlers and policies

`#[handler]` goes on an **inherent** `impl` block, not a trait impl, and the type can't be generic. The
annotated methods become bindings.

| Attribute | Go equivalent | Method shape |
|---|---|---|
| `#[handles]` | `_ *handles.It, cmd Cmd` | first parameter `&Msg` (or `&dyn Any` to handle everything) |
| `#[provides]` | `_ *provides.It` | returns the provided value; key = return type |
| `#[maps]`, `#[maps(key = "fmt")]` | `_ *maps.It` / `maps.Format` | `&Src` → target value |
| `#[creates]` | `_ *creates.It` | returns a new instance |
| `#[validates(group = "..")]` | `it *validates.It, src *Src` | `&Src`, optional `it: &Validation` |
| `#[policy(P, key = "..", group = "..")]` | a custom `miruken.Policy` | depends on `P`'s variance |
| `#[constructor(single \| scoped)]` | `Constructor(...)` | associated fn returning `Self` (or `Result`/`Option`) |
| `#[init]` | `Init(...)` | `&mut self`, runs after construction |
| `#[filter(F, required, order = N)]`, `#[filter(instance = expr, ..)]`, `#[skip_filters]` | filter specs in the spec struct | on handles/provides/policy methods |

Options on the impl block are `#[handler(single | scoped, no_constructor, implements(dyn Trait, ..), filter(F, ..))]`.

- If there is no `#[constructor]`, the handler is built with `Default`. `no_constructor` means the handler
  can only be registered as an instance.
- `implements(dyn Logging)` makes the handler resolvable as `Arc<dyn Logging>`. This stands in for Go's
  implicit interface matching.

**Return types** are recognized from how they are written, so spell wrappers out:
an alias such as `type Response = Result<..>` is treated as a plain value. They nest freely. Examples are `Result<Option<Effects<Arc<T>>>, E>` and the following:

| Return | Meaning |
|---|---|
| `()` | handled (commands) |
| `T`, `Arc<T>` | a value (`#[provides]` keys by `T`) |
| `Vec<Arc<T>>`, `Vec<T>` | many values (`#[provides]`) |
| `Option<_>` | `None` = **not handled**, so dispatch moves on to the next candidate |
| `Result<_, E>` | `Err` fails the callback (converted with `Error::failed`) |
| `HandleResult` | explicit control (handled / not handled / failed-and-stop) |
| `Effects<_>` | a result plus effects to apply after success |

**Sending:**

```rust
ctx.command(&cmd).await?;              // first handler
ctx.command_all(&cmd).await?;          // every handler (greedy)
let r: R = ctx.request(&req).await?;   // first response
let foo = ctx.resolve::<Foo>().await?; // Option<Arc<Foo>>
let foo = ctx.require::<Foo>().await?; // Arc<Foo> or NotHandled
let all = ctx.resolve_all::<Foo>().await?;
ctx.resolve_key::<Foo>("Foo").await?;  // #[provides(key = "Foo")]
ctx.resolve_named::<String>("primary").await?; // #[provides(named = "primary")]
```

### Dependency injection

Any parameter after the input is injected. Its type decides how it is resolved:

| Parameter | Meaning | Go |
|---|---|---|
| `Arc<T>` | required (missing means the binding doesn't match) | `foo *Foo` |
| `Option<Arc<T>>` | optional | `*struct{ args.Optional }` |
| `Vec<Arc<T>>` | every provider | `foos []*Foo` |
| `#[strict] Vec<Arc<T>>` | a provider of the whole `Vec` | `*struct{ args.Strict }` |
| `Lazy<T>` | resolved when you call `.get().await` | `*promise.Promise[*Foo]` |
| `Composer` | for nested calls | `composer miruken.Handler` |
| `Context` | the current context (e.g. to create a child) | context injection |
| `&T` | the callback's attachment (e.g. `&Validation`) | the `*It` callback parameter |

Parameter attributes are `#[key("..")]`, `#[named("..")]`, `#[strict]`, `#[resolver(R)]` and `#[meta(expr)]`.
A `Resolver<T>` is a custom per-parameter resolver. One resolver instance exists per binding, so it may
cache, and it can read `#[meta]` values. This is the equivalent of Go's tag-driven `DependencyResolver`.

`T` may be a trait object: `Arc<dyn Logging>`.

An unresolvable dependency is a *soft* error, as with Go's `UnresolvedArgError`: that binding doesn't match
and dispatch tries the next one. Dependency **cycles** are detected through a resolution stack carried by
the `Composer`. That stack travels across `.await` points and uses no thread-locals.

### Filters

```rust
impl Filter for LogFilter {
    fn order(&self) -> i32 { 1 }  // lower = outermost
    fn next<'a>(&'a self, ctx: &'a HandleContext<'a>, next: Next<'a>)
        -> BoxFuture<'a, Result<Outcome, Error>> {
        Box::pin(async move { /* before */ let out = next.pipe().await; /* after */ out })
    }
}
```

- Filters are resolved through the composer, so they can have constructor dependencies. You can also pass a
  configured instance: `FilterSpec::instance(..)`, or `#[filter(instance = Routes::scheme("trash"))]` on a
  method. A filter whose `Filter::required()` returns true is required when used as an instance.
- They can be declared on a method (`#[filter(F)]`), on a handler (`#[handler(filter(F))]`), or globally
  (`Setup::filter::<F>()`).
- `order = N` overrides `Filter::order`.
- `#[skip_filters]` drops every filter that isn't `required`.
- `next.abort()` treats the call as not handled.
- Filters apply to every policy except `Provides`.

### Async

The core is async and doesn't depend on any particular runtime. Any handler, provider, constructor or
`#[init]` can be an `async fn`; plain `fn`s still work.

- **Using the results:** every `Composer` operation returns a `Send` future. Await it from tokio,
  async-std, smol and so on, or call `miruken::block_on` from synchronous code.
- **Extension points:** `Filter`, `Dependency`, `Resolver`, `Effect`, `Batcher` and raw `Handler` impls
  return `BoxFuture`.
- **Messages:** they must be `Send + Sync`, because handlers can hold them across `.await`.
- **Singles under concurrency:** a `single` is built once even when requested concurrently. Other callers
  wait asynchronously. If construction is cancelled or fails, the next caller retries.

### Lifestyles and contexts

```rust
#[handler(scoped)] impl UnitOfWork {}              // one per context

let root = Setup::new()...build();                 // the root Context is a scope too
let request = root.child();                        // e.g. per HTTP request
request.store(RequestId(7));                       // visible to this context and its descendants
let log = request.require::<RequestLog>().await?;  // scoped, built from per-request data
request.end();                                     // or drop it: releases scoped instances and stored values
```

- Lifestyles are transient (the default), `scoped` (one per `Context`), and `single` (one per application).
  `single` and `scoped` together is a compile error.
- **Captive dependencies are rejected.** A `single` that depends on a scoped instance or a stored value,
  even indirectly through a transient, fails with `Error::Invalid` naming both types.
- Ending a context ends its descendants, and later calls on them fail. A child created from an ended
  context starts ended.

### Open providers

```rust
#[provides(any)]                              // offered every key
fn settings(&self, key: &Key) -> Option<Instance> {
    if key.is::<DbSettings>() { return Some(Instance::new(self.db())); }
    None
}
```

- An open provider can return `Instance` or `Vec<Instance>`, optionally wrapped in `Option` or `Result`.
- `single` and `scoped` cache one instance **per requested key**, which is Go's `singleCovar` behaviour.
- If the returned instance has a different type from the one requested, the call fails with
  `Error::Invalid` naming the method and both types.
- Open providers never answer for their own handler type, and they are skipped while they are being
  constructed. A dependency loop that only appears because an open provider was being *tried* counts as
  "not handled". A genuine cycle is still reported.

### Custom policies, `Maps`, `Creates`

```rust
struct Validates;
impl Policy for Validates { const VARIANCE: Variance = Variance::Contravariant; }

#[policy(Validates)]
fn check(&self, order: &Order) -> Result<(), String> { ... }

ctx.policy::<Validates>().command_all(&order).await?;
```

| Variance | Matched by | Method shape | `PolicyCall` methods |
|---|---|---|---|
| Contravariant | input type | `&Msg` first | `command`, `command_all`, `request` |
| Covariant | output type | no input, returns a value | `resolve`, `resolve_all` |
| Bivariant | (input, output) pair | input and return value | `request`, `request_to` |

- A method whose shape doesn't fit its policy's variance is a **compile-time** error. The error comes from
  a const assertion and points at `#[handler]`.
- A call that doesn't fit the policy, such as `command` on `Maps`, fails at runtime with `Error::Invalid`.
- Built-in policies:
  - `Maps`: `ctx.map::<Dto>(&entity)`, `ctx.map_to::<String>(&entity, "application/json")`.
  - `Creates`: `ctx.create::<Foo>()`, which always builds a fresh instance and isn't used for injection.
- Policies are isolated from each other: the same type can have `#[handles]` and `#[validates]` methods
  without interference.

### Effects and cascades

```rust
#[handles]
fn reserve(&self, cmd: &ReserveSeats) -> Effects<Reservation> {
    Effects::new(reservation)
        .commands(seats)              // cascade to the first handler (Go's cascade.Post)
        .publish(ReservationMade{..}) // cascade to every handler (Go's cascade.Publish)
        .effect(SendEmail { .. })     // any custom Effect
}
```

- Effects run in order, inside any filters, after the method returns a *handled* result. They're skipped
  for `None`, errors and not-handled results.
- An `Effect` receives the same `HandleContext` filters see, so it can resolve services.
- A failing effect fails the callback. A cascaded command that nothing handles is a **hard** error, so the
  original handler doesn't look unmatched.

### Batching

```rust
// handler
match composer.batcher::<EmailBatcher>() {
    Some(batch) => batch.confirm(msg),   // returns a Deferred, settled at completion
    None => Deferred::ready(msg.into()),
}

// caller
let pending = ctx.batch(|batch| async move {
    batch.request::<Deferred<String>>(&ConfirmSend("hi")).await
}).await??;
let confirmation = pending.await?;
```

- `composer.batcher::<B>()` returns the single `B` for the current batch, created on first use. It returns
  `None` outside a batch or once the batch has completed.
- `Batcher::complete` runs outside the batch when the closure ends. Every batcher completes even if one
  fails, and the batch then returns the first error.
- `no_batch()` bypasses the batch.
- **Deadlock guard:** awaiting a batched `Deferred` inside its own batch closure would wait forever. It
  fails with an error instead.
- `Deferred` implements `IntoFuture` rather than `Future`, so returning one from an async block doesn't
  trip clippy's deny-by-default `async_yields_async` lint.

### Validation

```rust
#[validates]
fn must_have_name(&self, player: &Player, it: &Validation) {
    if player.first_name.is_empty() { it.add_error("FirstName", "\"First Name\" is required"); }
}

#[validates(group = "Recreational")]
fn ten_or_under(&self, player: &Player, it: &Validation) { ... }

let outcome = ctx.validate(&player).await?;                          // groupless validators only
let outcome = ctx.validate_groups(&player, ["Recreational"]).await?; // "*" = all groups
Setup::new()....filter_spec(validates::filter()).build();            // or filter_output()
```

- `validates::Outcome` keeps errors by path, such as `Company.Name`, `Players[0]` or `Players.0`. Its
  display format matches Go: `Company: (Name: ...); Name: ...`. When a field has both its own messages
  and nested errors, its own messages print first.
- A malformed path with an empty indexer, such as `Players[]`, panics, as in Go. Paths are written by
  validators, so this is a programming error.
- The filter validates each command's input before the handler runs, and with `filter_output()` the result
  as well. If validation fails, the request fails with `Error::Validation(outcome)`.

### The `api` package: messaging, stash, scheduling, routing

```rust
let ctx = Setup::new().install(api::Feature).handler::<Quotes>().build();

let quote: Quote = api::send(&ctx, &GetQuote("MSFT")).await?;  // Go's api.Send
api::post(&ctx, &Launch { .. }).await?;                         // api.Post
api::publish(&ctx, &MissileTracked { .. }).await?;              // api.Publish (nobody listening is fine)

// Untyped messages and batches (Go's []any + either results)
let responses = api::concurrent(&ctx, [Message::new(GetQuote("A")), Message::new(GetQuote("B"))]).await?;
let responses = api::sequential(&ctx, requests).await?;         // stops after the first failure
// each response: Result<Instance, Error>; responses[0]?.get::<Quote>()
```

- `post`, `send` and `publish` give each call a fresh **stash** and turn handler panics into errors such as
  `send: panic: launch misfire`. `Setup::install(api::Feature)` registers the scheduler and the
  pass-through router; `Feature` is a small trait for reusable setup bundles.
- **Stash:** `api::stash_put/get/get_or_put/get_or_put_with/hide/drop`. Values stashed during a call, for
  example by a filter, are visible to that call's handlers and are **injected as dependencies**. Lookups
  fall back to enclosing stashes and then to the `Context`, which acts as the root stash.
- **Scheduling:** `ConcurrentBatch`, `SequentialBatch` and `Published` messages are run by the
  `Scheduler`. Concurrent requests are interleaved on the current task, so no executor is needed.
- **Routing:** `api::route_to(msg, "trash")` wraps a message in a `Routed`. Handlers declare their schemes
  with the always-required `Routes` filter. `"pass-through"` sends the message back into the same handler
  graph. Sending a `Routed` answers with a `Deferred<Instance>`; use `api::send_routed` and then await it.
- **Routing inside a batch:** routed messages are grouped per route and sent as one `ConcurrentBatch` each
  when the batch completes. Each `Deferred` then settles with its own response or error. A route that gives
  no per-message responses settles them with `missing batch response`.
- `HandleContext::greedy` tells filters whether the message is being published.

### JSON (`api::json`, `json` feature)

```rust
let ctx = Setup::new()
    .install(json::Feature::new().register::<TeamData>("test.TeamData"))  // also installs api::Feature
    .build();

json::to_string(&ctx, &team).await?;                       // {"Id":9,"Name":"Breakaway",...}
Json::new(&ctx).polymorphic().to_string(&team).await?;     // {"@type":"test.TeamData","Id":9,...}
Json::new(&ctx).indent("  ").prefix("..").camel_case().to_vec(&team).await?;
Json::new(&ctx).to_writer(&team, &mut out).await?;         // trailing newline, like json.Encoder

let team: TeamData = Json::new(&ctx).polymorphic().decode_slice(bytes).await?;
let late: Instance = Json::new(&ctx).decode_slice_any(bytes).await?;  // type from "@type" (Go's api.Late)
```

- This is a port of Go's `api/json` and `api/json/stdjson` on serde. Types derive `Serialize`/`Deserialize`;
  use serde attributes such as `rename_all = "PascalCase"` for Go-style field names.
- **Miruken stays in the loop:**
  - a `#[maps(key = "application/json")]` method for a type overrides its serialization;
  - `#[maps(key = "type:info")]` methods, or ones for a custom format chosen with `type_info_format`,
    return `TypeFieldInfo` to override type ids (for example .NET-style `$type`).
- **Polymorphism:**
  - objects get `"@type"` first;
  - arrays become `{"@type": "[]id", "@values": [..]}`;
  - primitives stay plain;
  - decoding accepts `@type`/`$type` and `@values`/`$values`, and rejects unknown type ids.
- **The type registry** comes from `json::Feature`. `register::<T>(id)` also registers `Vec<T>` as
  `"[]id"`. Go's primitive ids (`int`, `int8`, `float64`, `string`, `[]string`, `interface {}`, ..) are
  built in.
- **Go wire format for the api types**, so Rust and Go services can exchange messages:
  - `Message` ↔ `{"payload": ..}`;
  - `ConcurrentBatch` ↔ `json.Concurrent`, `SequentialBatch` ↔ `json.Sequential`,
    `Published` ↔ `api.Published`;
  - `ScheduledResult` ↔ `stdjson.ScheduledResult`, as `[{"left": bool, "value": ..}]`;
  - errors ↔ `json.Error {"Message"}`, validation outcomes ↔ `json.Outcome
    [{"PropertyName","Errors","Nested"}]`. Decoded errors come back as `Error::Validation` or a failed
    `JsonError`.

### Hand-written handlers and discovery

- `impl Handler for X` gives you full control over dispatch, like Go's `Handle(callback, greedy, composer)`.
  Register it with `Setup::raw(X)`.
- With the default `discover` feature, `Setup::new().discover()` registers every `#[handler]` type linked
  into the binary. It uses `inventory` and replaces Go's `go:generate miruken`.

---

## Differences from miruken-go

| Go | Rust port | Why |
|---|---|---|
| Reflection over method signatures and struct tags | `#[handler]` attributes, checked at compile time | Rust has no runtime reflection |
| Implicit interface satisfaction | Declare it: `implements(dyn Trait)` | Rust can't test trait impls at runtime |
| `OpenValidator` finding `ValidateMe` at runtime | A one-line validator per self-validating type | same |
| Multiple return values `(T, *cascade.Messages)` | `Effects<T>` wrapper | tuples are already ordinary results |
| `promise.Promise[T]` | `async fn` / `Future`; `Deferred<T>` for batching | native async |
| `Batch` returns batcher completion results | `batch` returns the closure's value | simpler, typed |
| Batch tags | not ported | |
| Batchers as handlers | batchers are plain types fetched with `batcher::<B>()` | |
| `Cascade.WithHandler`, `effect.Async`, `effect.Group` | not ported | effects already run in order and are awaited |
| `SetValidationOutcome` on the source | outcome returned (or carried in `Error::Validation`) | sources are shared references |
| govalidator / play-validator adapters | not ported | `validator`/`garde` crates weren't available offline |
| Rooted scopes; adding handlers to a child context | not ported; child contexts can only store values | |
| Constraints in general | `named` (callback-required) and `group` (binding-required) | covers the tested uses |
| `api.Send` returns a value *or* a promise | `api::send` is async; routed sends return `Deferred<Instance>` | Rust has no transparent promises |
| `either.Monad[error, any]` results | `Result<Instance, Error>` (`api::Response`) | native `Result` |
| Stash added as a front handler (`AddHandlers`) | stash chain carried on the `Composer`; the `Context` is the root stash | no composite handlers in the port |
| `BatchAsync` results include `RouteReply` lists | batch returns the closure's value | |
| `maps.Out[[]byte](h, v, api.ToJson)` / `BuildUp(h, Options)` | `json::to_vec(&h, &v)` / `Json::new(&h).polymorphic()...` | typed serde API; options per call |
| Type ids from Go reflection (`test.TeamData`) | registered ids (`json::Feature::register`), else `std::any::type_name` | no runtime reflection |
| `stdjson.CamelCase` (conjson transformers) | `Json::camel_case()` (also converts `snake_case` keys) | |
| nil slices encode as `null` | empty `Vec`s encode as `[]` | |
| decoding `[]any` into typed elements | not supported (decode an array untyped as `serde_json::Value`) | |
| mime parts, multipart, `Scheduler.New` | not ported | belong with `http` |

## Known limitations

- Two concurrent tasks each building a `single` that depends on the other can deadlock. Cycle detection
  only covers one resolution chain. The sync version had the same problem with threads.
- A scoped instance that holds its own `Context` creates a reference cycle. Call `end()` to break it.
- `Lazy<T>` is detached from the resolution chain, so the singles-can't-capture-scoped check doesn't apply
  to it.
- Transient open providers registered by type may be constructed just to answer "not mine". Register them
  as instances or as `single`.
- Open providers and custom-policy values are type-checked at runtime, not at compile time.
- Not tested under tokio, because it wasn't available offline. The core only requires `Send` futures and
  was tested with `block_on`, real threads and manual polling.

## Tests

| File | Covers |
|---|---|
| `tests/handles.rs` (13) | commands, requests, `HandleResult`/`Option`/`Result`, greedy, `&dyn Any`, DI (required/optional/many/strict/keyed), custom resolver with metadata, composer injection, raw handlers |
| `tests/provides.rs` (8) | providers, constructors, `#[init]`, lifestyles, fallible constructors, `implements(dyn Trait)`, named, cycle detection |
| `tests/filters.rs` (6) | order, abort, `skip_filters` + `required`, `order = N`, unresolvable filters, handler and global filters |
| `tests/async.rs` (7) | async methods everywhere, `Send` futures, async filters, `Lazy`, `single` across 8 threads, cancelled construction |
| `tests/scoped.rs` (8) | per-context instances, stored values, per-request data, captive dependencies, `end()`/drop, `Context` injection |
| `tests/open.rs` (8) | open providers: keys, combining, per-key `single`/`scoped`, many trait objects, type check, recursion, real cycles |
| `tests/policies.rs` (7) | `Maps` (types and formats), `Creates`, custom contravariant/covariant policies, isolation, variance misuse |
| `tests/effects.rs` (8) | port of Go's cascade test (reservations), publish, custom effects, skipping, failures, provider cascades |
| `tests/batch.rs` (8) | port of Go's batch test, deferred results, failures, no batch after completion, await-inside guard, `no_batch` |
| `tests/validates.rs` (14) | port of Go's validates test: `Outcome` paths and formatting, groups, the filter, output validation |
| `tests/api.rs` (25) | port of Go's api tests: post/send/publish (panics, publish to all), untyped messages, stash (put/get/drop/cascade/hide/provide/filter access), sequential and concurrent scheduling, routing (trash, pass-through, unrecognized, batched routes) |
| `tests/json.rs` (21) | port of Go's stdjson mapper test (plain, indent/prefix, camelCase, typed objects/arrays/primitives, .NET type ids, overrides, writers/readers, typed/late/unknown decoding) and the api surrogates (message envelope, batches, `ScheduledResult` with errors and validation outcomes) |
| `tests/discover.rs` (1) | link-time discovery |

---

## Development

Before committing, code must pass the same checks CI runs:

```
cargo fmt --all --check
cargo clippy --workspace --all-features --all-targets -- -D warnings
cargo test --workspace --all-features
```

A pre-commit hook rejects unformatted code. Enable it once per clone:

```
git config core.hooksPath .githooks
```

Fix formatting with `cargo fmt --all`. `git commit --no-verify` skips the hook.

### Conventions

- **No `unwrap`/`expect` in library code.** Propagate failures with `?`, or handle them with `match`,
  `if let` or `let … else`. When a value is "always present", encode that in the types (for example a
  struct with a guaranteed last segment rather than a non-empty `Vec`), or return an error. Both crates
  set `#![warn(clippy::unwrap_used, clippy::expect_used)]`, so CI's `-D warnings` rejects new ones.
  Tests and doctests compile as separate crates and may unwrap; doctests should still prefer `?`.
- **No `unreachable!()` in the proc-macro.** Match exhaustively and return a `syn::Error`, so a bug shows
  up as a compile error at the user's code instead of a panic inside the macro.
- **Panics are only for programming errors**, such as an empty route or `Routes` with no schemes, and
  are documented in a `# Panics` doc section. The `check_shape` panics run during const evaluation and
  are how a bad `#[policy]` method becomes a compile error.
- **Keep this README current.** Every change that adds or alters behaviour, public API or conventions
  updates the relevant guide section, the status, differences, limitations and tests tables, and gets a
  numbered entry in the development log below.

---

## Development log

The port was built in a series of requests. Each entry records what was asked, what was decided, and
what went wrong along the way. Changes made directly in the repository are in the git history.

### 1. Initial port: annotations and injection

**Request:** recreate miruken-go in Rust, "particularly the annotation trickery, injection, etc."

**Decisions**
- A proc-macro reads attributes on an inherent impl block and generates `impl Describe` and a
  `HandlerDescriptor`. The Go spec-struct parameters (`*struct{ handles.It; handles.Strict }`), struct tags
  and `_ *struct{ args.Optional }` markers map to attributes and parameter types.
- Keys are based on `TypeId`, so trait objects (`dyn Logging`) work as keys.
- `Instance` stores an `Arc<T>` inside `Arc<dyn Any>`. That double `Arc` lets unsized `Arc<dyn Trait>`
  values travel through the untyped pipeline.
- The macro detects return shapes from the syntax of the return type (`Option`, `Result`, `Arc`, `Vec`,
  `HandleResult`).
- `Dependency` is implemented for each supported parameter type. `Resolver<T>` provides custom resolution
  with `#[meta]` values. A `single` cache lives on each binding. Cycles are detected through a stack of
  frames carried by the `Composer`.

**Fixes along the way**
- A greedy test wrongly unwrapped the result; the handler deliberately fails on 3.
- Clippy `let_unit_value` fired in generated code, so unit-returning methods are now emitted as statements.
- Clippy `large_enum_variant` fired, so `FilterArg` is boxed.
- A probe crate confirmed clear compile errors for common mistakes: `#[provides]` with no return value, a
  by-value message, two roles on one method, an orphan `#[filter]`, and a missing `Default`.

### 2. Feasibility of the rest

Every remaining feature was judged doable. The only partial one is runtime interface matching, which needs
explicit declarations. The suggested order was async first, because it touches every part of the core,
then scoped and open providers, then policies, then effects, batching and validation.

### 3. Async

- The core became async-first and runtime-agnostic. Bindings return `BoxFuture`. Dispatch, filters,
  dependencies and the composer are all async.
- I wrote a small `block_on` and `SingleCell`, an async once-cell for `single`, because no runtime crates
  were available offline.
- Generated invokers clone per-binding state (dependency specs, resolvers) out of `Arc`s into each future.
  A `__private::boxed` helper fixes the future's output type so `?` type-checks inside the generated code.
- `Lazy<T>` was added (Go's promise parameters). It can also break construction cycles.
- Messages must be `Send + Sync`. For a non-`Send` handler, the compile error points at the user's `Rc` and
  the `.await` that holds it.
- The discover test was gated on its feature, which fixed `--no-default-features`.

### 4. Scoped lifestyle and child contexts

- A `Scope` (parent, scoped cache, stored values, children) sits behind each `Context`.
- `Context::store` provides per-request values. `end()` and drop release instances, and ending cascades to
  descendants.
- The resolution stack records each frame's lifestyle, which is how a `single` capturing a scoped instance
  or a stored value is detected and rejected.
- The macro gained `scoped`, and rejects `single` and `scoped` together.

### 5. Open providers

**Question asked:** "what do you mean by open providers?" The answer: a single method that answers any
key, at the cost of weaker typing.

- `#[provides(any)]` takes `key: &Key` and returns an `Instance`.
- `single` and `scoped` caches are now keyed per requested key.
- `Instance` records its `TypeId`, so a value of the wrong type can be rejected.
- **Bug found:** spurious cycle errors. An open provider is *tried* for every key, so while it constructs
  itself it can re-request a key that is genuinely being resolved further down the stack.
- **Fix:** open-provider frames are marked. A loop that passes through one is speculative and counts as
  not handled, while real cycles are still reported. A regression test registers open providers next to a
  real `Hen` ↔ `Ovum` cycle and checks the cycle is still reported.

### 6. Custom policies

- The `Policy` enum became a trait with a `Variance`, plus a `PolicyRef` runtime value.
- `Key::Pair` and `Key::accepts` were added, with `Any` acting as a wildcard inside pairs.
- `Handles` and `Provides` became ordinary policies. `Maps` and `Creates` were added.
- The macro gained `#[policy(P)]`, `#[maps]` and `#[creates]`, with a const assertion checking each
  method's shape against its policy's variance.
- **Bug found:** `request` on a covariant policy silently ignored its input. Each `PolicyCall` method now
  checks the variance it requires.
- **Breaking change:** `Policy::Handles` / `Policy::Provides` were replaced by `PolicyRef::of::<Handles>()`.

### 7. Effects and cascades

- Read Go's `effect.go`, `cascade/` and `describe.go#applyResults`.
- `Effects<T>` is used instead of multiple return values. The macro unpacks it like `Option` and `Result`
  and applies the effects only for handled results.
- `Invocation::context()` gives effects the same `HandleContext` filters see.
- **Deliberate difference:** a cascaded command that nothing handles is a hard error rather than a soft
  "not handled".
- Go's flight-reservation cascade test was ported.

### 8. Batching

- Read Go's `batch.go` and `test/batch_test.go`.
- Added `Composer::batch`, `Batcher::complete`, `batcher::<B>()`, `no_batch()` and the `Deferred`/`Fulfill`
  one-shot pair.
- The batch is carried on the `Composer`.
- **Design issue:** awaiting a batched result inside the batch closure is a guaranteed deadlock in Rust.
  A thread-local "configuring" marker turns it into a clear error.
- **Test mistake:** a handler returned `Option` to mean "queued", but `None` means *not handled*. A `Sent`
  result type was used instead.
- **Lint:** clippy's deny-by-default `async_yields_async` fired on the recommended pattern, so `Deferred`
  implements `IntoFuture` instead of `Future`.

### 9. Validation

- Read Go's `validates/` (`it.go`, `filter.go`, `outcome.go`, tests).
- Added two general mechanisms: callback **attachments**, where a `&T` parameter after the input receives
  them, and **groups** on bindings and callbacks.
- `Instance::value_any` was added so the filter can validate handler output.
- `Error::Validation(Outcome)` was added.
- Go's validates test suite was ported. A plain age replaces the date-of-birth calculation so the test
  doesn't depend on today's date.

### 10. The `api` package

**Request:** "port the api package."

- Read the whole package (about 7,400 lines with its `json`/`http` subpackages). The messaging core was
  ported: messages, stash, scheduling and routing. Polymorphism, mime parts and multipart are
  serialization plumbing and were left for the `json`/`http` step.
- Go's untyped messages (`any`) became `api::Message`, built on `Instance`, which now remembers how to
  reach its value as `&dyn Any`. Erased dispatch uses `Callback::with_input_any`.
- **Core additions:**
  - a stash chain on the `Composer`, consulted for DI before context values;
  - `HandleContext::greedy`;
  - `Filter::required()`;
  - `#[filter(instance = expr)]`;
  - `rt::join_all` (concurrency without an executor);
  - `rt::catch_unwind` (panics become errors);
  - `Setup::install(Feature)`;
  - `extern crate self as miruken`, so the crate can use `#[handler]` on its own types (`Scheduler`,
    `PassThroughRouter`).
- **Routing design:** Rust has no transparent promises, so a `Routed` send always answers with a
  `Deferred<Instance>`. The `Routes` filter wraps the handler's result in one outside a batch, and hands
  the message to the batch router inside a batch.
- **Bug found:** pass-through was declared to return the `api::Response` alias, so the macro didn't
  recognize the `Result` and returned it as a plain value. The fix spells out `Result<Instance, Error>`,
  and the docs now warn that aliases hide return shapes.
- Go's message, stash, schedule and route test suites were ported. Stock quote values are deterministic
  rather than random. The Go "child stash" handler (`AddHandlers(h, NewStash(false))`) is modeled as a
  handler that runs inside an `api::post` call.

### 11. `api/json`

**Request:** "port api/json."

- Read Go's `api/json` (surrogates), `api/json/stdjson` (mapper, polymorphism, `ScheduledResult`/`Either`
  and message surrogates) and `api/poly.go`, plus the 600-line mapper test.
- Confirmed that serde 1.0.197 and serde_json 1.0.114 (with `preserve_order`, via `indexmap`) build
  offline, and added them behind a new `json` feature, on by default.
- **Design:**
  - Go maps any value to json through reflection. Rust needs `Serialize`/`Deserialize`, so the API is
    typed (`Json::to_vec::<T>`, `from_slice::<T>`) and miruken is consulted for overrides and type info.
  - Polymorphic decoding needs a type registry (`json::Feature::register`), standing in for Go's
    `creates.It` keyed by type name.
  - Nested untyped values (batch requests, results) go through a synchronous, registry-driven codec.
- The api surrogates follow Go's wire format exactly (`json.Concurrent`, `stdjson.ScheduledResult`
  `{left,value}`, `json.Error {Message}`, `json.Outcome {PropertyName,Errors,Nested}`, `{"payload"}`).
- Go's prefix and indent output is reproduced byte for byte by post-processing serde's pretty printer.
- `Message::from_instance` and `Message::instance` were added to the api.
- All 21 json tests passed on the first run. The only fixes were a clippy and a rustdoc nit.

### 12. No `unwrap`/`expect` in library code

**Request:** avoid `unwrap` and use `?` or pattern matching instead, except in tests, following idiomatic
Rust. Then: keep this and future updates documented here.

Before this entry, the code moved to the `miruken-rust` repository. CI, rustfmt, a pre-commit hook and
clippy fixes were added there; see the git history.

The library's remaining `expect`s each guarded an invariant. Where possible the invariant is now in the
types or control flow, not just behind a `?`:

- **`validates::Outcome`:**
  - Each field now holds `{ messages, nested: Option<Box<Outcome>> }` instead of a mixed list of
    entries. That removed an `unreachable!()` and simplified `merge`.
  - Path parsing returns a `Path { parents, last }` with a guaranteed last segment, replacing
    `split_last().expect(..)`.
  - Behaviour change: a field with both its own messages and nested errors now prints its messages first.
- **json registry:** a `downcast` helper returns an error instead of `expect`. A value without a type key
  is an error rather than `unreachable!()`.
- **`api::Message`:** the internal value accessor returns `Option`. `get` uses `?`, and dispatch uses
  `let … else` with an error.
- **`rt::join_all`:** collects the finished results as `Option<Vec<T>>` and matches on it.
- **The proc-macro:**
  - Its five `unreachable!()` arms now return `syn::Error`s, and `let … else` replaces an `expect`.
  - Generated `#[policy]` keys come from a new `__private::policy_key::<P>(input, output)` helper instead
    of `PolicyRef::key(..).expect(..)`. `check_shape` still guarantees at compile time that the used
    parts are real.
- **Enforcement:** `#![warn(clippy::unwrap_used, clippy::expect_used)]` in both crates. CI's `-D warnings`
  makes violations errors.
- **Left deliberately:** the panicking `assert!`s for programming errors (empty route, `Routes` with no
  schemes, `Players[]`), documented with `# Panics`, and the compile-time `check_shape` panics.
- The CI checks pass: `cargo fmt --check`, clippy with `-D warnings`, and 140 tests and doctests. The build
  without default features passes too.

### Possible next steps

- The rest of the outer packages: `api/http` (e.g. axum, using `api::json` for bodies and the mime/part
  pieces of `api`), `security`, `config`, `logs`.
- Validation adapters for the `validator` / `garde` crates.
- Batch tags; batchers as handlers.
- Exercising the core under a real runtime (tokio) in CI.
