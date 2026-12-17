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
    async fn greet(cmd: &Greet, prefix: Arc<Prefix>) -> String {
        format!("{} {}", prefix.0, cmd.0)
    }
}

#[derive(Default)]
struct Config;

#[handler]
impl Config {
    #[provides(single)]
    fn prefix() -> Prefix {
        Prefix("Hello")
    }
}

let ctx = Setup::new().handler::<Greeter>().handler::<Config>().build();
let reply: String = block_on(ctx.request(&Greet("World".into())))?;
assert_eq!(reply, "Hello World");
```

## Status

| Area | State |
|---|---|
| Handles / provides, dependency injection, constructors, `#[init]` | Done |
| Filters (handler, method, global; ordering and stages, `required`, `skip_filters`; runtime `FilterSet`s; continuing with another composer) | Done |
| What a handler can see: `&HandleContext` parameters, public callbacks and results, binding metadata (`#[meta]`) | Done |
| Constraints: `Named`, `Metadata`, `Qualifier<Q>`, custom `Constraint`s on bindings and calls; contextual providers (`for_type`, `for_graph`); constraints on authorization | Done |
| Variance (Go's assignability), declared once: `&dyn Trait` handlers receive declared messages, providers and stored or layered values answer for declared traits | Done |
| Async (runtime-agnostic, `async fn` everywhere) | Done |
| Lifestyles: transient, `single`, `scoped`, `rooted` and custom ones (`LifestyleProvider`); captive checks for `single` and `rooted` holders, `Lazy` included; child contexts, handlers added to a context; deterministic disposal (`Disposable`) and contextual objects (`Contextual`) | Done |
| Graph traversal (Go's `Traversing`): 13 axes, pre-, post-, level- and reverse-level-order walks with early stop and cycle detection; contexts are traversing; dispatch along an axis (`ctx.axis(..)`, `handle_axis`) | Done |
| Per-call builders (Go's `BuildUp`): `with`, `with_handler(s)`, mutable handler lists, call semantics (`broadcast`, `best_effort`, `notify`), requests without an answer (`request_optional`), options (`#[derive(Options)]`, `with_options`, `FromOptions`), per-call filters and interceptors | Done |
| Open providers (`#[provides(any)]`) | Done |
| Custom policies; built-in `Maps` (formats with direction, params and rules; `map_into`, `map_all`) and `Creates` (by type or string keys); greedy `request_all` | Done (pattern formats: `regex` feature) |
| Effects and cascades; spawned (`Async`), background (`Detached`) and concurrent (`Group`) effects | Done (`tokio` feature for the tokio spawner) |
| Batching, with completion results | Done |
| Validation (`validates`), with self-validating types and outcomes kept on the source; adapters for the `validator` and `garde` crates, with translated messages | Done (`validator`, `garde` features) |
| Role attributes on free functions (`#[handles]`, `#[provides]`, `#[maps]`, `#[validates]`, ..) | Done |
| Inference for handler types (Go's `infer.go`): bindings indexed by policy and key, every resolved instance dispatched; `without_inference`; the most specific binding first | Done |
| Link-time discovery (Go's `go:generate miruken`) | Done (`discover` feature) |
| Setup (Go's `setup` package): features that can fail, depend on and replace each other, closures and sets as features, after-install hooks, `Bootstrap` startup and shutdown with timeouts, `exclude`, `observe` | Done |
| `api`: messaging, stash, scheduling, routing | Done |
| `api/json` + `api/json/stdjson`: serde_json mapping, polymorphism (nested `json::Any`/`Poly<T>` fields included), typed `[]any` messages, Go-compatible surrogates | Done (`json` feature) |
| `api`: media types, parts, multipart writer and reader | Done (`content` feature) |
| `logs`: `tracing` spans and events around handled callbacks | Done (`logs` feature) |
| `config`: typed configuration as `Load<T>` dependencies; provider over the `config` crate | Done (`config`, `config-rs` features) |
| `security`: subjects and principals, `Authorizes` policy, authorization filter, login modules, callbacks and the login context; password module | Done (`security` feature) |
| `security/jwt` and `security/jwt/jwks`: JWT login module, JWKS documents over http(s) | Done (`jwt`, `jwks` features) |
| `api/http` (`miruken-http` crate): server `/process` and `/publish` in any mapped format, multipart included, with mapped error status codes; `serve` with Go's timeouts; client router for `http(s)` routes with policies; request-scoped contexts; http handlers and middleware resolved through miruken; Basic/Bearer authentication and 401/403 for access denied; OpenAPI 3.1 document from the handlers, and Swagger UI | Done (`security`, `openapi`, `swagger-ui` features) |

M12 checked the port against miruken-go by running both, M13 to M17 closed what it found missing, and M18 checked it
again: every row of [GO_FEATURE_MAP.md](GO_FEATURE_MAP.md) is ported or not applicable. No task is left in
[TASKS.md](TASKS.md).

There are 1022 integration tests: 882 in `miruken` (701 with the default features; one of them runs the compile-fail cases) and 140 in `miruken-http` (91 without its `security` and `openapi` features). There are 90 doctests: 74 in `miruken` (48 with the default features; 6 more are `ignore`d illustrations) and 16 in `miruken-http` (some of them compile only). Clippy (`--all-targets`) and rustdoc report no warnings.

## Layout

```
miruken-rs/
├── Cargo.toml              workspace (resolver 2, edition 2021)
├── TASKS.md                remaining work as self-contained tasks (≤30 min each)
├── miruken/                the library
│   ├── src/
│   │   ├── lib.rs          crate docs, re-exports, __private helpers for generated code
│   │   ├── key.rs          Key: Type(TypeId) | Name(str) | Pair(source, target) | Any
│   │   ├── instance.rs     Instance: type-erased Arc<T> (T may be a trait object)
│   │   ├── callback.rs     Callback, Outcome (binding result)
│   │   ├── policy.rs       Policy trait, Variance, Handles/Provides/Maps/Creates
│   │   ├── binding.rs      Binding, Invocation, HandlerDescriptor, dispatch/invoke
│   │   ├── composer.rs     Composer (all async operations), PolicyCall
│   │   ├── call.rs         Composer::call, Callable (functions with resolved arguments)
│   │   ├── constraint.rs   Constraint trait; Named, Metadata, Qualifier, Group, For, ForGraph
│   │   ├── dependency.rs   Dependency, DepSpec, Resolver, Lazy
│   │   ├── filter.rs       Filter, Next, HandleContext, FilterSpec, FilterSet, stage
│   │   ├── context.rs      Context (scopes, child contexts, stored values, observers)
│   │   ├── graph.rs        Traversing, TraversingAxis (graph walks)
│   │   ├── setup.rs        Setup builder, Registry
│   │   ├── feature.rs      Feature (closures, tuples and Vecs included), DynFeature
│   │   ├── bootstrap.rs    Bootstrap, BootstrapOptions, Setup::start, Context::shutdown
│   │   ├── effect.rs       Effect, Effects<T>, Cascade, Async, Detached, Group, ensure
│   │   ├── batch.rs        Composer::batch, batch_with_results, Batcher, Deferred/Fulfill
│   │   ├── validates.rs    Go's validates package: Validates policy, Validation, Outcome, filter
│   │   ├── validates/
│   │   │   ├── validator.rs adapter for the validator crate (validator feature)
│   │   │   └── garde.rs    adapter for the garde crate (garde feature)
│   │   ├── logs.rs         Emit filter and Feature: tracing spans per handled callback; Logger, Verbosity (logs feature)
│   │   ├── logs/callsite.rs  tracing callsites with a runtime target, for Logger
│   │   ├── config.rs       Provider, Settings, Load<T>, ConfigFactory, Feature (config feature)
│   │   ├── config/
│   │   │   └── config_rs.rs ConfigRsProvider over the config crate (config-rs feature)
│   │   ├── security.rs     Go's security packages (security feature): Principal, standard principals, System, Subject
│   │   ├── security/
│   │   │   ├── authorizes.rs Authorizes policy, Composer::authorize, Required filter
│   │   │   ├── login.rs    Module, AnyModule, Flow/ModuleEntry/Configuration, login Context, Name/Password callbacks
│   │   │   ├── password.rs Verifier, Credentials, the login.pwd module and its Feature
│   │   │   ├── jwt.rs      Go's security/jwt (jwt feature): KeySet, Token, Claims, Scope, the login.jwt module and its Feature
│   │   │   └── jwt/
│   │   │       └── jwks.rs JwksCache: JWKS documents fetched and cached by url (jwks feature)
│   │   ├── api.rs          messaging (Go's api package): Message, post/send/publish, Feature, Panicked
│   │   ├── api/
│   │   │   ├── stash.rs    per-call stash
│   │   │   ├── schedule.rs Concurrent/SequentialBatch, Published, Scheduler
│   │   │   ├── route.rs    Routed, Routes filter, pass-through, batch router
│   │   │   ├── json.rs     Json, TypeRegistry, Feature, surrogates (json feature)
│   │   │   ├── content.rs  Go's api/{mime,parts,multipart}.go (content feature): Content, Part, PartContainer, builders, parse/format_media_type, headers
│   │   │   └── content/
│   │   │       └── multipart.rs write_multipart, read_multipart, MultipartMapper
│   │   │   ├── schema.rs   MessageSchema: json schemas of handled messages, as binding metadata (openapi feature)
│   │   ├── layer.rs        per-call layers (Go's BuildUp): HandlerInstance, HandlerList, Semantics, Interceptor, Proceed
│   │   ├── lifestyle.rs    custom lifestyles (Go's LifestyleProvider): LifestyleProvider, Create
│   │   ├── options.rs      Options, Composer::with_options/options/options_into, FromOptions
│   │   ├── error.rs        Error, HandleResult
│   │   ├── timespan.rs     Timespan: a Duration as [d.]hh:mm:ss.ffffff
│   │   ├── waits.rs        which cached instances being built wait for which (cycles across resolutions)
│   │   └── rt.rs           re-exports of futures' BoxFuture/block_on; Spawn; overlap, both; the single/scoped/rooted instance cell
│   └── tests/              one file per feature area (see "Tests")
├── miruken-macros/         the #[handler] proc-macro (syn 2 / quote)
└── miruken-http/           Go's api/http: http transport on axum and reqwest
    ├── src/
    │   ├── lib.rs          crate docs, Feature (json registry, status mapper, router)
    │   ├── server.rs       router(ctx): POST /process and /publish, StatusCodeMapper, STATUS_CODE
    │   ├── client.rs       HttpRouter for http(s) routes, HttpOptions, HttpError, policies
    │   ├── scope.rs        request_scope layer, RequestContext extractor
    │   ├── handler.rs      Go's httpsrv H, M, Use, Pipe: HttpHandler, HttpMiddleware, Pipeline, Inject
    │   ├── serve.rs        serve(ctx, ServerConfig), Server with Go's timeouts, app(&ctx)
    │   ├── auth.rs         Authentication layer, Basic and Bearer (security feature)
    │   └── openapi.rs      ApiSchema, Config, OpenAPI document, docs_router (openapi feature)
    ├── assets/swagger-ui/  Swagger UI's files (swagger-ui feature)
    └── tests/              one file per area (and common/ fixtures)
```

Dependencies:
- `miruken-macros`;
- `futures` (without default features; `std` and `executor`), for `BoxFuture`, `block_on`, `join_all`,
  panic catching, an async mutex and one-shot channels;
- `inventory` (optional, default `discover` feature);
- `serde` and `serde_json` with `preserve_order` (optional, default `json` feature);
- `validator` 0.21 and `garde` 0.23 (optional, `validator` and `garde` features);
- `tracing` 0.1 and `tracing-core` 0.1 (optional, `logs` feature);
- `config` 0.15 (optional, `config-rs` feature; renamed `config_rs`, without default features, with the
  `json` and `toml` formats);
- the `security` feature uses `serde` and `serde_json` (for login flow configuration) and nothing else;
- `jsonwebtoken` 12 (optional, `jwt` feature; without default features, with the pure-Rust `rust_crypto`
  backend);
- `reqwest` 0.13 with `json` (optional, `jwks` feature; its default rustls tls);
- `schemars` 1 (optional, `openapi` feature, which also enables `json`);
- `mime` 0.3, `multer` 3 and `bytes` 1 (optional, `content` feature, which also enables `json`);
- `tokio` 1 with `rt` (optional, `tokio` feature, for `rt::TokioSpawn`); also a dev-dependency, for the tests in `tests/tokio.rs` and the JWKS test server in
  `tests/jwt.rs`; `tracing` and `tracing-subscriber`
  (`registry`) as dev-dependencies for `tests/logs.rs`.

There is no dependency on a particular async runtime, except that the `jwks` feature fetches with
`reqwest`, which needs tokio.

`miruken-http` depends on `miruken` (with `json` and `content`), `axum` 0.8, `reqwest` 0.13 (`json`),
`hyper` 1.13 and `hyper-util` 0.1 (for `Server`), `tokio` 1 (`rt-multi-thread`, `macros`, `net`, `sync`, `time`), `serde`, `serde_json`, `futures`, `tower-layer` and `tower-service`
0.3 (its layers), behind its `tracing` feature `tracing` 0.1 (logs server failures), and behind its
`security` feature `miruken`'s `security` and `config` features and `base64` 0.23 (Basic credentials), and behind its
`openapi` feature `miruken`'s `openapi` feature and `schemars` 1 (message schemas). Its `swagger-ui` feature adds
no crate, but 1.7 MB of files to the binary. `tower` 0.5 (`util`, for `oneshot`) and `schemars` 1 are
dev-dependencies.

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
| `#[handles]` | `_ *handles.It, cmd Cmd` | first parameter `&Msg` (or `&dyn Any` to handle everything, or `&dyn Trait` for the [declared](#variance-declared-assignability) implementors); `&self` optional; also on a free function |
| `#[provides]` | `_ *provides.It` | returns the provided value; key = return type; `&self` optional |
| `#[maps]`, `#[maps(to = "fmt")]`, `#[maps(from = "fmt")]` | `_ *maps.It` / `maps.Format `to:".."`` | `&Src` → target value, or a `&mut Target` parameter filled in place (`map_into`) |
| `#[creates]`, `#[creates(key = "..", key = "..")]` | `_ *creates.It` / `creates.It `key:".."`` | returns a new instance; with `key`, one binding per key, each under `Key::name(..)` |
| `#[validates(group = "..")]` | `it *validates.It, src *Src` | `&Src`, optional `it: &Validation` |
| `#[policy(P, key = "..", group = "..")]` | a custom `miruken.Policy` | depends on `P`'s variance |
| `#[constructor(single \| scoped \| rooted)]` | `Constructor(...)` | associated fn returning `Self` (or `Result`/`Option`) |
| `#[init]` | `Init(...)` | `&mut self`, runs after construction |
| `#[filter(F, required, order = N)]`, `#[filter(instance = expr, ..)]`, `#[skip_filters]` | filter specs in the spec struct | on handles/provides/policy methods |

Options on the impl block are `#[handler(single | scoped | rooted, no_constructor, disposable, contextual, implements(dyn Trait, ..), filter(F, ..), filters_from = field)]`.

**The `&self` receiver is optional** for `#[handles]`, `#[provides]` and the policy attributes
(`#[maps]`, `#[creates]`, `#[validates]`, `#[policy]`). Take `&self` when the method needs the handler's
state. Leave it out when the method needs nothing from the handler:

```rust
#[handler]
impl Greeter {
    #[handles]
    fn greet(cmd: &Greet, prefix: Arc<Prefix>) -> String {   // no self: an associated function
        format!("{} {}", prefix.0, cmd.0)
    }
}
```

**Free functions.** `#[handles]`, `#[provides]`, `#[maps]`, `#[creates]`, `#[validates]` and `#[policy(P)]`
also work directly on a function, with no `impl` block. Import them from `miruken`:

```rust
use miruken::{handles, provides};

#[handles]
fn greet(cmd: &Greet, prefix: Arc<Prefix>) -> String {
    format!("{} {}", prefix.0, cmd.0)
}

#[provides(single)]
fn prefix() -> Prefix { Prefix("Hello") }

let ctx = Setup::new().handler::<greet>().handler::<prefix>().build();   // or Setup::new().discover()
```

The attribute turns the function into a handler **type of the same name** (as `actix-web` and `rocket` do
for routes) and moves the function into an `impl` block, so every rule above applies unchanged:
injection, `#[filter]`, lifestyle options such as `single`, `async fn`, discovery and the `&self`-free
method shape. Details to know:

- Register it by the function's name as a type: `.handler::<greet>()`. `discover()` finds it too.
- The name is now a type, so you can't call `greet(..)` directly. Call `greet::greet(..)` in a test.
- The generated struct has braces on purpose. It lives only in the type namespace, so a parameter named
  like the function (`prefix: Arc<Prefix>` next to `fn prefix()`) is not mistaken for a struct pattern.
- Doc comments, `#[filter]` and other attributes on the function stay with it. Name types in
  CamelCase and functions in snake_case as usual; the generated type is `#[allow(non_camel_case_types)]`.
- `#[constructor]`, `#[init]` and `#[handler(..)]` options still need an `impl` block, since they describe
  the handler type itself.
- Forgetting `#[handler]` on an `impl` gives "#[handles] on a method needs #[handler] on the impl block".

Omitting `&self` changes nothing else: the handler is still resolved and built for the call, so its
`#[constructor]`, lifestyle (`single`, `scoped`, transient) and cycle checks behave exactly as they do with
an unused `&self`. `&mut self` and `self` by value are still rejected, and `#[init]` still needs a
receiver, because it runs on a built instance.

- If there is no `#[constructor]`, the handler is built with `Default`. `no_constructor` means the handler
  can only be registered as an instance.
- `implements(dyn Logging)` makes the handler resolvable as `Arc<dyn Logging>`: its constructor, and
  every instance inference finds, answers for the trait. This stands in for Go's implicit interface
  matching; for plain values see [Variance](#variance-declared-assignability).

**Registering a type or an instance.** `Setup::instance(h)` (and `shared`, `Context::add_handler`) offers
callbacks to that one instance. `Setup::handler::<T>()` (and `discover`) registers the *type*, dispatched
the way Go's inference handler does it (`infer.go`): when one of `T`'s methods matches a callback, `T` is
resolved through the composer, which yields **every** instance it can find (its constructor, honoring the
lifestyle, a `#[provides]` method returning `T`, ..), and the callback goes to each. A greedy call
(`command_all`, `publish`, `resolve_all`) reaches all of them; otherwise dispatch stops at the first that
handles it. `T` is resolved once per dispatch, however many of its methods match, so a transient is built
once. Registered instances of `T` don't count here (Go's `provides.Explicit`): they already get the
callback themselves, so registering both `instance(t)` and `handler::<T>()` reaches each once. Only `T`'s
constructor answers a request for `T` itself. `Setup::without_inference()` (Go's
`setup.WithoutInference()`) turns this off: types are then only constructed, for injection and `resolve`,
and their methods see callbacks only through instances.

**Return types** are recognized from how they are written, so spell wrappers out:
an alias such as `type Response = Result<..>` is treated as a plain value. They nest freely. Examples are `Result<Option<Effects<Arc<T>>>, E>` and the following:

| Return | Meaning |
|---|---|
| `()` | handled (commands) |
| `T`, `Arc<T>` | a value (`#[provides]` keys by `T`) |
| `Vec<Arc<T>>`, `Vec<T>` | many values (`#[provides]`) |
| `Option<_>` | `None` = **not handled**, so dispatch moves on to the next candidate |
| `Result<_, E>` | `Err` fails the callback (converted with `Error::failed`) |
| `HandleResult` | explicit control: handled or not, stop, error (see below) |
| `Effects<_>` | a result plus effects to apply after success |

**Sending:**

```rust
ctx.command(&cmd).await?;              // first handler
ctx.command_all(&cmd).await?;          // every handler (greedy)
let r: R = ctx.request(&req).await?;   // first response
let foo = ctx.resolve::<Foo>().await?; // Option<Arc<Foo>>
let foo = ctx.require::<Foo>().await?; // Arc<Foo> or NotHandled
let all = ctx.resolve_all::<Foo>().await?; // every provider (greedy)
ctx.resolve_key::<Foo>("Foo").await?;  // #[provides(key = "Foo")]
ctx.resolve_named::<String>("primary").await?; // #[provides(named = "primary")]
```

**Greedy calls overlap.** The handlers of one `command_all`, `request_all`, `resolve_all`, `broadcast()`,
`notify()` or `publish` start in order, as in Go. One that finishes without waiting does so before the next starts.
One that waits (on I/O, say) lets the next start, so handlers of one call **may interleave at their `.await`s**: don't
rely on the one before having finished. The call waits for all of them, and results keep the order of the handlers.
Calls that aren't greedy try one handler at a time.

**Stopping dispatch.** A `#[handles]` method returning `HandleResult` controls dispatch the way Go's does.
Every dispatch loop stops when the result says stop, or when it is handled and the call isn't greedy:

| Return | Effect |
|---|---|
| `HandleResult::HANDLED` | handled; a greedy call (`command_all`, `publish`) goes on to the next handler |
| `HandleResult::HANDLED_AND_STOP` | handled, and no later handler runs, even for a greedy call |
| `HandleResult::NOT_HANDLED` | not handled; the next handler is tried |
| `HandleResult::NOT_HANDLED_AND_STOP` | a **veto**: not handled, and no later handler is tried (`command` fails with `NotHandled`) |
| `r.with_error(e)` | fails the call with `e`; an error always stops |

In a greedy call, a handler that stops or fails *without waiting* keeps later ones from starting. After an `.await` it
can't: they have already started, and finish. Their failures are combined in the order of the handlers.

```rust
#[handles]
fn approve(&self, order: &Order) -> HandleResult {
    if order.frozen {
        return HandleResult::NOT_HANDLED_AND_STOP; // nobody else may approve it
    }
    order.approve();
    HandleResult::HANDLED_AND_STOP                 // the first approver wins, even greedily
}
```

The stop passes through filters (as `Outcome::Stop`), inference, handlers added to a context and batchers
that are handlers.

**Which binding comes first.** As in Go, the binding closest to the callback's key is offered it first:
the exact type, then a [declared](#variance-declared-assignability) trait, then `any` (`&dyn Any`,
`#[provides(any)]`, a `maps` pair with an `Any` part, after one with an `Any` part fewer). Registration order
decides only between equals. This orders the registered *types*; instances and raw handlers given to `Setup` come
before all of them, in registration order (Go's `Handlers(..)` and `Specs(..)`). So a catch-all registered early, by a feature say, doesn't hide a specific
handler of a call that isn't greedy, and a greedy call reaches them from the most specific to the least:

```rust
#[handles] fn log(cb: &dyn Any) { .. }        // registered first
#[handles] fn audit(event: &dyn Event) { .. }
#[handles] fn ship(order: &Created) { .. }

ctx.command(&created).await?;                 // ship
ctx.command_all(&created).await?;             // ship, audit, log
```

- The same holds for the methods of one handler, whatever their order in the `impl`, and for providers:
  `resolve::<Sq>()` asks a provider of `Sq` before an open one.
- The registered handler types act as one handler (Go's inference handler): their bindings are sorted
  together, where the first matching type was registered. A type's matching methods go together too, where its
  first one stands, since its instances are resolved once per dispatch.
- Instances (`Setup::instance`), raw handlers and handlers added to a context keep their place between them;
  each instance offers the callback to its own methods most specific first.
- Two traits are equals, even when one extends the other, and an `implements(dyn T)` binding counts as the
  exact key for `dyn T` (see Differences).

### Dependency injection

Any parameter after the input is injected. Its type decides how it is resolved:

| Parameter | Meaning | Go |
|---|---|---|
| `Arc<T>` | required (missing means the binding doesn't match) | `foo *Foo` |
| `Option<Arc<T>>` | optional | `*struct{ args.Optional }` |
| `Vec<Arc<T>>` | every provider | `foos []*Foo` |
| `#[strict] Vec<Arc<T>>` | a provider of the whole `Vec`, required (`Option<Vec<Arc<T>>>` makes it optional) | `*struct{ args.Strict }` |
| `Lazy<T>` | resolved when you call `.get().await` | `*promise.Promise[*Foo]` |
| `Composer` | for nested calls | `composer miruken.Handler` |
| `Context` | the current context (e.g. to create a child) | context injection |
| `&T` | the callback's attachment (e.g. `&Validation`) | the `*It` callback parameter |
| `&HandleContext<'_>` | what the invocation can see: `callback()`, `key()`, `policy()`, `greedy()`, `binding()` (key, kind, metadata), `handler()`, `composer()` | `ctx miruken.HandleContext` |

A `&HandleContext` parameter works on every binding a `#[handler]` generates (handles, provides, open
providers, policies and constructors), in any position after the input:

```rust
#[handles]
fn route(routed: &Routed, ctx: &HandleContext<'_>) -> Result<Instance, Error> {
    post(routed, ctx.composer(), ctx.greedy())        // publish when greedy, as Go's router does
}

#[provides(any)]
fn anything(key: &Key, ctx: &HandleContext<'_>) -> Option<Instance> {
    ctx.binding().metadata::<Prefix>().map(..)        // the open provider's own binding
}
```

Parameter attributes are `#[key("..")]`, `#[named("..")]`, `#[constraint(expr)]` (see
[Constraints](#constraints)), `#[strict]`, `#[resolver(R)]` and `#[meta(expr)]`.
A `Resolver<T>` is a custom per-parameter resolver. One resolver instance exists per binding, so it may
cache, and it can read `#[meta]` values. This is the equivalent of Go's tag-driven `DependencyResolver`.

`T` may be a trait object: `Arc<dyn Logging>`.

An unresolvable dependency is a *soft* error, as with Go's `UnresolvedArgError`: that binding doesn't match
and dispatch tries the next one. Dependency **cycles** are detected through a resolution stack carried by
the `Composer`. That stack travels across `.await` points and uses no thread-locals. A cycle that spans tasks
(see [Async](#async)) is an `Error::Cycle` too.

The dependencies of a method, constructor or `#[init]` **overlap**, as in Go: they start in parameter order, and one
that waits (an `async` provider doing I/O, say) lets the next start. If one fails without waiting, those after it
don't start. Those already started finish, and then the first failure in parameter order is reported.

Any async closure or function can be called with resolved arguments, without being a handler (Go's
`miruken.MakeCaller`):

```rust
let order = ..;
let receipt = ctx
    .call(|store: Arc<Store>, audit: Option<Arc<dyn Audit>>| async move {
        store.save(order, audit).await          // `order` is captured, not resolved
    })
    .await??;                                   // a dependency's failure, then the closure's own
```

It takes up to 8 parameters of the types above, except the references, and their types must be written out. They
overlap like a method's, and layers apply to them: `ctx.with(v).call(..)`. An unresolved one is named by its position,
`parameter 2 (app::Store)`, and the function isn't called. Parameter attributes don't work on closures, so a keyed, named
or otherwise constrained dependency needs a handler, or `resolve_key` and `resolve_named` inside the closure.

### Variance: declared assignability

Go matches keys by assignability (`covar.go`, `contravar.go`): a handler of an interface receives every
message implementing it, a request for an interface finds every provider of an implementing type, and a
value answers for its interfaces. Rust can't ask at runtime whether a type implements a trait, so the
relationship is **declared once**, as an `Upcast` from a concrete type to a trait object, and registered
with the `Setup`:

```rust
#[derive(Implements)]
#[implements(dyn Event, dyn Audited)]          // each needs `impl Event for Created`, ..
struct Created { .. }

#[handles]
fn audit(event: &dyn Event) -> String { .. }   // receives every declared Event

let ctx = Setup::new()
    .implements::<Created>()                   // or Setup::discover()
    .assignable(upcast!(Foo => dyn Counter))   // for a type you don't own
    .handler::<audit>()
    .build();

ctx.request::<String>(&Created { .. }).await?; // audit gets it as a &dyn Event
ctx.store(Created { .. });
ctx.resolve::<dyn Event>().await?;             // the stored value, as Arc<dyn Event>
```

- **Contravariance.** A `&dyn Trait` first parameter of `#[handles]` (or of a `#[policy(P)]` with a
  contravariant `P`) is keyed by the trait object and matches every callback whose type declares it; the
  input is cast through the declared `Upcast`. A concrete handler is offered the message before a trait
  handler, and a trait handler before a `&dyn Any` one ([which binding comes first](#handlers-and-policies)).
  For covariance a provider of the requested type comes first too: `resolve::<dyn Event>()` asks a
  provider of `dyn Event` before one of `Created`.
- **Covariance.** A provider method (`#[provides]`, `#[creates]`, a covariant `#[policy(P)]`) of a declared
  type answers requests for the trait, its values upcast to `Arc<dyn Trait>`. A `single` provider keeps
  one instance for both keys. Constructors answer for traits only through `#[handler(implements(..))]`.
- **Implied resolution.** Values stored in a context (`store`), put in a layer (`with`, `Setup::with`)
  and handler instances (`implements`) answer `resolve::<dyn Trait>()` for their declared traits. Like a
  stored value they are captive for a `single`.
- `Upcast::new::<C, dyn T>(|c| c, |c| c)` takes both casts Rust needs (`&C → &dyn T` for inputs,
  `Arc<C> → Arc<dyn T>` for values); `upcast!(C => dyn T)` writes it. The trait object type must be the
  one handlers and requests name: `dyn Event` and `dyn Event + Send` are different keys.
- Declarations are per `Setup`; a declaration is not transitive, and `maps` pairs still match exactly.

### Constraints

Constraints (Go's `constraint.go`, `provides/for.go`; `miruken::constraint`) decide which bindings may
answer a call beyond its policy and key. **Bindings declare** them, **calls require** them:

```rust
use miruken::constraint::{Metadata, Named, Qualifier};

struct Programmer;                                         // a marker type (Go's Qualifier[Programmer])

#[handler]
impl People {
    #[provides(single, meta(job = "Doctor"))]              // Metadata: string key/value pairs
    fn doctor() -> Arc<dyn Person> { .. }
    #[provides(single, qualifier = Programmer)]            // Qualifier<Programmer>
    fn programmer() -> Arc<dyn Person> { .. }
}

#[handler(implements(dyn AppSettings))]
impl LocalSettings {
    #[constructor(single, named = "local")]                // also applies to the implements bindings
    fn new() -> Self { .. }
}

#[handler]
impl Hospital {
    #[constructor]
    fn new(
        #[constraint(Metadata::new().with("job", "Doctor"))] doctor: Arc<dyn Person>,
        #[constraint(Qualifier::<Programmer>::new())] programmer: Arc<dyn Person>,
        #[named("local")] settings: Arc<dyn AppSettings>,
    ) -> Self { .. }
}

let local = ctx.with_constraint(Named::new("local")).require::<dyn AppSettings>().await?;
```

- **On bindings:** `named = ".."`, `meta(k = "v", ..)`, `qualifier = Q`, `constraint = expr` (any
  `Constraint` value) on `#[handles]`, `#[provides]`, `#[constructor]`, `#[policy(P, ..)]`, `#[maps]`,
  `#[creates]` and `#[validates]`; `for_type = P` and `for_graph = P` on `#[provides]` and
  `#[constructor]`. By hand: `Binding::constraint(c)`, `named(..)`, `group(..)`. Constructor constraints
  also go on the handler's `implements(..)` bindings, so `dyn AppSettings` resolves by name.
- **On calls:** `ctx.with_constraint(c)` (a layer: it applies to the calls made through that composer, not
  to the nested calls their handlers make), `resolve_named`, the parameter attributes `#[named("..")]` and
  `#[constraint(expr)]`, or `Callback::constrain(c)` / `CallbackBuilder::constraint(c)`.
- **Matching** (Go's `constraintFilter`). A call that requires nothing matches any binding without
  *required* constraints whose *implied* ones hold. A call that requires something matches only a binding
  with constraints: each required one satisfied by one of the binding's, and the binding's required ones
  all matched. A call that requests groups matches only bindings in one of them. Stored values and
  `with(..)` values never answer a constrained call (Go's `provides.With`).
- **Built-ins:** `Named` and `Metadata` (equal names, equal maps), `Qualifier<Q>` (same `Q`), `Group`
  (validation groups, required and implied: it checks the callback's groups; a call with groups skips
  bindings without one, whatever the policy), `For<P>` and `ForGraph<P>` below.
- **Your own:** implement `Constraint` (`required()`, `implied()`, `satisfies(required, &HandleContext)`);
  `required.downcast_ref::<C>()` reads what the call asked for. An implied constraint is checked against the
  `HandleContext` alone (the callback, the binding, `greedy()`, the composer).

**Contextual providers** (Go's `provides.For[T]` / `ForGraph[T]`). `#[provides(for_type = P)]` applies only
when the value is a dependency of a `P` being resolved right now; `#[provides(for_graph = P)]` when a `P` is
anywhere up the resolution chain. Other requests skip them, so declare a fallback after them:

```rust
#[handler]
impl ApiProvider {
    #[provides(for_type = ApiService1)]  fn client1(&self) -> Arc<ApiClient> { .. }
    #[provides(for_graph = ApiService3)] fn client3(&self) -> Arc<ApiClient> { .. }
    #[provides]                          fn default_client(&self) -> Arc<ApiClient> { .. }
}
```

Rust has no assignability, so "a `P` is being resolved" means a resolution frame whose requested key is
`P`, whose provider method returns `P`, or whose constructor builds `P` or a handler declaring
`implements(P)` (so `for_type = dyn Worker` matches every worker's dependencies).

### Filters

```rust
impl Filter for LogFilter {
    fn order(&self) -> i32 { 1 }  // lower = outermost
    async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        // before
        let out = next.pipe().await;
        // after
        out
    }
}
```

- Filters are resolved through the composer, so they can have constructor dependencies. You can also pass a
  configured instance: `FilterSpec::instance(..)`, or `#[filter(instance = Routes::scheme("trash"))]` on a
  method. A filter whose `Filter::required()` returns true is required when used as an instance.
- They can be declared on a method (`#[filter(F)]`), on a handler (`#[handler(filter(F))]`), or globally
  (`Setup::filter::<F>()`).
- `order = N` overrides `Filter::order`. The built-in filters use the `filter::stage` constants, Go's
  `FilterStage` values: `LOGGING` 10, `AUTHORIZATION` 30, `VALIDATION` 50 (`FILTER` is 0, and `Routes` runs
  at 9). Order your own filters relative to them, such as `stage::VALIDATION + 1`. A filter without an order
  runs inside all of these.
- `#[skip_filters]` drops every filter that isn't `required`.
- Besides `next.pipe()`, a filter can end with:
  - `next.pipe_with(composer)` (Go's `PipeComposer`): continue, with the remaining filters and the handler's
    dependencies and effects resolving through `composer`. `next.pipe_with(ctx.composer().with(value))`
    passes a value on, like Go's `next.Pipe(value)`;
  - `next.abort()`: the binding is treated as not handled, so the next one is tried;
  - `next.fail(error)`: the call fails.
- **Changing filters at runtime** (Go's `FilteredScope`). A handler names a `FilterSet` field with
  `filters_from`, and each call runs the filters the set holds at that moment:

  ```rust
  #[derive(Default)]
  struct Orders { filters: FilterSet }

  #[handler(single, filters_from = filters)]    // a tuple field works too: filters_from = 0
  impl Orders { .. }

  let audit = FilterSpec::instance(Audit::new());
  orders.filters.add(audit.clone());            // false if the set already has it
  orders.filters.remove(&audit);                // or clear()
  ```

  They behave like `#[handler(filter(..))]` filters. Clones share the set, so code outside the handler can
  keep one. The set belongs to the instance, so use it with `single` or registered handlers. A spec is the
  same filter as another when it names the same type, or is a clone of the same `FilterSpec::instance`.
- Filters apply to every policy except `Provides`.
- **Binding metadata** (Go's `Binding.Metadata()`, from struct tags). `#[meta(expr)]` under a role
  attribute attaches a value to that binding (repeatable); `#[handler(meta(expr))]` attaches one to every
  binding of the handler, constructor included, after each binding's own. Filters read it with
  `ctx.binding().metadata::<M>()` (the first `M`, the method's before the handler's) or
  `metadata_all::<M>()`; handler methods do the same through a `&HandleContext` parameter:

  ```rust
  #[handles]
  #[meta(Audit("ship"))]
  fn ship(cmd: &Ship) { .. }

  // in a filter
  if let Some(audit) = ctx.binding().metadata::<Audit>() { .. }
  ```
- **Per call** (Go's `UseFilters`, `DisableFilters`, `EnableFilters`): `ctx.use_filters([spec, ..])` adds
  filters to every binding the calls through that composer reach; `ctx.skip_filters()` skips every filter
  that isn't required, and `ctx.enable_filters()` runs them even on `#[skip_filters]` bindings. These are
  `FilterOptions` layers, so the most recently added setting wins. See
  [Per-call builders](#per-call-builders), which also covers interceptors (`ctx.intercept(..)`).

### Async

The core is async and doesn't depend on any particular runtime. Any handler, provider, constructor or
`#[init]` can be an `async fn`; plain `fn`s still work.

- **Using the results:** every `Composer` operation returns a `Send` future. Await it from tokio,
  async-std, smol and so on, or call `miruken::block_on` from synchronous code. `tests/tokio.rs` runs the
  core on tokio's multi-threaded runtime, including tasks that move between worker threads.
- **Dependencies:** those of one method, constructor or `#[init]` overlap (see
  [Dependency injection](#dependency-injection)). They share the caller's task; nothing is spawned.
- **Greedy calls:** the handlers of one call overlap in the same way, whether they are in layers, contexts or
  registered (see [Handlers and policies](#handlers-and-policies)), and so do the elements of `map_all`. A
  handler that blocks its thread instead of awaiting holds up the others.
- **Extension points:** `Filter`, `Dependency`, `Resolver`, `Effect`, `Batcher` and raw `Handler` are
  implemented with plain `async fn`s. The library boxes them internally, through private object-safe
  twins, where it needs trait objects.
- **Messages:** they must be `Send + Sync`, because handlers can hold them across `.await`.
- **Singles under concurrency:** a `single` is built once even when requested concurrently. Other callers
  wait asynchronously. If construction is cancelled or fails, the next caller retries. If two tasks (or two
  overlapping effects, dependencies or handlers of a greedy call) each build a cached instance (`single`, `scoped` or `rooted`) that needs the other's, they
  fail with `Error::Cycle` instead of waiting for each other forever.

### Lifestyles and contexts

```rust
#[handler(scoped)] impl UnitOfWork {}              // one per context
#[handler(rooted)] impl Settings {}                // one per context tree, kept in the root

let root = Setup::new()...build();                 // the root Context is a scope too
let request = root.child();                        // e.g. per HTTP request
request.store(RequestId(7));                       // visible to this context and its descendants
let log = request.require::<RequestLog>().await?;  // scoped, built from per-request data
request.add_handler(TenantProvider("acme"));       // handlers for this context and its descendants
request.end();                                     // or drop it: releases scoped instances, stored values and added handlers
```

- Lifestyles are transient (the default), `scoped` (one per `Context`), `rooted` (one per context tree,
  Go's `context.Rooted`) and `single` (one per application). Any two of `single`, `scoped` and `rooted`
  together is a compile error.
- **Rooted** instances are cached in the root context, whichever child resolves them first, so every child
  shares the root's instance. Ending a child keeps it; ending the root releases it. Write it as
  `#[handler(rooted)]`, `#[provides(rooted)]` or `#[constructor(rooted)]`, or `Binding::rooted()` by hand.
- **Handlers added to a context** (Go's `context.AddHandlers`): `ctx.add_handler(h)` or
  `ctx.add_shared_handler(arc)` adds a `#[handler]` instance whose bindings answer callbacks sent through
  that context and its descendants, never its parent or siblings, with the global filters applied. They
  are released when the context ends. `ctx.insert_handler(0, h)` puts one first, `ctx.remove_handler::<T>()`
  removes those of type `T` (child contexts stop seeing them too), and `ctx.handlers()` is the context's
  own `HandlerList`, shared, so changes through it apply to the context.
- **Which context comes first.** A callback goes to the nearest context first: its stored values, then its
  added handlers, then its parent's, and so on. What was registered with `Setup` belongs to the root, and comes
  before the values stored in the root and the handlers added to it (as in Go):

  | Sent through | Order |
  |---|---|
  | a child | the child's values and handlers, the registered handlers, the root's values and handlers |
  | the root | the registered handlers, the root's values and handlers |

  So a value stored in a child replaces a registered provider, and one stored in the root doesn't. To override what
  is registered, use a child, `Setup::with(v)`, a per-call layer (`ctx.with(v)`, `with_handler(h)`), or
  `root.insert_handler(0, h)`. The root's `handlers()` has an entry for the registered handlers
  (`HandlerInstance::is_registry`), which indexes count: `0` is before them and `1` right after. `reset` and `clear`
  keep it.
- **Captive dependencies are rejected.** A `single` that depends on a scoped or rooted instance, a stored
  value or a value from a handler added to a context, even indirectly through a transient, fails with
  `Error::Captive` naming both types. A `rooted` instance outlives every child, so it may not depend on a
  scoped instance (as in Go, even from the root), nor on a value stored in, or provided by a handler added
  to, any context but the root, nor on a per-call (`with`, stash) value; it fails with `Error::Captive {
  rooted: true, .. }`. It may depend on `single`, `rooted` and transient instances and on the root's own
  values. A `Lazy<T>` keeps the check: one held by a `single` (or `rooted` instance) fails the same way when
  forced.
- **Inactive contexts.** Resolving a `scoped` instance in a context that is ending (from an observer, say),
  or a `rooted` one while the root is ending, fails with `Error::ScopeInactive` (Go's
  `ErrScopeInactiveContext`), even if it was cached; other callbacks are still handled. An ended context
  rejects every callback with `Error::ContextEnded`.
- **Custom lifestyles** (Go's `LifestyleProvider`). Implement `LifestyleProvider`, whose `async fn
  get(&self, ctx: &HandleContext<'_>, create: Create<'_>) -> Result<Outcome, Error>` returns a cached
  outcome or awaits `create.create()` (the binding's filters and method) for a new one, and select it with
  `#[handler(lifestyle = L)]`, `#[provides(lifestyle = L)]` or `#[constructor(lifestyle = L)]` (`L:
  Default`), or `Binding::custom_lifestyle(l)`. Each binding gets its own `L`, so it can keep its cache in
  `self`; `ctx.key()` is the requested key and `ctx.composer()` the caller's. The binding's lifestyle is
  `Lifestyle::Custom`. Captive checks treat it as transient. `lifestyle = ..` conflicts with `single`,
  `scoped` and `rooted`.

  ```rust
  #[derive(Default)]
  struct PerThread(Mutex<HashMap<ThreadId, Outcome>>);

  impl LifestyleProvider for PerThread {
      async fn get(&self, _ctx: &HandleContext<'_>, create: Create<'_>) -> Result<Outcome, Error> {
          let id = thread::current().id();
          if let Some(outcome) = self.0.lock().unwrap().get(&id) {
              return Ok(outcome.clone());
          }
          let outcome = create.create().await?;
          if outcome.is_handled() {
              self.0.lock().unwrap().insert(id, outcome.clone());
          }
          Ok(outcome)
      }
  }

  #[handler(lifestyle = PerThread)]
  impl Buffer {}
  ```
- Ending a context ends its descendants, and later calls on them fail. A child created from an ended
  context starts ended.
- **State and end reasons** (Go's `State` and `End(reason)`). `ctx.state()` is `ContextState::Active`,
  `Ending` (its children are being ended) or `Ended`. `ctx.end_with(reason)` ends it for an `EndReason`
  (`Ended`, `AlreadyEnded`, `Unwound`, `Disposed` or `EndReason::custom(value)`, read back with
  `downcast_ref`); `end()` is `end_with(EndReason::Ended)`. Its children end first, most recent first, for
  `Unwound`, and `ctx.end_reason()` reports why it ended. Ending an ended context does nothing.
- **The tree** (Go's `Root`, `Children`, `Unwind`). `ctx.root()`, `ctx.parent()`, `ctx.children()` (live
  children in creation order) and `ctx.has_children()`. A parent holds its children weakly: a child that
  ended, or whose last clone was dropped, is no longer listed. `ctx.unwind()` ends every child and returns
  the context, still active; `ctx.unwind_to_root()` does that from the root and returns it. Two `Context`
  values are `==` when they are the same context.
- **Observers** (Go's `Observe`). `ctx.observe(observer)` registers a `ContextObserver`, whose
  `ending`, `ended`, `child_ending` and `child_ended` methods (each `(&self, ctx: &Context, reason:
  &EndReason)`, empty by default) hear about the context and its direct children; `observe_shared(arc)`
  takes one you keep to read back. For one event a closure will do: `ctx.on_ending(|ctx, reason| ..)`,
  `on_ended`, `on_child_ending`, `on_child_ended`. Each returns a `#[must_use]` `Subscription` that
  unsubscribes when dropped (`.detach()` keeps the observer until the context ends). Ending a context
  tells the parent's `child_ending` and its own `ending`, ends the children, then tells the parent's
  `child_ended` and its own `ended`, and releases its observers with its other contents. The methods run
  synchronously with no lock held; an ending context still handles callbacks. Observing an ending
  context calls `ending` at once with `EndReason::AlreadyEnded`; observing an ended one calls `ended`
  at once and keeps nothing.

  ```rust
  let request = root.child();
  request.on_ended(|_, reason| println!("request ended: {reason:?}")).detach();
  let _watch = root.on_child_ended(|child, _| println!("child ended: {child:?}"));
  ```
- **Deterministic disposal** (Go's `Disposable`). A type implementing `Disposable` (`fn dispose(&self)`)
  and declared `#[handler(scoped, disposable)]` (or `rooted`) is disposed when its context ends, before
  the cache is dropped: once, synchronously inside `end_with`, most recently created first, so an
  instance goes before the ones it was built from. Children end (and dispose) first. A context dropped
  without `end()` disposes its instances too. `disposable` also adds `implements(dyn Disposable)`, and
  `Binding::disposable::<T>()` does the same for a hand-written binding. Other lifestyles are not
  disposed. `ctx.dispose()` is `end_with(EndReason::Disposed)`, and `Context` is itself `Disposable`.

  ```rust
  #[handler(scoped, disposable)]
  impl Connection { .. }
  impl Disposable for Connection { fn dispose(&self) { self.close() } }
  ```
- **Contextual objects** (Go's `Contextual` and `ContextualBase`). A type embeds a `ContextualBase`
  and implements `Contextual` (`fn contextual(&self) -> &ContextualBase`); it gets `context()`,
  `set_context(Some(&ctx))` / `set_context(None)` (on an `Arc<Self>`) and `end_context()`. Setting a
  context puts the object first among that context's handlers, so it answers there and in descendants;
  clearing or moving it takes it out. `contextual().observe(observer)` registers a `ContextualObserver`
  whose `changing` (which may replace the new context) and `changed` methods hear each change, and
  returns a `Subscription`. Declared `#[handler(scoped, contextual)]` (or `rooted`), each cached instance
  is given its context on creation; a child then finds the parent's instance among the handlers, while
  `resolve_explicit::<T>()` (Go's `provides.Explicit`) builds the child's own. When the context ends it
  is disposed (with `disposable`) and its context is cleared. Clearing it by hand releases it from the
  cache (disposing it) so the next resolution builds another; moving it to another context panics. The
  object and its context hold each other until the context is cleared or ended.

  ```rust
  #[derive(Default)]
  struct Session { base: ContextualBase }
  #[handler(scoped, contextual)]
  impl Session {}
  impl Contextual for Session { fn contextual(&self) -> &ContextualBase { &self.base } }

  let session = root.require::<Session>().await?;   // session.context() == Some(root)
  root.end();                                        // session.context() == None
  ```
- **Traversal** (Go's `Traversing`). A type with a `parent()` and `children()` implements
  `Traversing` (it must also be `Clone + Eq + Hash + Debug`, equality meaning *the same node*) and gets
  `traverse(axis, visitor)` and `traverse_pre_order`, `traverse_post_order`, `traverse_level_order` and
  `traverse_reverse_level_order`. `TraversingAxis` has Go's 13 axes: `Itself` (Go's `TraverseSelf`),
  `Root`, `Child`, `Sibling`, `Ancestor`, `Descendant`, `DescendantReverse` and the `SelfOr..` forms,
  plus `SelfSiblingOrAncestor`; the default is `SelfOrAncestor`. The visitor is `FnMut(&T) ->
  ControlFlow<()>`: `Break` ends the whole walk, which still returns `Ok(())`. Reaching a node twice
  fails with `Error::TraversalCycle`. `Context` implements it (its live children), with the
  `Traversing` trait in scope:

  ```rust
  use std::ops::ControlFlow;
  use miruken::{Traversing, TraversingAxis};

  let mut contexts = Vec::new();
  root.traverse(TraversingAxis::SelfOrDescendant, |ctx| {
      contexts.push(ctx.clone());
      ControlFlow::Continue(())
  })?;
  ```

### Per-call builders

Go decorates a handler for one call with `miruken.BuildUp(h, builders...)`. Here each builder is a method on
`Composer` (and so on `Context`) that returns a new composer with one more **layer**; the context is
untouched, and a layer lives as long as the composer holding it:

```rust
ctx.with(TenantId(7))                                // a value for this call (Go's With)
    .with_handler(AuditHandler::default())           // tried before everything else (AddHandlers)
    .best_effort()                                   // nothing handling it is fine (BestEffort)
    .with_options(HttpOptions::new().timeout(t))     // options (Options)
    .command(&cmd)
    .await?;
```

- **Values and handlers.** `with(v)` / `with_shared(arc)` make a value resolvable as its type (a trait
  object through `with_shared`), ahead of the stash and stored values. `with_handler(h)` and
  `with_handlers([HandlerInstance::new(h), HandlerInstance::raw(raw), ..])` offer every callback to those
  handlers first. The most recently added layer comes first. Like stored values, they can't be injected
  into a `single` (`Error::Captive`). `Setup::with(v)` and `Setup::with_options(o)` add root layers that
  every call of the built context and its children sees.
- **Nested calls.** Handlers receive the composer the call came through, so the calls they make see the
  same values, handlers and options.
- **Handler lists.** A `HandlerList` (Go's `MutableHandlers`) is shared and mutable: `append`,
  `insert(index, h)`, `remove::<T>()`, `reset([..])`, `clear()`. `ctx.with_handler_list(list)` uses one as
  a layer, and changes show on the next call. A context's own added handlers are one too
  (`ctx.handlers()`); the root's has an entry for the registered ones (see Lifestyles and contexts).
- **Semantics** (Go's `CallWith`). `broadcast()` makes every call greedy, `best_effort()` makes a call
  nothing handles succeed (other failures are kept; a `request` with no answer still fails with
  `Error::NoResponse`, since there is no value to return: see the next point), and `notify()` is both, which is what `publish`
  uses. A best-effort call skips a handler that fails because nothing handled a message it sent in turn, and goes on.
  `call_with(Semantics::NONE.with_broadcast(false))` sets one explicitly; the most recently added
  layer's setting wins, and `semantics()` reports the result. Semantics apply to the whole call wherever
  the layer sits, and never to the nested calls its handlers make.
- **Requests without an answer.** `request_optional` sends a best-effort request and returns an `Option` (Go's
  `BestEffort` request returns a zero value). It needs no `best_effort()` layer, and `send_optional` is the same for
  `send`:

  ```rust
  let discount: Option<Discount> = ctx.request_optional(&GetDiscount(customer)).await?;
  ```

  It is `None` when nothing handles the request, or when a handler accepts it without a value. A handler that fails, or
  answers with another type, is still an error.
- **Options** (Go's `options.go`). A type implementing `Options` merges: `#[derive(Options)]` fills an
  `Option<T>` field that is `None`, appends a `Vec`, merges an `#[options(nested)]` field with its own
  `Options`, leaves an `#[options(skip)]` field alone, and fills any other field that equals its `Default`
  (Go fills zero values). `with_options(o)` adds a layer; `options::<T>()` merges every layer's `T`, the
  most recently added first (`None` if there is none), and `options_into(&mut t)` merges into a value that
  keeps what it sets. A `FromOptions<T>` parameter injects them (the binding doesn't apply without them;
  `Option<FromOptions<T>>` is `None` then):

  ```rust
  #[derive(Clone, Default, Options)]
  struct Retry { attempts: Option<u32>, codes: Vec<u16> }

  #[handles]
  async fn fetch(cmd: &Fetch, retry: FromOptions<Retry>) -> Result<Page, Error> { .. }

  ctx.with_options(Retry { attempts: Some(3), ..Default::default() }).request::<Page>(&fetch).await?;
  ```

  `HttpOptions` (`miruken-http`), `security::AuthorizeOptions` and `FilterOptions` are options.
- **Interceptors** (Go's `FilterFunc`). An `Interceptor` sees every callback sent through the composer,
  `Provides` included, before any layer below it: call `proceed.proceed(cb).await` to go on, or return a
  `HandleResult` to short-circuit. `ctx.intercept(i)` skips the nested calls made while handling (Go's
  `Composition`); `ctx.reentrant(i)` sees them too (Go's `Reentrant`).
- **Axis** (Go's `Axis(..)` and `SelfAxis`, `ChildAxis`, ..). By default a call sees the values stored in
  and the handlers added to its context and its ancestors. `ctx.axis(TraversingAxis::X)` sends it to the
  contexts on another axis instead (see Traversal above), each context's own stored values and added
  handlers in the axis's order, and then to the registered handlers once. A non-greedy call stops at the
  first context that handles it; a greedy one (`command_all`, `resolve_all`, `broadcast()`) visits them
  all. `ctx.handle_axis(axis, &mut cb, greedy)` is Go's `Context.HandleAxis`. As with semantics, the
  most recently added axis wins, and the nested calls handlers make go to self and ancestors again:

  ```rust
  use miruken::TraversingAxis;

  // Notify every open request context below the root.
  root.axis(TraversingAxis::SelfOrDescendant).notify().command(&ConfigChanged).await?;
  let all: Vec<Arc<Session>> = root.axis(TraversingAxis::Child).resolve_all().await?;
  ```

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
  `Error::TypeMismatch` naming the method and both types.
- A provider of the requested type, or of a declared upcast, is asked before an open provider, whatever
  the order of registration.
- Open providers never answer for their own handler type, and they are skipped while they are being
  constructed. A dependency loop that only appears because an open provider was being *tried* counts as
  "not handled". A genuine cycle is still reported.

### Custom policies, `Maps`, `Creates`

```rust
struct Validates;
impl Policy for Validates { const VARIANCE: Variance = Variance::Contravariant; }

#[policy(Validates)]
fn check(order: &Order) -> Result<(), String> { ... }

ctx.policy::<Validates>().command_all(&order).await?;
```

| Variance | Matched by | Method shape | `PolicyCall` methods |
|---|---|---|---|
| Contravariant | input type | `&Msg` first | `command`, `command_all`, `request`, `request_all` |
| Covariant | output type | no input, returns a value | `resolve`, `resolve_all`, `resolve_key` |
| Bivariant | (input, output) pair | input and return value (or a `&mut` target) | `request`, `request_all`, `request_to` |

- A method whose shape doesn't fit its policy's variance is a **compile-time** error. The error comes from
  a const assertion and points at `#[handler]`.
- A call that doesn't fit the policy, such as `command` on `Maps`, fails at runtime with
  `Error::WrongVariance`.
- Built-in policies:
  - `Maps` (Go's `maps`):
    - `ctx.map::<Dto>(&entity)` (Go's `maps.Out`) reaches `#[maps]` methods without a format;
    - `ctx.map_all::<Dto, _>(&entities)` maps each element (Go's `maps.All`). Mappings that wait overlap;
      results keep the order of the elements;
    - `ctx.map_into(&entity, &mut dto)` fills an existing value (Go's `maps.Into`): a `#[maps]` method
      with a `&mut Dto` parameter fills it in place, otherwise a method returning a `Dto` replaces it.
      The target goes to the first binding that takes it, so only one binding fills it;
    - **formats** (`miruken::maps::Format`, Go's `maps.Format`): `#[maps(to = "application/json")]` and
      `#[maps(from = "application/json")]` declare one, `ctx.map_to::<String>(&v, "application/json")`
      and `ctx.map_from::<Data>(&json, "application/json")` require one. The key is still the (source,
      target) pair, so the target type must match too. A format is a required constraint: a formatted
      method never answers a call without a format, and the reverse. Rules: `/hello` starts with,
      `world/` ends with, `/regex/` a pattern (`regex` feature), `*` every format in that direction
      (`//x//` is the plain name `/x/`). A call may use a rule as well. Params travel with the call
      (`Format::to("text/csv").param("sep", ";")`) and a method reads them, and the exact format, with
      `Format::requested(ctx)` from a `&HandleContext` parameter. An invalid format string fails with
      `Error::InvalidFormat`; `Format::to`/`Format::from` panic on one;

    ```rust
    #[maps(to = "/text")]                       // text/plain, text/csv, ..
    fn to_text(p: &Player, ctx: &HandleContext<'_>) -> String { .. }

    #[maps]
    fn fill(e: &Entity, data: &mut Data) { data.id = e.id; }

    let csv: String = ctx.map_to(&player, Format::to("text/csv").param("sep", ";")).await?;
    ctx.map_into(&entity, &mut data).await?;
    ```
  - `Creates` (Go's `creates`): `ctx.create::<Foo>()`, which always builds a fresh instance and isn't used
    for injection. `#[creates(key = "name")]` registers a factory by name instead, created with
    `ctx.create_key::<Foo>("name")` (Go's `creates.Key[Foo](h, "name")`). `key` may repeat: one method
    then answers several names (one binding each), reading the requested one from a `&HandleContext`
    parameter (`ctx.key()`). A policy method returning `Instance` (optionally in `Option`/`Result`)
    answers with a value of any type, like Go's `any` result; without a `key` it answers every key of its
    policy, as an open provider does.
- `ctx.request_all::<R>(&req)` (Go's `handles.RequestAll`) sends a request to every handler and collects
  every response in order; `ctx.policy::<P>().request_all` does the same under any contravariant or
  bivariant policy. Like Go, nothing handling it is `Error::NotHandled`; handlers that accept it without a
  value add nothing.
- Policies are isolated from each other: the same type can have `#[handles]` and `#[validates]` methods
  without interference.

### Effects and cascades

```rust
#[handles]
fn reserve(&self, cmd: &ReserveSeats) -> Effects<Reservation> {
    Effects::new(reservation)
        .commands(seats)              // cascade to the first handler (Go's cascade.Post)
        .publish(ReservationMade{..}) // cascade to every handler, or none (Go's cascade.Publish)
        .effect(SendEmail { .. })     // any custom Effect
}
```

- Effects run inside any filters, after the method returns a *handled* result. They're skipped for `None`, errors
  and not-handled results.
- **Order and overlap**, as in Go: effects start in order. One that finishes without waiting does so before the next
  starts; one that waits (on I/O, say) lets the next start, so effects that wait overlap. The callback waits for all
  of them. The messages of one cascade follow the same rule. If one effect needs another's outcome, make them one
  effect.
- If an effect fails without waiting, the ones after it don't start. Those already started finish, and then the
  callback fails with the first failure in order.
- An `Effect` receives the same `HandleContext` filters see, so it can resolve services.
- A failing effect fails the callback. A cascaded **command** that nothing handles is a **hard** error, so the
  original handler doesn't look unmatched. A published event that nothing handles is fine, as with `ctx.publish`.
  A publish (or another `best_effort()` call) skips a subscriber whose cascaded command nothing handles, and still
  reaches the others.
- `Cascade::publish(event)` adds an event to a cascade built by hand, next to its commands. `Cascade::greedy()` sends
  the *commands* to every handler, and still fails when there is none.
- Cascades go through the composer that handled the original callback. To send them somewhere else,
  build a `Cascade` and give it a composer (Go's `Cascade.WithHandler`):
  `Effects::none().effect(Cascade::new().command(cmd).with_handler(other.composer().clone()))`.
- `Cascade::with_constraint(Named::new("express"))` (Go's `Cascade.WithConstraints`) sends the cascade's commands and
  events only to bindings that satisfy the constraint. Call it again to require several. It adds to the constraints of
  a composer given to `with_handler`, and doesn't reach the handlers' own nested calls.
- **As one** (Go's `effect.Group`): `.effect(Group::new().effect(a).effect(b))`, or `.group([..])` for a
  collection. Unlike effects added one by one, a group starts all of its effects even if one fails at once. It waits
  for all of them, then fails with the first failure. `effect::ensure(e)` erases an effect's type, so a collection
  can mix them.
- **On another thread** (Go's `effect.Async`): `.effect(Async::new(WriteReport { .. }))` runs the effect on an
  `rt::Spawn` service. The call waits for it and fails if it does. Effects that wait overlap anyway; use `Async` for
  one that blocks its thread or computes for long, so it doesn't hold up the others.
- **In the background:** `.effect(Detached::new(SendEmail { .. }).on_error(|e| ..))` lets the call finish without
  waiting. Its failure can't fail the call: it goes to `on_error`, else to a `tracing` error (`logs` feature), else
  nowhere.
- `Async` and `Detached` need an `rt::Spawn` service: `Setup::install(rt::TokioSpawn)` (`tokio` feature), or your own
  `#[provides]` returning `Arc<dyn Spawn>`. Without one the call fails with `Error::NoSpawner`. Their `HandleContext`
  has no input, because a spawned effect can't borrow from the call, so put what it needs in the effect.
- An `Async` effect that panics fails the call with `api::Panicked`, and one its spawner drops with
  `Error::EffectDropped`. It stays in the call's batch, while a `Detached` one is outside any batch. Cancelling the
  call doesn't stop an effect that was already spawned.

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
- **Completion results** (what Go's `Batch` returns). `complete` returns the batcher's `type Output` (`()` for
  nothing). `ctx.batch_with_results(|batch| ..)` gives `(closure value, Vec<Instance>)`, with one result per
  batcher in the order they were first used: `results[0].get::<Vec<String>>()`.
  `batch_tagged_with_results` does the same for a tagged batch.
- `no_batch()` bypasses the batch.
- **Batchers that are also handlers** (Go's batchers implementing `Handle`): `composer.batch_handler::<B>()`
  works like `batcher::<B>()` for a `#[handler]` type `B` that is also a `Batcher`. From then on, callbacks
  sent through the batch (except resolutions) are offered to `B`'s `#[handles]` methods before the
  registered handlers; if `B` handles one and the call isn't greedy, nobody else sees it. Outside the batch,
  or through `no_batch()`, the registered handlers answer as usual.
- **Tags** (Go's `BatchTag`): `ctx.batch_tagged(["email"], |batch| ..)` batches only work whose tag is
  listed. A handler asks with `composer.batcher_tagged::<B>("email")`, which returns `None` when the batch
  has tags and the tag isn't one of them, so the handler handles the callback immediately. An untagged
  batch (`batch`) accepts every tag; `batcher::<B>()` ignores tags.
- **Deadlock guard:** awaiting a batched `Deferred` inside its own batch closure would wait forever. It
  fails with an error instead.
- `Deferred` implements `IntoFuture` rather than `Future`, so returning one from an async block doesn't
  trip clippy's deny-by-default `async_yields_async` lint.

### Validation

```rust
#[validates]
fn must_have_name(player: &Player, it: &Validation) {
    if player.first_name.is_empty() { it.add_error("FirstName", "\"First Name\" is required"); }
}

#[validates(group = "Recreational")]
fn ten_or_under(player: &Player, it: &Validation) { ... }

let outcome = ctx.validate(&player).await?;                          // groupless validators only
let outcome = ctx.validate_groups(&player, ["Recreational"]).await?; // only that group; "*" = every group
Setup::new()....filter_spec(validates::filter()).build();            // or filter_output()
```

- **Groups:** a validation that asks for groups runs only the validators in one of them, as in Go. `"*"` asks for
  every group, and still leaves out the validators without one. A validator in group `"*"` runs whichever groups
  are asked for. To run the validators without a group as well, validate twice and combine the outcomes with
  `Outcome::merge`.
- `validates::Outcome` keeps errors by path, such as `Company.Name`, `Players[0]` or `Players.0`. Its
  display format matches Go: `Company: (Name: ...); Name: ...`. When a field has both its own messages
  and nested errors, its own messages print first.
- A malformed path with an empty indexer, such as `Players[]`, panics, as in Go. Paths are written by
  validators, so this is a programming error.
- The filter validates each command's input before the handler runs, and with `filter_output()` the result
  as well. If validation fails, the request fails with `Error::Validation(outcome)`.

**Self-validating types.** A type can hold its own rules by implementing `ValidateMe`, and keep the outcome of
its validation by implementing `ValidationAware`:

```rust
#[derive(Implements)]
#[implements(dyn ValidationAware)]
struct CreateTeam { name: String, outcome: Mutex<Option<Outcome>> }

impl ValidateMe for CreateTeam {
    fn validate(&self, it: &Validation) {
        if self.name == "Breakaway" { it.add_error("Name", "\"Breakaway\" is a reserved name"); }
    }
}

impl ValidationAware for CreateTeam {
    fn set_validation_outcome(&self, outcome: Outcome) { /* store it in self.outcome */ }
}

Setup::new()
    .validate_me::<CreateTeam>()   // runs ValidateMe
    .implements::<CreateTeam>()    // declares ValidationAware (or Setup::discover())
    .filter_spec(validates::filter())
    .build();
```

- `validate_me::<T>()` runs alongside `T`'s `#[validates]` methods, after them. It has no group, so a validation that
  asks for groups skips it. For rules that belong to a group, call `validate` from a `#[validates(group = "..")]`
  method, and check `it.in_group("..")`.
- To cover every self-validating type with one validator, as Go's `OpenValidator` does, declare
  `dyn ValidateMe` on the types and write `#[validates] fn open(target: &dyn ValidateMe, it: &Validation)
  { target.validate(it) }`. Use one way or the other: with both, the rules run twice.
- The outcome is set by every validation (`validate`, `validate_groups`, the filter's input and output),
  valid or not, and before the handler runs. It isn't set when a validator fails with an error, or when the
  type doesn't declare `dyn ValidationAware`.

**Derived rules (`validator` and `garde` features).** Types that `#[derive(validator::Validate)]` or
`#[derive(garde::Validate)]` can be validated by registering an adapter per type (Rust can't discover the
trait at runtime):

```rust
#[derive(validator::Validate)]
struct Order {
    #[validate(length(min = 1))] name: String,
    #[validate(nested)] address: Address,
    #[validate(nested)] lines: Vec<Line>,
}

Setup::new()
    .install(validates::validator::register::<Order>()) // or validates::garde::register::<T>()
    .filter_spec(validates::filter())
    .build();
```

- The adapter is a raw `Handler` under the `Validates` policy, so it runs alongside `#[validates]` methods
  for the same type, with `ctx.validate` and the filter. It has no group, so `validate_groups` skips it, as in
  Go. Like Go's adapters, it returns `HANDLED_AND_STOP` when the value is invalid, so validators
  registered after it don't run then. Installed features come after the setup's own handlers: use
  `.raw(register::<Order>())` to put the adapter before `#[validates]` methods.
- Errors land at their paths: `name`, `address.city`, `lines[1].quantity`. `validator` errors use their
  `message`, falling back to their `code` (`length`, `range`, ..); struct-level (`schema`) errors are
  recorded on the struct itself (`""` at the top level). `garde` errors use garde's message and path.
- `garde` types are validated with `T::Context::default()`.

**Translated messages.** Both adapters take a `Translator`, which chooses the language or the wording of their
messages (Go's `UseTranslator`):

```rust
use miruken::validates::validator::{register, Translator};

struct German;

impl Translator for German {
    fn translate(&self, field: &str, error: &ValidationError) -> Option<String> {
        match &*error.code {
            "length" => Some(format!("mindestens {} Zeichen", error.params.get("min")?)),
            _ => None, // the error's own message, or its code
        }
    }
}

Setup::new().install(register::<Order>().translated_by(German))       // for one type
Setup::new().with_shared::<dyn Translator>(Arc::new(German))          // for the application
ctx.with_shared::<dyn Translator>(Arc::new(German)).send(&order)      // for one call
```

- A type's own translator comes first. Otherwise the adapter resolves one from the composer, so a layer can pick the
  language of one request, and a `#[provides]` method can choose it. If that provider fails, so does the validation.
- `validator`: `field` is the path the error lands at (`lines[1].quantity`, `""` for the struct itself). The
  translator is asked about every error, also one with a `message`.
- `garde`: `validates::garde::Translator` is garde's own trait, as `dyn garde::i18n::I18n + Send + Sync`. Register one
  with `with_shared::<Translator>(Arc::new(German))`. `I18n` has a method per rule and no default bodies: call
  `garde::i18n::DefaultI18n` for the rules to leave in English. It isn't told the field, and garde doesn't ask it
  about `custom` rules, which keep their own message.

### Logging (`logs` feature)

```rust
use miruken::{logs, Setup};

let ctx = Setup::new()
    .handler::<Orders>()
    .install(logs::Feature::new())                       // spans at INFO
    // .install(logs::Feature::new().level(tracing::Level::DEBUG))
    // .install(logs::Feature::new().verbosity(1))       // spans and events at DEBUG
    .build();
```

- Every `#[handles]` invocation runs inside a `miruken.handle` span (`logs::SPAN_NAME`) with the fields
  `handler` (the handler type name) and `callback` (the callback key). Spans of other policies (`provides`,
  `maps`, `validates`, ..) are not created.
- Inside the span the filter emits `debug!("handling")` before the handler, then `info!(duration_us,
  "completed")` or `error!(error = %e, duration_us, "failed")`. The level passed to `Feature::level` is the
  span's level; the events keep theirs.
- A handler's own `tracing` events nest inside the span.
- **`logs::Logger`** (Go's injected `logr.Logger`) is a dependency of any method or constructor, named after
  the handler that declares it:

  ```rust
  #[handles]
  fn ship(cmd: &Ship, logger: Logger) {
      logger.log("shipping");                               // INFO, with the target my_app::Orders
      logger.v(1).log(format_args!("order {}", cmd.id));    // DEBUG
      logger.span().in_scope(|| tracing::info!(cmd.id, "structured"));
  }
  ```

  The handler's type name is the events' `tracing` target, so a subscriber can filter by handler
  (`my_app::Orders=debug`). `logger.error(e, "message")` logs at `ERROR` whatever the verbosity. Events carry
  only a message; for structured fields use `tracing` macros inside `logger.span()`. `Logger` doesn't need the
  `Feature` installed, and `Logger::of::<T>()` makes one anywhere.
- **`logs::Verbosity(n)`** maps to levels: 0 is `INFO`, 1 `DEBUG`, 2 and up `TRACE`. As metadata
  (`#[meta(logs::Verbosity(2))]` on a method, `#[handler(meta(logs::Verbosity(2)))]` on a handler) it makes the
  filter's span and its "handling" and "completed" events at least that verbose, so busy handlers stay out of
  the log. `Feature::verbosity(n)` is the default for the others. "failed" always stays an `ERROR`.
- The filter (`logs::Emit`) runs at `stage::LOGGING` (`logs::FILTER_ORDER`), outside validation, so a
  command rejected by validation is logged as failed. Install a `tracing` subscriber (for example
  `tracing-subscriber`'s `fmt`) to see the output; without one the filter costs almost nothing.

### Configuration (`config` feature)

```rust
use miruken::config::{self, Load, Settings, ValueProvider};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Services { event_store_url: String, customer_url: String }

impl Settings for Services {}                      // or override `validate`

#[handler]
impl Gateway {
    #[handles]
    fn create(&self, _: &CreateCustomer,
              #[meta(config::Path("services"))] urls: Load<Services>) { /* urls.customer_url */ }
}

let ctx = Setup::new()
    .handler::<Gateway>()
    .install(config::Feature::new(ValueProvider::new(json!({ "services": { .. } }))))
    .build();
let urls = ctx.config::<Services>("services").await?;   // Arc<Services>, outside a handler
```

- A `Load<T>` parameter (or constructor parameter) loads `T: Settings` from the installed `Provider` and
  derefs to it. Without metadata it loads the root; `#[meta(config::Path("a.b"))]` loads a dotted path
  (`ValueProvider` takes array indices too, `databases.1.name`; `ConfigRsProvider` writes them
  `databases[1].name`); `#[meta(config::Flat)]` flattens the objects into dotted
  keys, so a struct can name nested values with `#[serde(rename = "services.customerUrl")]` (Go's
  `path:",flat"`).
- `Settings` is a `DeserializeOwned` type with an optional `validate(&self) -> Result<(), String>` (Go's
  `Validate()`). It is implemented for strings, numbers, `bool`, `serde_json::Value` and json maps, and
  for `Option`, `Vec`, `HashMap<String, _>` and `BTreeMap<String, _>` of settings.
- Loaded configurations are cached per type, path and flatness: every `Load<T>` of the same configuration
  shares one `Arc<T>`.
- **Failures:** a configuration that doesn't deserialize or validate fails with `Error::Config(msg)`
  (displayed as `config: msg`), a hard error that fails the handler. A path that doesn't exist reads as
  `null`, so it is also `Error::Config`, unless `T` accepts `null` (`Load<Option<T>>` gives `None`). It is
  not `Error::Unresolved`: a missing configuration is a deployment mistake that should surface, not make
  the binding silently not match. Only when the feature isn't installed is `Load<T>` unresolved (a soft
  error); `ctx.config` then fails with `Error::NotHandled`.
- `ctx.config::<T>(path)` and `ctx.config_flat::<T>(path)` load without a handler (`""` is the root), like
  Go's `provides.Type[T](h, &config.Load{Path: ..})`.
- Providers implement `config::Provider::get(path, flat) -> Result<serde_json::Value, Error>`.
  `ValueProvider` serves an in-memory json value.
- **`config-rs` feature:** `ConfigRsProvider::new(config)` serves a `config::Config` from the `config`
  crate (files, environment, ..), Go's `config/koanf`. It converts objects whose keys are all integers into
  arrays (`config::convert_slices`, Go's `ConvertSlices`), so `APP__DATABASES__0__NAME` loads into a `Vec`.
  The `config` crate lowercases environment keys, and reads environment values as strings unless
  `Environment::try_parsing(true)` is set.

### Security (`security` feature)

```rust
use miruken::security::{Authorizes, Required, Role, Subject};

#[handler]
impl TransferPolicy {
    #[policy(Authorizes)]
    fn can_transfer(t: &TransferFunds, subject: Arc<Subject>) -> bool {
        t.amount < 10_000 || subject.has_all(&[&Role::new("manager")])
    }
}

#[handler]
impl Account {
    #[handles]
    #[filter(instance = Required::new())]              // or Required::principals([Role::new("teller")])
    fn transfer(&self, t: &TransferFunds) -> Money { .. }

    #[handles]
    #[meta(Requires::roles(["teller"]))]               // checked by a global security::filter()
    fn close(&self, c: &CloseAccount) { .. }
}

let request = ctx.child();
request.store_shared(Arc::new(Subject::new().with_principal(Role::new("manager"))));
let granted = request.authorize(&TransferFunds { amount: 20_000 }).await?;   // true
let balance: Money = request.request(&TransferFunds { amount: 20_000 }).await?;
```

- **Subjects.** `Subject` holds distinct principals (`Arc<dyn Principal>`) and distinct credentials
  (`Instance`s compared by type and `PartialEq`), behind a mutex so it can be shared as `Arc<Subject>`.
  `authenticated()` is true once it has either. Principals are equal when they have the same concrete type
  and name; the standard ones are `Id`, `User`, `Email`, `Role`, `Group` and `Entitlement`, and any
  `Debug + Send + Sync` type can implement `Principal`. Helpers: `has_all`, `has_any`, `first::<P>()`,
  `find::<P>()`, `credential::<C>()`. `parse_principal("role:admin")` and
  `parse_principals("role:admin, group:ops")` read the standard kinds (and `scope` with the `jwt` feature) from
  text, failing with `Error::InvalidPrincipal`. `Subject::system()` is a shared, immutable subject whose only principal
  is `System`; mutating it panics.
- **Authorization.** `Authorizes` is a contravariant policy. `ctx.authorize(&action)` returns the answer
  of the first `#[policy(Authorizes)]` method (sync or `async`) for the action's type. When none answers
  (including when the method can't resolve a subject) the action is granted, unless `AuthorizeOptions {
  require_policy: true }` is passed to `authorize_with` or added as options (`ctx.with_options(..)` for
  one call, `Setup::with_options(..)` for all). An `AuthorizeOptions` stored in the context is still read,
  after the layers', for one release. `authorize_any(key, &dyn Any, options)` is the erased form.
  Constrained policies (Go's `authorizes.Access(h, action, "fast")`): declare
  `#[policy(Authorizes, named = "fast")]` and ask with `ctx.with_constraint(Named::new("fast"))
  .authorize(&action)`; only policy methods with a matching constraint answer.
- **The filter.** `security::Required` authorizes `#[handles]` callbacks at
  `stage::AUTHORIZATION` (`security::FILTER_ORDER`, between logging and validation) and is `required`, so `skip_filters` keeps
  it. Without a resolvable subject the binding is not handled; a subject with the `System` principal skips
  every check; otherwise the subject must have the filter's principals and those of every `Requires` in
  the binding's metadata (`#[meta(Requires::roles(["admin"]))]`, `Requires::principals([..])` or
  `Requires::parse("role:admin, group:ops")`, which panics on a bad literal when the handler is registered;
  Go's principal metadata), and the policy must grant the command, or it fails with `Error::AccessDenied { action }` (displayed as `access denied: "<type>"`).
  `.require_policy()` denies commands no policy answers. `security::filter()` is the global form for
  `Setup::filter_spec`: then every command needs a subject.
- **Login.** `security::login::Module` is an `async fn` trait (`login` / `logout` given the subject and the
  composer). Modules ask for input by sending `NameCallback` / `PasswordCallback` as commands; whatever
  handles them fills them in (`NameHandler` and `PasswordHandler` answer with fixed values).
  `ModuleEntry { module, options }`, `Flow(Vec<ModuleEntry>)` and `Configuration(BTreeMap<String, Flow>)`
  deserialize from json/config and `validate()` with `Error::Login`.
- **Login context.** `login::Context::new(flow)?` (or `Context::from_config("login.flow1")` with the `config`
  feature) runs a flow: `login(&composer)` creates each module by name on the first login, runs them in order
  on a new `Subject` (or the one given to `login_with`) and caches it; if a module fails, the ones that
  succeeded are logged out in reverse order and the error comes back as `Error::LoginFailed(cause)`
  (displayed `login failed: <cause>`). `logout(&composer)` runs every module's logout in order and forgets
  the subject; without a login it fails with `Error::Login`. A module is a `#[creates(key = "name")]` factory
  returning an `AnyModule`; it receives the entry's options as an `Arc<ModuleOptions>` parameter
  (`get_ignore_case("debug")`), a value layer added with `with` for the call that creates it, as Go does:

  ```rust
  #[handler]
  impl Modules {
      #[creates(key = "my")]
      fn my(options: Arc<ModuleOptions>) -> Result<AnyModule, Error> {
          Ok(AnyModule::new(MyLoginModule::new(options.get_ignore_case("debug"))))
      }
  }
  ```
- **Password.** `install(password::Feature)` adds the `login.pwd` module. It asks for a name and password,
  checks them against every provided `Arc<dyn password::Verifier>` and its `credentials` option
  (`{"user": "password"}` or `[{"username": .., "password": ..}]`), and adds a `User` principal and a
  `Password` credential. Wrong credentials leave the subject unauthenticated rather than failing, as in Go;
  no answer to the callbacks fails with `Error::Login("missing username")` / `"missing password"`.
  `Credentials` compares passwords in constant time for equal lengths.
- **JWT (`jwt` feature).** `install(jwt::Feature)` adds the `login.jwt` module. Its options are `issuer`,
  `audience` and `jwks` with `keys` (a JWK set's keys, e.g. `jwt::hmac_jwk(kid, secret)`) or `uri`. The
  token comes from the subject's `jwt::Token` credential or a `NameCallback`. The key is chosen by the
  token's `kid`, and only its algorithm family is accepted. `sub`, `scp`/`scope`, `email`, `role(s)`,
  `group(s)` and `entitlement(s)` claims become principals (`Id`, `jwt::Scope`, `Email`, ..) and the claims a
  `jwt::Claims` credential. A token that doesn't validate fails with `Error::Failed` wrapping the
  `jsonwebtoken` error (expired, not valid yet, wrong or missing issuer or audience, bad signature). `exp` and
  `nbf` are checked when present, with a minute of leeway. `LoginModule::new(key_set)` builds
  one by hand from any `jwt::KeySet`.
- **JWKS (`jwks` feature).** With `jwks.uri`, the module fetches the document through a `jwks::JwksCache`
  resolved from the composer (`install(jwks::Feature::new(cache))`) or the process-wide
  `JwksCache::shared()`. Documents are cached per url for an hour (`ttl`); an unknown `kid` refetches at most
  every five minutes (`refresh_limit`). Fetching needs a tokio runtime.

### The `api` package: messaging, stash, scheduling, routing

```rust
let ctx = Setup::new().install(api::Feature).handler::<Quotes>().build();

let quote: Quote = ctx.send(&GetQuote("MSFT")).await?;  // Go's api.Send
let quote: Option<Quote> = ctx.send_optional(&GetQuote("?")).await?;  // None without an answer
ctx.post(&Launch { .. }).await?;                         // api.Post
ctx.publish(&MissileTracked { .. }).await?;              // api.Publish (nobody listening is fine)

// Untyped messages and batches (Go's []any + either results)
let responses = ctx.concurrent([Message::new(GetQuote("A")), Message::new(GetQuote("B"))]).await?;
let responses = ctx.sequential(requests).await?;         // stops after the first failure
// each response: Result<Instance, Error>; responses[0]?.get::<Quote>()

ctx.stash().put(Order::new(1));                           // the nearest stash
ctx.stash().put_key("old", Order::new(2));                // by name: #[key("old")] old: Arc<Order>
let reply = ctx.send_routed(&Routed::new(GetQuote("A"), "pass-through")).await?.await?;
```

- These are methods on `Composer` (and so on `Context`). Unlike the core `command`/`request`, `post`, `send`,
  `send_optional` and `publish` give each call a fresh **stash** and turn handler panics into errors such as
  `send: panic: launch misfire`. `Setup::install(api::Feature)` registers the scheduler and the
  pass-through router; `Feature` is a small trait for reusable setup bundles.
- **Stash:** `ctx.stash()` returns a handle with `put/put_shared/get/get_or_put/get_or_put_with/hide/remove`.
  Values stashed during a call, for
  example by a filter, are visible to that call's handlers and are **injected as dependencies**. Lookups
  fall back to enclosing stashes and then to the `Context`, which acts as the root stash.
  The `*_key` methods (`put_key/put_key_shared/get_key/get_or_put_key/get_or_put_key_with/hide_key/remove_key`)
  do the same under a name, or any other `Key`, so a stash can hold several values of one type; a
  `#[key("name")]` parameter receives a named one. `get_key::<T>` is `None` when the value isn't a `T`.
- **Scheduling:** `ConcurrentBatch`, `SequentialBatch` and `Published` messages are run by the
  `Scheduler`. Concurrent requests are interleaved on the current task, so no executor is needed.
- **Routing:** `Routed::new(msg, "trash")` wraps a message for a route. Handlers declare their schemes
  with the always-required `Routes` filter. `"pass-through"` sends the message back into the same handler
  graph. Sending a `Routed` answers with a `Deferred<Instance>`; use `ctx.send_routed(..)` and then await it.
- **Routing inside a batch:** routed messages are grouped per route and sent as one `ConcurrentBatch` each
  when the batch completes. Each `Deferred` then settles with its own response or error. A route that gives
  no per-message responses settles them with `Error::MissingResponse`. With `batch_with_results`, the
  router's result is a `Vec<RouteReply { uri, responses }>`, one per route.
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
let items: Vec<Instance> = Json::new(&ctx).decode_slice_many_any(bytes).await?;  // Go's []any
```

- This is a port of Go's `api/json` and `api/json/stdjson` on serde. Types derive `Serialize`/`Deserialize`;
  use serde attributes such as `rename_all = "PascalCase"` for Go-style field names.
- **Html.** `Json::new(&ctx).escape_html(true)` writes `<`, `>`, `&`, U+2028 and U+2029 as `\u003c`, `\u003e`,
  `\u0026`, `\u2028` and `\u2029`, for json that goes into an html page. Go does so unless told not to; both
  forms decode alike.
- **Miruken stays in the loop:**
  - a `#[maps(to = "application/json")]` method for a type overrides its serialization;
  - `#[maps(to = "type:info")]` methods, or ones for a custom format chosen with `type_info_format`,
    return `TypeFieldInfo` to override type ids (for example .NET-style `$type`).
- **Polymorphism:**
  - objects get `"@type"` first;
  - arrays become `{"@type": "[]id", "@values": [..]}`; a `Vec<json::Any>` is Go's `[]interface {}`;
  - primitives stay plain;
  - decoding accepts `@type`/`$type` and `@values`/`$values`, and rejects unknown type ids;
  - `decode_slice_many_any` decodes an array of untyped values (Go's `[]any`), plain or wrapped as
    `{"@type": "[]id", "@values": [..]}`. Each element is typed by its own discriminator; elements without
    one take the wrapper's element type when it is registered, and otherwise stay `serde_json::Value`.
  - a wrapped `[]interface {}` decodes as a `Vec<json::Any>` wherever its type comes from the json: a message, an
    answer, an element of a batch, `decode_slice_any`, a `json::Any` field. See
    [Lists of several types](#lists-of-several-types). `decode_slice_any` gives a `serde_json::Value` for a plain array.
- **The type registry** comes from `json::Feature`. `register::<T>(id)` also registers `Vec<T>` as
  `"[]id"`. Go's primitive ids (`int`, `int8`, `float64`, `string`, `[]string`, `interface {}`, ..) are
  built in.
- **Type ids from handlers** (Go's `GoPolymorphism` resolving names through `creates.It`): when a payload
  names an id the registry lacks, decoding asks `ctx.create_key::<json::JsonType>(id)` first, so a
  `#[creates(key = "game.Player")] fn player() -> JsonType { JsonType::of::<Player>() }` supplies it.
  `"[]id"` and Go's pointer names `"*id"` ask for `"id"`; ids nothing creates (or a `#[creates]` under the
  id that answers something else) still fail with `JsonError::UnknownTypeId`. This covers every decoding
  entry point (`decode_slice`, `decode_slice_any`, `decode_slice_many_any`, messages, errors, nested
  `json::Any` fields); encoding writes registered ids only.
- **Go wire format for the api types**, so Rust and Go services can exchange messages:
  - `Message` ↔ `{"payload": ..}`, with `null` for `()`;
  - `ConcurrentBatch` ↔ `json.Concurrent`, `SequentialBatch` ↔ `json.Sequential`,
    `Published` ↔ `api.Published`;
  - `ScheduledResult` ↔ `stdjson.ScheduledResult`, as `[{"left": bool, "value": ..}]`;
  - errors ↔ `json.Error {"Message"}`, validation outcomes ↔ `json.Outcome
    [{"PropertyName","Errors","Nested"}]`. Decoded errors come back as `Error::Validation` or a failed
    `JsonError`.
- **`null` from Go.** Go writes a nil slice or map as `null`, which a `Vec` or a map refuses, and serde's `default`
  covers a missing field only. Give the fields that a Go service fills both:

  ```rust
  #[serde(default, deserialize_with = "json::null_default")]
  players: Vec<PlayerData>,       // missing, null or a list
  ```

  It works for any `T: Default`. It is chosen per field because `null` means something in others, such as an `Option`
  or a `json::Any`.
- **`Timespan(Duration)`** (Go's `miruken.Timespan`) is a json string such as `"00:01:30.250000"`, with days
  in front when there are any (`"1.02:00:00.000000"`). `Display` and `FromStr` use the same format and need
  no feature; `{:.0}` to `{:.9}` set the fraction digits. Json keeps microseconds.
- **Nested polymorphic fields** (Go's `any` and interface-typed fields):

  ```rust
  trait Shape: AsAny { fn area(&self) -> f64; }      // AsAny lets Poly<dyn Shape> find the concrete type

  #[derive(Serialize, Deserialize)]
  struct Envelope {
      id: u32,
      body: json::Any,                // any registered type: {"@type":"test.TeamData",..}
      items: Vec<json::Any>,
      team: Poly<TeamData>,           // must be a test.TeamData (or an alias of its id)
      shapes: Vec<Poly<dyn Shape>>,   // any registered type with a cast to dyn Shape
  }

  json::Feature::new()
      .register::<TeamData>("test.TeamData")
      .register::<Circle>("geo.Circle")
      .implements(|c: Arc<Circle>| -> Arc<dyn Shape> { c })
  ```

  - `json::Any(Instance)` encodes its value with the registered id and decodes whatever the discriminator
    names; `()` is `null`, and json without a discriminator (primitives included) decodes as a
    `serde_json::Value`, as `decode_slice_any` does.
  - `Poly<T>(Arc<T>)` derefs to `T`. For a concrete `T` the discriminator is required and must name `T`
    (`JsonError::WrongTypeId` names both ids). For `dyn Trait`, the trait needs `AsAny` as a supertrait
    (encoding looks up the concrete type through it), and each implementation is registered with
    `Feature::implements(cast)`; a registered type without the cast is `JsonError::NotImplemented`.
    `Vec<Poly<dyn Shape>>` and `Option<Poly<dyn Shape>>` work through serde's own impls.
  - These fields reach the registry through a thread-local that `Json` (and the api codec) set for the span
    of each synchronous serde call. Plain `serde_json::to_string` on them fails with
    `JsonError::NoRegistry`. Errors inside them come back as the `Error::Json` variant, not as text.
  - Nested values use the registry's serde encoding and the default `@type`/`@values` names: `#[maps]`
    overrides (`application/json`, `type:info`) apply to the top-level value only. `camel_case` leaves
    `@type`/`$type` keys alone.

#### Lists of several types

A message or an answer that is a `Vec<json::Any>` is Go's `[]any`. Each element is written with its own type, and is
read as that type on the other side:

```rust
#[handles]
fn recent(_: &GetRecent) -> Vec<json::Any> {
    vec![json::Any::new(team), json::Any::new(player), json::Any::new(5_i64)]
}

let answer = client.send_routed(&Routed::new(GetRecent {}, url)).await?.await?;
let items = answer.get::<Vec<json::Any>>().unwrap();
let team = items[0].get::<TeamData>();       // Some
let five = items[2].get::<Value>();          // a primitive names no type
```

- An element without a type is a `serde_json::Value` inside its `json::Any`, and `null` is `()`. A type id that isn't
  registered fails with `JsonError::UnknownTypeId`.
- A `Vec<serde_json::Value>` is written as `[]interface {}` too, and arrives as a `Vec<json::Any>`. So a handler of such
  messages from the wire takes a `&Vec<json::Any>`.
- Avoid two things when miruken-go is the reader: a `null` element, which makes its decoder panic, and a list inside a
  list, which it decodes as a list that contains itself.

### Content and multipart (`api::content`, `content` feature)

```rust
use miruken::api::content::{read_multipart, write_multipart, Content, Part, PartContainer};
use miruken::api::json::Json;

let container = PartContainer::write_builder()          // multipart/form-data; boundary=<random>
    .main_part(Part::builder().media_type("application/json").body(CreateAvatar { .. }).build()?)
    .add_part("photo", Part::builder().media_type("image/png").filename("me.png").body(png).build()?)
    .build()?;
let (content_type, body) = write_multipart(&container, &Json::new(&ctx)).await?;

let read = read_multipart(&content_type, body, &Json::new(&ctx)).await?;
let avatar = read.body().and_then(|b| b.get::<CreateAvatar>());   // the main part's body
let photo = &read.parts()["photo"][0];                              // body: Vec<u8>
```

- **Content.** `Content` gives a media type, `Metadata` (a `BTreeMap<String, serde_json::Value>` of headers;
  arrays for repeated headers) and an optional `Instance` body. `Part` adds a file name (directories are
  stripped); `PartContainer` holds parts by key, sorted, around an optional main part, and its body is the
  main part's. Builders return `Result` from `build()` instead of panicking: `Part::builder()`,
  `PartContainer::read_builder()` and `write_builder()`, which defaults to `multipart/form-data`, adds the
  `multipart/` prefix to `mixed`, `related`, .. and adds a random 60-hex-digit boundary when none is given.
- **Media types.** `parse_media_type` returns a `mime::Mime`; `format_media_type(type, params)` lowercases,
  sorts the parameters and quotes values that need it; `is_json` accepts `application/json` and `+json`.
  `new_header(&metadata)` and `canonical_header_key` turn metadata into headers. Failures are
  `Error::Content`.
- **Writing.** `write_multipart` returns the `Content-Type` and the body. The main part goes first under the
  `start` parameter (default `main`). Form-data parts get a `Content-Disposition` with the key and file name;
  other multipart types a `Content-Id` and `Content-Filename`. Byte and string bodies are written as they
  are; json parts are encoded through `Json` (`to_vec_any`, so with type info; a `serde_json::Value` as it
  is), and others by the `#[maps(to = "x/y")]` method from a `Message` to `Vec<u8>` for their media type.
- **Mapping.** `MultipartMapper`, installed by `api::Feature`, does both as `#[maps]` methods between
  `Vec<u8>` and a `Message` holding a `PartContainer` (or the container itself), for the `multipart/*`
  formats. `media_type_format("multipart/mixed; boundary=xyz", Direction::To)` makes the `Format`: its
  `boundary` param is required, and it decides the subtype whatever the container says.
- **Reading.** `read_multipart(content_type, bytes, &json)` parses with `multer`. The main part is the
  `start` one, or the first; a json main part is decoded with `decode_slice_any`, another by the
  `#[maps(from = "x/y")]` method from `Vec<u8>` to a `Message` for its media type. Without one, and in the
  other parts, the body stays a `Vec<u8>`. Keys come from the form name, `Content-Id`, or are generated.

### HTTP (`miruken-http` crate)

```rust
fn feature() -> miruken_http::Feature {
    miruken_http::Feature::new()               // wraps a json::Feature (also api::Feature)
        .register::<GetQuote>("test.GetQuote")
        .register::<StockQuote>("test.StockQuote")
}

// Server: POST /process and POST /publish
let server = Setup::new().install(feature()).handler::<Quotes>().build();
miruken_http::serve(server, ServerConfig::new().addr("127.0.0.1:8080")).await?;

// Client: Routed messages with an http(s) route
let client = Setup::new()
    .install(feature())
    .with_options(HttpOptions::new().timeout(Duration::from_secs(5)))   // optional
    .build();
let routed = Routed::new(GetQuote { symbol: "MSFT".into() }, "http://quotes.example");
let quote = client.send_routed(&routed).await?.await?;   // POST http://quotes.example/process
client.publish(&routed).await?;                            // POST http://quotes.example/publish
```

- **The crate.** The http layer is a separate workspace crate, so `miruken` stays runtime-agnostic. It
  needs tokio. `miruken_http::Feature` installs json support (register message and response types on it,
  or pass a `json::Feature` to `Feature::with_json`), the `StatusCodeMapper` and the `HttpRouter`. A
  context has one json feature, so a `json::Feature` the application installs itself replaces this one's,
  registered types included.
- **Server.** `router(ctx)` is an axum `Router` with `POST /process` (send: request/response) and
  `POST /publish` (publish to every handler; none is fine), and the same under `/process/..` and
  `/publish/..`. In json, the body is Go's envelope `{"payload": {"@type": .., ..}}`. The answer is
  `{"payload": <response with type info>}`, with `null` for a `()` response and for publish. A missing
  `Content-Type` is 400, one nothing maps messages from is 415, and other methods are 405.
- **Serving.** `serve(ctx, ServerConfig)` listens until `ctx` ends: `app(&ctx)`, which is `router(ctx)` behind
  the `Authentication` installed as a feature (if any) and a `request_scope`, in a `Server`. To add routes, pass
  the router to `Server::bind(app, config)`, then `.until_ended(&ctx)` or `.until(future)`, and `.run()`; requests
  being handled finish first. `ServerConfig` has Go's timeouts and defaults: 1 s for the headers and for the
  whole request, **2 s for handling it and writing the response**, 30 s idle, and 8 KiB of headers (431 above).
  A handler that takes longer is dropped and answered 503, so raise `write_timeout` for slow ones (`None` waits
  forever). Http/1.1 without TLS, as in Go. `axum::serve(listener, router)` still works, without the timeouts.
- **Formats.** Bodies are mapped through miruken: a request by its `Content-Type` with a `#[maps(from = "x/y")]`
  method from `&Vec<u8>` to `Message`, a response by `Accept` (with `q`, `type/*` and `*/*`; json by default)
  with a `#[maps(to = "x/y")]` method from `&Message` to `Vec<u8>`. `application/json` and `multipart/*` are built
  in; write such methods to add a format. A response nothing maps is 406 (the handler has run by then, as in
  Go). Errors are always json.
- **Multipart and content.** The main part of a `multipart/*` request is the message (with its `@type`); its
  handler takes the files as an `Arc<PartContainer>` (or `Arc<dyn Content>`) parameter. A handler returning a
  `Part` answers with its media type, its metadata as headers and its bytes: a download. One returning a
  `PartContainer` answers multipart.
- **Errors.** Failures answer `{"payload": <error>}` with Go's surrogates: `json.Outcome` for
  `Error::Validation`, `json.Error {"Message"}` for the rest (`Json::encode_error_message`). The status
  code is mapped through miruken: `ctx.map_to::<u16>(&error, "http:status-code")`, answered by
  `#[maps(to = "http:status-code")] fn status(e: &Error) -> Option<u16>` methods. The built-in
  `StatusCodeMapper` gives 404 for `NotHandled`, 400 for an unknown type id, a body that isn't the envelope
  and malformed json, and 422 for validation; anything no mapper answers is 500 (handler panics too).
  Return `None` for errors a mapper doesn't know so the next one is asked. Mappers of `&Error` are asked in
  registration order, and the application's handlers come before a feature's: to override a built-in code,
  register a mapper on the `Setup` (or `insert_handler(0, ..)` it in the context). A mapper of `&dyn Any` is asked after the
  `&Error` ones, the built-in one included.
- **Client.** `HttpRouter` handles `Routed` messages whose scheme is `http` or `https`. A sent message is
  posted to `<route>/process`, a published one to `<route>/publish`; `HttpOptions` changes the paths and the
  timeout (default 30 s). They are [options](#per-call-builders): `ctx.with_options(..)` per call,
  `Setup::with_options(..)` for every call; their pipelines append, the most recently added first. Options
  stored in the context are still read, after the layers', for one release. Inside `ctx.batch(..)` routed messages are grouped per
  route into one `ConcurrentBatch`, posted to `/process`, as for every route. Responses: 2xx decodes the
  payload (no payload is `()`); 415 is `Error::NotHandled`; other statuses decode the error payload into
  `Error::Validation` or `Error::Failed(RemoteError)`, or `Error::Failed(HttpError { status, body })` when
  the body isn't one. Outside a batch a failure is returned by `send_routed` itself, inside one by the
  `Deferred`.
  `HttpOptions::format("x/y")` sends another mapped format. A `PartContainer` message is sent as multipart, a
  `Part` as the main part of one (not inside a batch, which is json).
- **Client policies.** `HttpOptions::new().policy(p)` appends an `HttpPolicy` to the pipeline every
  request goes through, in order (Go's `http.Pipeline`). A policy is an `async fn apply(&self, request:
  reqwest::Request, next: PolicyNext<'_>) -> Result<reqwest::Response, Error>`: change the request and
  call `next.run(request)`, look at the response, or answer without sending. `next.composer()` is the
  routing composer. Built in: `BasicAuth::new(user, password)` and `WithClient(reqwest::Client)` (the rest
  of the pipeline sends through that client).
- **Request contexts.** `router.layer(request_scope(ctx))` gives every request a child of `ctx` that
  stores the request's `http::request::Parts` and is ended after the response.
  Axum handlers take it with the `RequestContext` extractor (`Option<RequestContext>` when optional) and
  resolve services from it, `scoped` ones once per request. `router(ctx)` sends messages through the
  request context when there is one, so message handlers can take `Arc<Parts>` or a stored `Subject`.
- **Handlers and middleware** (Go's `httpsrv.H`, `M`, `Use` and `Pipe`). A type that implements `HttpHandler`
  (`async fn serve(&self, request, &Composer) -> Response`) and is registered like any handler is routed with
  `get(miruken_http::handler::<T>())`: it's resolved per request, with injection and its lifestyle. An
  `HttpMiddleware` (`async fn call(&self, request, &Composer, next)`) is layered with `middleware::<M>()`;
  `next.run(request)` goes on, and `next.run_with(request, composer)` goes on with another composer, which
  everything after it sees, messages included. `.with(value)` on either gives its constructor an option.
  `Pipeline::new().with(a).with(b)` is several middleware in one layer, instances and functions included, and
  `use_(ctx, handler, pipeline)` a service without a router. Plain axum handlers take any dependency with the
  `Inject<D>` extractor. All need a `request_scope` layer (`use_` brings its own); without one, or when
  resolving fails, the answer is 500.
- **Authentication** (`security` feature). `Authentication::flow(flow).basic()` (or `.bearer()`,
  `.basic_in_realm(..)`, `.with_flow(other).bearer()`, `.required()`) is a layer that logs the request in
  with a login flow, inside a `request_scope` layer (`router.layer(auth).layer(request_scope(ctx))`).
  Basic answers the flow's name and password callbacks (`login.pwd`); Bearer answers the name callback
  with the token (`login.jwt`). An authenticated subject is stored as `Arc<Subject>` in the request
  context and logged out after the response; a failed login or unreadable credentials answer 401 with a
  `WWW-Authenticate` challenge (`error_description` says why); otherwise the request goes on with an
  anonymous `Subject`, unless authentication is required (401). With the feature, `StatusCodeMapper`
  maps `Error::AccessDenied` to 401 for a missing or unauthenticated subject and 403 for an
  authenticated one. Installed with `Setup::install`, it is the authentication of `serve` and `app`; it is
  also an `HttpMiddleware`. `Authentication::flow_alias("login.flow1")` and `.with_flow_alias(..)` take the flow
  from the configuration (`config::Feature`) instead; a missing or invalid one answers 500.
- **OpenAPI** (`openapi` feature). Install an `ApiSchema`, then merge `docs_router(ctx)` with `router(ctx)` or
  `app(&ctx)`: `GET /openapi.json` is an OpenAPI 3.1 document (`ApiSchema::openapi(&ctx)` builds it) and
  `GET /docs` is Swagger UI. They are not behind the authentication of `app`.
  - It documents the message of every `#[handles]` method that implements `schemars::JsonSchema` and has a json
    id, with its response. A message without either is left out silently. `.register::<Req, Res>(id)` (`()` for no
    response) adds one the macro can't see, such as one for a raw handler, or corrects one whose handler
    returns an `Instance`. `.register_example(value)` adds an example to the messages or responses of its type;
    one that matches none fails the setup.
  - Each message has its operation, `/process/<name>`, named by the last part of its id. `/process` takes a
    `oneOf` of all of them and answers a `oneOf` of the responses; `/publish` answers `{}`. The error responses
    have the `json.Error`/`json.Outcome` surrogates and the `StatusCodeMapper` codes (400, 404, 415, 422, 500;
    401 and 403 with `security`).
  - `servers` starts with the url the document was asked at (`Host`, `X-Forwarded-Proto`, the prefix it is nested
    under). `.base(json!({..}))` merges anything else in: the license, the contact, tags, more servers.
    `.component::<T>()` adds a schema no message uses.
  - `.config(Config::new().authorization_url(..).token_url(..).client_id(..).scope(name, description))` documents
    OAuth (or `open_id_connect_url`) as security schemes and lets Swagger UI sign in, with PKCE. Register
    `<url>/docs/oauth2-redirect.html` as the client's redirect url.
  - Swagger UI comes from a CDN, or with the `swagger-ui` feature from the binary.

```rust
#[handles]
fn quote(get: &GetQuote) -> StockQuote { .. }           // GetQuote, StockQuote: JsonSchema

let schema = ApiSchema::new()
    .title("Quotes")
    .register_example(GetQuote { symbol: "MSFT".into() });
let ctx = Setup::new().install(feature()).install(schema).handler::<quote>().build();
let app = miruken_http::app(&ctx).await?.merge(docs_router(ctx));
```

### Setup and features

`Setup` collects handlers, filters, values and options, then builds the root context. A `Feature` is a
reusable bundle of registrations:

```rust
struct Storage;

impl Feature for Storage {
    fn install(self, setup: Setup) -> Setup {
        setup.handler::<Store>().after_install(|ctx| { /* the context is built */ Ok(()) })
    }
    fn depends_on(&self) -> Vec<Box<dyn DynFeature>> {
        vec![Box::new(Database { connections: 1 })]
    }
}

let ctx = Setup::new()
    .install(Storage)
    .install(Database { connections: 20 })                 // replaces Storage's default
    .install(|setup: Setup| setup.handler::<Audit>())      // a closure is a feature
    .install((api::Feature, logs::Feature::new()))         // so is a tuple, or a Vec of features
    .start().await?;                                       // or .try_build()?, or .build()
..
ctx.shutdown().await?;
```

- **Order.** `install` queues the feature. Features are installed when the context is built: first the
  queued ones, in order, then their dependencies, then the dependencies of those. So **what is registered on
  the `Setup` itself always comes before what features register**, wherever `install` was called.
- **Once.** Of the features with the same `Feature::tag()` (by default, their type) only the first is
  installed. A feature the application installs is queued before any dependency, so it replaces the
  dependency of the same type. A dropped duplicate's dependencies aren't installed. Closures, tuples and
  `Vec`s have no tag and always install; their members are still checked.
- **Errors.** A feature that can't install calls `setup.fail(error)`. `try_build()` returns the errors, joined
  in `Error::Multiple` if there are several; `build()` panics on them.
- **After install.** `setup.after_install(|ctx| ..)` runs a hook with the built context. Hooks run even when a
  feature failed, and their errors join the features'. A failed setup ends its context.
- **Bootstrap.** A `Bootstrap` does work when the application starts and stops:

  ```rust
  #[handler(implements(dyn DynBootstrap))]
  impl Server { #[constructor] fn new(config: Load<ServerConfig>) -> Self { .. } }

  impl Bootstrap for Server {
      async fn startup(&self, ctx: &Context) -> Result<(), Error> { .. }
      async fn shutdown(&self) -> Result<(), Error> { .. }
  }
  ```

  Register it as a handler, as here, when it has dependencies, or add a value with `Setup::bootstrap(b)`.
  `Setup::start().await` builds the context and runs every startup concurrently. If one fails, the ones that
  had started are shut down, the context is ended and the errors are returned. `build` and `try_build` don't
  run bootstraps.
- **Shutdown.** `ctx.shutdown().await` runs the shutdowns concurrently, starting with the last bootstrap, then
  ends the root context, also when called on a child. The context still handles callbacks until they finish.
  `end()` on the root shuts the bootstraps down too, but it is synchronous: it hands the work to the
  installed `rt::Spawn` service without waiting, or, if there is none, blocks while a separate thread does it.
  Its failures only reach the `logs` feature, so prefer `shutdown()`. Dropping the context runs nothing.
- **Timeouts.** `.with_options(BootstrapOptions::new().startup_timeout(d).shutdown_timeout(d))` limits all the
  startups, or all the shutdowns, together; the error is `Error::Timeout`. There is no limit by default.

### Hand-written handlers and discovery

- `impl Handler for X` gives you full control over dispatch, like Go's `Handle(callback, greedy, composer)`.
  Register it with `Setup::raw(X)`.
- **Sending any callback.** `Composer::handle(&mut cb, greedy)` is the low-level entry point the typed
  methods are built on. Build the callback with `Callback::builder(PolicyRef::of::<P>(), key)` and
  `.input(&v)` (or `.input_any`), `.many()`, `.named(..)`, `.group(..)`, `.attach(&a)`, then `.build()`;
  the shorthands `Callback::handles(&v)`, `Callback::provides(key)` and `Callback::new(policy, key)` remain.
  Read the answers with `result::<T>()` (the first, Go's `Result(false)`), `results_of::<T>()` (every `T`,
  Go's `Result(true)`), `results()` and `result_count()`. A hand-written handler adds results with
  `respond(instance)` (Go's `AddResult`) or `receive(outcome)` (Go's `ReceiveResult`: a `Many` outcome keeps
  only its first value unless the callback is `many`; `Unit` counts as handled only for commands).
  In a greedy call handlers answer their own copies of the callback, so one can't rely on finding the results of
  those before it.

  ```rust
  let mut cb = Callback::builder(PolicyRef::of::<Handles>(), Key::of::<Add>()).input(&add).build();
  if ctx.handle(&mut cb, false).await.is_handled() {
      let sum = cb.result::<i32>();
  }
  ```
- Its `HandleResult` is Go's: `is_handled()`, `is_stop()`, `error()`, the constants `HANDLED`,
  `HANDLED_AND_STOP`, `NOT_HANDLED`, `NOT_HANDLED_AND_STOP`, `with_error(e)` (which also stops) and
  `without_error()`. They combine like Go's: `or`/`and` (handled if either/both, stop if either; two errors
  become `Error::Multiple`), `or_else(|| ..)`, `then(|| ..)`, `then_if`, `otherwise(|| ..)`, `otherwise_if`
  and `otherwise_handled_if`. `HandleResult::from(bool)` is `HANDLED` or `NOT_HANDLED`. Results compare
  equal when handled, stop and the error message agree.
- A hand-written `HandlerDescriptor` (`Describe` without the macro) registered by type is inferred like a
  generated one: its handler type is resolved before any binding other than a constructor runs, even if
  the binding's invoker never calls `Invocation::handler`. So give it a `BindingKind::Constructor` binding
  for its own type (`Key::of::<Self>()`), or register it with `Setup::instance`. A constructor's invoker has
  no receiver: `Invocation::handler` fails there.
- With the default `discover` feature, `Setup::new().discover()` registers every `#[handler]` type linked
  into the binary. It uses `inventory` and replaces Go's `go:generate miruken`.
- **Excluding types.** `Setup::exclude(|h| h.is::<Legacy>() || h.type_name().contains("::experimental::"))`
  leaves out handler types, whether registered by `handler`, `discover` or a feature (Go's `ExcludeSpecs`).
  Several predicates combine with "or". Instances are kept.
- **Observing bindings.** `Setup::observe(|h: &HandlerDescriptor| ..)` sees every registered handler type and
  instance at build time, with its `bindings()`: policy, key, kind, name, constraints and metadata (Go's
  `HandlerInfoObserver`). Raw handlers and handlers added to a context later aren't observed.

---

## Differences from miruken-go

| Go | Rust port | Why |
|---|---|---|
| Reflection over method signatures and struct tags | `#[handler]` attributes, checked at compile time | Rust has no runtime reflection |
| Implicit interface satisfaction | Declare it once: `#[derive(Implements)] #[implements(dyn Trait)]` + `Setup::implements::<T>()`, `Setup::assignable(upcast!(T => dyn Trait))`, or `#[handler(implements(dyn Trait))]` for handlers | Rust can't test trait impls at runtime |
| Assignability decides variance (`AssignableTo` in `MatchesKey`): interface handlers, interface requests, implied resolution | the same three, through declared `Upcast`s: `&dyn Trait` handlers, providers of declared types answering `dyn Trait`, stored/layered values answering their traits | declarations are per `Setup` and not transitive; `maps` pairs match exactly; constructors answer for traits through `implements` |
| A cascaded command that nothing handles makes its handler look unmatched | It is a hard error (`Error::Failed`), except in best-effort calls such as `publish`, which skip the handler as Go does | the error names the cascaded command instead of the original one |
| Multiple return values `(T, *cascade.Messages)` | `Effects<T>` wrapper | tuples are already ordinary results |
| A handler returning a promise counts as handled at once, so a call that isn't greedy never tries the next handler, even if the promise is rejected as not handled | Handlers are tried one at a time: the next one is tried when the first turns out, after waiting, not to handle the callback | the port knows the answer before it goes on; only greedy calls overlap |
| `maps.All` with a mapper returning a promise overlaps the elements, then panics (`index out of range`) | `map_all` overlaps them and returns the results in order | looks like a Go bug |
| `promise.Promise[T]` | `async fn` / `Future`; `Deferred<T>` for batching | native async |
| `effect.Async(ctx, e)` starts a goroutine, and the effect sees the whole `HandleContext` | `effect::Async` needs an `rt::Spawn` service, and its context has no input; `effect::Detached` (not in Go) isn't waited for | the core has no runtime to spawn on, and a spawned future can't borrow from the call |
| `effect.Ensure(any)` fails at runtime | `effect::ensure(e)` for an `impl Effect`; anything else is a compile error | |
| govalidator / play-validator adapters; `UseTranslator(ut.Translator)` | `validates::validator` and `validates::garde` adapters (features), registered per type; `translated_by(t)`, or a shared `Translator` from the composer | Rust's validation crates are `validator` and `garde`; traits can't be detected at runtime. The translator is a trait of the adapter or of `garde`, so that the application chooses the translation library |
| `Context.End(reason any)`, `Unwind(reason)`, `Children()` | `end_with(EndReason)`, `unwind()` (always `Unwound`), `children()` | a reason is an enum with a `Custom` case; children are held weakly, so a dropped child leaves the list (Go keeps them until they end); `NewChild` on an ended context starts the child ended instead of panicking |
| `Context.Observe(observer) Disposable`, `EndingObserver` and the other observer interfaces | `observe(impl ContextObserver) -> Subscription` (drop to unsubscribe), one trait with four default-empty methods, and `on_ending(|ctx, r| ..)` and friends for closures | Go panics when observing a context that is not active; the port tells the observer `AlreadyEnded` at once. Observers are released when the context ends |
| `Traversing`, `TraverseAxis(node, axis, visitor)`, `TraversePreOrder` and friends, `TraversalVisitor` returning `(stop, err)`, `TraversalCircularityError` | trait `Traversing` with `parent`/`children` and provided `traverse(axis, ..)`, `traverse_pre_order` and friends; the visitor returns `ControlFlow<()>`; `Error::TraversalCycle { node }` with the node's `Debug` text; `TraverseSelf` is `TraversingAxis::Itself` | `Self` is a keyword; a visitor can't fail (it can capture an error and break). Go ignores `stop` in some walks (children, ancestors, the sibling axes' ancestors) and in pre-order only prunes the stopped node's subtree; in the port `Break` always ends the whole walk. A node needs `Clone + Eq + Hash + Debug` for the cycle check |
| `miruken.Axis(axis)`, `SelfAxis` .. `SelfSiblingOrAncestorAxis`, `Context.HandleAxis`, `Publish` (descendant axis + notify), `context.PublishFromRoot` | `ctx.axis(TraversingAxis::X)`, `ctx.handle_axis(axis, cb, greedy)`; no `Publish` builder or `PublishFromRoot`: write `ctx.root().axis(TraversingAxis::SelfOrDescendant).notify()` | one builder takes the axis instead of 13 variables. Go's `SelfOrDescendantReverseAxis` is built with the non-reverse axis (a slip); the port's is reversed. In Go a context's handlers include the registered ones, so a non-default axis offers a call to them along with the root; the port consults the registry once, after the contexts on the axis, so `Itself` on a child still reaches the registered handlers. `api::publish` keeps the default axis |
| `context.AddHandlers(handlers...)`, `InsertHandlers`, `RemoveHandlers` | `ctx.add_handler(h)` / `add_shared_handler(arc)`, `insert_handler(i, h)`, `remove_handler::<T>()`, `handlers()`; `HandlerList::remove_instance(&arc)` | `remove_handler` matches the type; `remove_instance` the instance, as Go |
| `miruken.Disposable`, disposal of scoped instances in an `Ended` observer, `Context.Dispose` | `Disposable` declared with `#[handler(scoped, disposable)]`; the scope disposes its managed instances when it ends; `ctx.dispose()` | declared, since Rust can't test for the trait at runtime; disposed in reverse creation order (Go: in observer order, which is creation order); a dropped scope disposes too |
| `Contextual` interface, `ContextualBase` with `ChangeContext(self, ctx)`, `Observe`, `EndContext`; `ChangingObserver` with `**Context` | trait `Contextual` (`contextual()` returns the embedded `ContextualBase`; `set_context` on `Arc<Self>`); `ContextualObserver` with `changing(.., new: &mut Option<Context>)` and `changed`, the object passed as `&dyn Any`; `#[handler(scoped, contextual)]` | declared with a macro option; the base serializes changes without holding a lock while observers run |
| `isCompatibleWithParent`: a scoped dependency of a rooted (or single) binding is not found | `Error::Captive` (`rooted: true` for a rooted holder), also for stored, per-call and context-handler values that aren't the root's, and for a `Lazy` the holder keeps | an error names both types instead of a silent miss; Go has no check for stored values or promises |
| `LifestyleProvider` (a filter provider) with `LifestyleInit`, `ErrScopeInactiveContext` | trait `LifestyleProvider` with `get(ctx, create)`, selected with `lifestyle = L`, one per binding; `Lifestyle::Custom`; `Error::ScopeInactive` | `single`, `scoped` and `rooted` stay built in (the cache cells, captive checks and disposal hooks need them); a custom lifestyle runs where the cache would, after cycle detection, around the filters |
| `miruken.BuildUp(h, builders...)`, `ComposeBuilders`, `PipeBuilders` | builder methods on `Composer` that return a composer with one more layer: `ctx.with(v).best_effort()` | chaining composes; no handler decoration |
| `With(values...)`, `AddHandlers(h, handlers...)` per call | `ctx.with(v)` / `with_shared(arc)`, `with_handler(h)` / `with_handlers([HandlerInstance, ..])` | |
| `MutableHandlers` (`Append`/`Insert`/`Remove`/`ResetHandlers`) | `HandlerList`, shared, as a layer (`with_handler_list`) or a context's own | |
| `CallWith(SemanticBroadcast ...)`, `GetSemantics` | `broadcast()`, `best_effort()`, `notify()`, `call_with(Semantics)`, `semantics()` | semantics apply to the whole call wherever the layer is (Go applies them where the decorator sits); the most recently added layer's explicit setting wins |
| `BestEffort` on a request that nothing answers returns a zero value | `request_optional` and `send_optional` return `None`; `request` and `send` under `best_effort()` fail with `Error::NoResponse` | Rust has no zero value for every `R` |
| `Options(o)` / `GetOptions[T]` / `GetOptionsInto(h, &t)` merged with mergo; `Option[T]` | `with_options(o)` / `options::<T>()` / `options_into(&mut t)`; `#[derive(Options)]`; `Option<T>` | a derive instead of reflection; nil or non-struct options are compile errors |
| `args.FromOptions` | `FromOptions<T>` parameter | |
| `FilterFunc(callback, greedy, composer, proceed)`, `Reentrant` | `Interceptor` trait with `Proceed`, `ctx.intercept(i)`, `ctx.reentrant(i)` | a closure can't return a future that borrows its arguments |
| `UseFilters`, `ProvideFilters`, `DisableFilters`, `EnableFilters` | `use_filters([..])`, `skip_filters()`, `enable_filters()` (`FilterOptions`) | |
| `FilteredScope` on every binding (`AddFilters`, `RemoveFilters`, `RemoveAllFilters`) | a `FilterSet` field named by `#[handler(filters_from = field)]`: `add`, `remove`, `clear` | bindings are immutable and shared; the handler instance owns what changes |
| `next.Pipe(values...)`, `PipeComposer(h, values...)`, `PipeAwait` | `next.pipe()`, `next.pipe_with(composer)`; values with `ctx.composer().with(v)` | async; layers already pass values |
| `next.Handle(callback, greedy, composer)` | call the composer: `ctx.composer().command(..)` / `request(..)` / `handle(..)` | no conversion to filter results needed |
| `FilterAdapter`, and `Next`-taking methods found by reflection on filters and handlers (compound handlers) | `impl Filter`, with dependencies from the constructor or `ctx.composer()`; a handler that filters itself names itself: `#[handler(filter(Orders))] impl Orders` | no reflection over methods |
| `SuppressDispatch` | not needed | layers never dispatch to themselves as plain instances |
| Constraints passed to `Resolve`/`Command` (`"local"`, `map[any]any{..}`, `Doctor{}`) | `ctx.with_constraint(c)`, `resolve_named`, `#[named]` / `#[constraint(expr)]` parameters | typed values instead of `any` arguments |
| Constraints from struct tags (`constraint.Named` with a `name` tag, embedded `Metadata`, `Qualifier[T]`) | binding options `named`, `meta(k = "v")`, `qualifier = T`, `constraint = expr` | `Metadata` holds strings (all a tag can give) |
| `provides.For[T]`/`ForGraph[T]` match by assignability to `T` | `for_type`/`for_graph` match a frame's key, provided type, constructed handler or its `implements` traits | no runtime assignability |
| Constraints checked by a filter (`constraintFilter`) | checked when a binding is matched | the binding is skipped before its filters run |
| `api.Send(h, msg)` returns a value *or* a promise | `ctx.send(&msg)` is async; routed sends return `Deferred<Instance>` | Rust has no transparent promises |
| `api.Post/Send/Publish(handler, ..)`, `api.StashPut(handler, ..)` free functions | methods: `ctx.post(..)`, `ctx.stash().put(..)` | methods are discoverable on the type |
| `either.Monad[error, any]` results | `Result<Instance, Error>` (`api::Response`) | native `Result` |
| Stash added as a front handler (`AddHandlers`) | stash chain carried on the `Composer`; the `Context` is the root stash | no composite handlers in the port |
| `maps.Out[[]byte](h, v, api.ToJson)` / `BuildUp(h, Options)` | `json::to_vec(&h, &v)` / `Json::new(&h).polymorphic()...` | typed serde API; options per call |
| Type ids from Go reflection (`test.TeamData`) | registered ids (`json::Feature::register`), else `std::any::type_name` | no runtime reflection |
| `stdjson.CamelCase` (conjson transformers) | `Json::camel_case()` (also converts `snake_case` keys) | |
| nil slices encode as `null` | empty `Vec`s encode as `[]`; `json::null_default` reads the `null`s | |
| decoding `[]any` into typed elements | `Vec<json::Any>` for a `[]interface {}` message, answer or field; `Json::decode_slice_many_any` returns `Vec<Instance>` | `decode_slice_any` returns a `serde_json::Value` for a plain array. A `null` element is `()`, where Go panics; Go also decodes a nested `[]any` as the outer one |
| `any` fields of a struct, written with their type through the mapper | `json::Any` and `Poly<T>` fields, registry-driven | serde impls get no context: nested values use the registry's serde encoding, without `#[maps]` overrides |
| interface-typed fields decoded through reflection | `Poly<dyn Trait>`, with `Feature::implements(cast)` at registration and `AsAny` as a supertrait | Rust can't turn an `Arc<Circle>` into an `Arc<dyn Shape>` at runtime without being told how |
| `Scheduler.New` | `Scheduler`'s `#[creates(key = "api.ConcurrentBatch", ..)]`, used with `create_key` | |
| `GoPolymorphism.Dynamic` creating prototypes for unknown type names (`creates.Key[any](h, name)`) | a `#[creates(key = "id")]` method returning a `json::JsonType`, asked for ids the registry lacks | a Rust value can't be decoded into through `any`; a `JsonType` says how to decode |
| `maps.Format` with struct tags (`to:".."`, `from:".."`) on the policy spec | `#[maps(to = "..")]`, `#[maps(from = "..")]`; `map_to`/`map_from` take a string or a `Format` | `#[maps(key = "..")]` (a target *key*) is gone: formats are constraints, as in Go |
| `maps.It.Target()` inside a handler, `maps.Into(h, src, &target)` | a `&mut T` parameter on a `#[maps]` method, `ctx.map_into(&src, &mut target)` | a target is handed to one binding (`&mut` can't be shared) |
| `maps.It.Matched()`: the binding's format recorded on the callback when the call used a rule | `Format::requested(ctx)` gives the call's format; the binding knows its own | handlers see the callback read-only |
| `setup.Specs(..)` types dispatched through one `inferenceHandler` (`infer.go`) that sends a `Resolves` callback for the handler type | `Setup::handler::<T>()` entries of the registry, which resolve `T` (an explicit `Provides` callback) and dispatch to each instance (`Registry::infer`) | no composite handlers or `Resolves` callback in the port; the behaviour is the same |
| `setup.WithoutInference()` | `Setup::without_inference()` | |
| `Feature.Install(*Builder) error`, `AfterInstall(*Builder, Handler) error` | `setup.fail(error)` and `setup.after_install(hook)` inside `install`; `try_build()` returns the errors and ends the context | `install` consumes the feature and returns the `Setup` |
| `b.Tag(tag)` called by each `Install` | `Feature::tag()`, by default the type, checked by `Setup`; a duplicate is dropped with its dependencies | install-once without boilerplate |
| `Bootstrap.Shutdown` runs when the root context is disposed, blocking, and panics on failure | `ctx.shutdown().await` returns the errors, and runs before the context ends; `end()` does it without returning them | `end()` can't await |
| A failed or timed-out `Startup` leaves the other bootstraps running | those that had started are shut down | nothing is left running |
| `ExcludeSpecs(predicates...)`, `Observers(..)` (`BindingCreated` per binding) | `Setup::exclude(..)`, `Setup::observe(..)` (once per handler, with its bindings) | |
| `CanInfer()` lets semantic and option callbacks skip inference | not needed | semantics and options are composer state read directly, never callbacks, so inference, batching and filters never see them |
| `provides.Explicit` constraint | internal only (`Callback::explicit`, used by inference): registered instances then don't answer for their own type; stored and layered values still answer for their declared traits | nothing else needs it |
| `Content`, `Part`, `PartContainer` interfaces with private implementations | `Content` trait; `Part` and `PartContainer` are structs implementing it | one implementation each, so trait objects add nothing |
| `Content.Body() any` (nil when absent) | `body() -> Option<&Instance>` | |
| builders panic on an invalid media type or empty key | `build()` returns `Err(Error::Content)` | errors over panics |
| `Parts()` is a Go map | `BTreeMap`, so parts are written in key order | stable output |
| `MultipartMapper` maps `io.Reader`s and to `io.Writer`s | `MultipartMapper` maps `Vec<u8>`s, over the functions `write_multipart` / `read_multipart` | bodies are in memory |
| `ErrMissingBoundary` on write | a boundary is generated | a container built by hand still writes |
| a main part that no mapper decodes fails the read | kept as `Vec<u8>` | a handler may take the bytes |
| a constructor with the `creates` role (`creates.New[T]` builds any such type) | a `#[creates]` method returning the type; a `#[constructor]` only answers `resolve` | a method has one role |
| boundary from `crypto/rand` | randomly seeded `RandomState` hashes of the time and a counter | no `rand` dependency |
| `config.Load` with `path:"x"` / `path:",flat"` struct tags | `Load<T>` with `#[meta(config::Path("x"))]` / `#[meta(config::Flat)]` | metadata instead of tags |
| `config.Provider.Unmarshal(path, flat, out)` | `Provider::get(path, flat)` returns a `serde_json::Value` that the factory deserializes | serde does the unmarshaling |
| `Validate() error` found by reflection | `Settings::validate`, implemented per type (a default no-op) | traits can't be detected at runtime |
| A missing config path unmarshals into a zero value | `null`: `Error::Config` unless the type accepts `null` (`Option<T>`) | serde has no zero values |
| koanf converts strings and numbers into each other, and ignores the case of field names | serde does neither: use the type the source has, `Environment::try_parsing(true)`, and serde's `rename` | |
| `config/koanf` | `config::ConfigRsProvider` over the `config` crate (`config-rs` feature); slices converted on every load | the `config` crate is Rust's koanf |
| `security.Subject` interface with `NewSubject(WithPrincipals(..))` | `Subject` struct with `Subject::new().with_principal(..)`, `&self` mutators behind a mutex | shared as `Arc<Subject>` |
| `principal.All(subject, ps...)` / `principal.First[T]` | `subject.has_all(&[..])` / `subject.first::<T>()` | methods on the type |
| Principals compared with `==` on string kinds | same concrete type and same `name()` | trait objects have no `==` |
| `principal.Parse[T](claim)`, `InitWithTag` on principals (`name:"admin"`) | `parse_principal("role:admin")`, `parse_principals("a:b, c:d")`, `#[meta(Requires::parse("role:admin"))]` | text names the kind, where Go takes it from the type parameter or the tagged field |
| `authorizes.Access(h, action)` returns `(bool, *Promise, error)`; options read from the handler | `ctx.authorize(&action)` is async; options from `authorize_with` or `AuthorizeOptions` options (a stored one is still read for one release) | native async |
| `authorizes.Access(h, action, "fast")` (constraints) | `ctx.with_constraint(Named::new("fast")).authorize(&action)` | constraints are a layer, not variadic arguments |
| `authorizes.Required` reads principals from binding metadata | `Requires` metadata (`#[meta(Requires::roles([..]))]`), plus `Required::principals([..])` on the filter instance | metadata is type-erased, so principals travel in a `Requires` value rather than as bare principals |
| `AccessDeniedError{Action}` | `Error::AccessDenied { action: String }` (the action's type name) | `Error` is `Clone` and printable |
| `http.Policy` with `Apply(req, composer, next)`; `http.Client(c)` ends the pipeline | `HttpPolicy::apply(request, next)` with `next.composer()`; `WithClient(c)` swaps the client and lets later policies run | async trait; a policy after it still applies |
| `httpsrv.H[..]` / `M[..]` accept any type with a method taking `http` arguments and dependencies; `Use` any such function | `handler::<T>()` / `middleware::<M>()` need `HttpHandler` / `HttpMiddleware`; a function with dependencies is an axum handler with `Inject<D>` | no reflection over methods |
| the options of `httpsrv.M[M](opts...)` reach everything after the middleware | `.with(value)` is only for resolving it; `next.run_with(request, composer)` passes values on | looks accidental in Go, and `H` doesn't do it |
| `httpsrv.ListenAndServe(handler, config)` ignores `config`; a response past `WriteTimeout` closes the connection, and the handler runs on | `serve(ctx, ServerConfig)` uses it; the handler is dropped and the client gets a 503 | the first looks like a Go bug; a status says more than a closed connection |
| `Config.MaxHeaderBytes` defaults to 1024, to which `net/http` adds 4096 | `max_header_bytes` is the limit, 8 KiB by default | bearer tokens are long |
| `auth.Basic` challenges with `WWW-Authenticate: Bearer` | `Basic` challenges with `Basic` | looks like a Go bug |
| `Authorization` schemes are matched by case, and unreadable `Basic` credentials count as none | any case; unreadable credentials are a 401 | RFC 7235 ignores the case; a client that sent credentials should hear that they failed |
| `auth.Authentication` with `required` answers 401 with no challenge | a challenge per configured scheme | RFC 7235 requires one |
| `callback.Name` / `callback.Password` with raw `Handle` handlers | `NameCallback` / `PasswordCallback` sent as commands; `NameHandler` / `PasswordHandler` are `#[handler]` types | ordinary handles bindings |
| `ModuleEntry.Validate()` returning `errors.New(..)` | `validate()` returning `Error::Login(..)` | |
| `login.NewFlow(flow)` panics on an invalid flow | `login::Context::new(flow)` returns `Err(Error::Login)` | errors over panics |
| `Login`/`Logout` return promises | `async fn login` / `logout` | native async |
| Module options passed to the constructor via `miruken.BuildUp(h, miruken.With(opts))` | `composer.with(ModuleOptions(..))`, read as an `Arc<ModuleOptions>` parameter | |
| `Logout` keeps the subject cached | `logout` forgets it, so the next `login` starts over | logging in again after logout should work |
| `login.Error{Cause}` | `Error::LoginFailed(Box<Error>)`; flow and module misconfiguration is `Error::Login` | |
| `password.Map` compared with `bytes.Equal` | `password::Credentials`, constant time for equal lengths | |
| The jwt module reads the token from a `callback.Name` | from a `jwt::Token` credential on the subject, else a `NameCallback` | lets callers log in a subject carrying its token (`login_with`) |
| jwt `groups` claims parsed as `Role` | parsed as `Group` | looks like a Go bug |
| a jwt `sub` claim never becomes a principal | an `Id` | Go adds it only if reading it failed, which looks like a bug |
| jwt `exp` and `nbf` are exact; a token needs a `kid`, and the `alg` of its key | a minute of leeway; without a `kid` the only key of the set is used; any algorithm of the key's family | clocks differ; a set with one key leaves no choice; `jsonwebtoken` checks the family |
| jwt `scp` claim only | `scp` or `scope`, split on whitespace; string claims (`roles: "a b"`) are split too | OAuth's `scope` is space-separated |
| `KeySet.At(uri)` / `From(json)` returning a `jwt.Keyfunc` (keyfunc library) | `async fn key(kid) -> DecodingKey` on `jwt::KeySet`; `jwks::JwksCache` caches by url with a ttl | `jsonwebtoken` takes a key, not a callback |
| `httpsrv.PolyHandler` (an `http.Handler`) | `miruken_http::router(ctx)`, an axum `Router` with `/process` and `/publish` routes | axum is the Rust idiom |
| `/publish` sets `publish = false`, so it is handled like `/process` | `/publish` publishes | looks like a Go bug |
| `StatusCodeMapper` methods per Go error type (`*NotHandledError`, `*validates.Outcome`, `*json.SyntaxError`, ..) | one `#[maps(to = "http:status-code")]` method on `&Error` returning `Option<u16>`; unmapped is 500 | errors are values of one enum, not distinct types |
| `Accept: */*` picks the first mapper registered | json if it can, then the first | most clients send `*/*` without meaning it |
| a `Content` response of any type is mapped by its media type | `PartContainer` and `Part`; a `Part` holding bytes is written as it is | |
| a message is sent as multipart when `http.Format` says so | when it is a `PartContainer` or a `Part` | the boundary comes from the container |
| a nil payload is `400 missing payload` | a body without `payload` is 400 (`JsonError::Malformed`); `"payload": null` decodes as `()` | |
| `HandleContext` struct with public fields; `Callback` interface with `Result(many)` returning a promise | `&HandleContext<'_>` with accessor methods; `Callback` with `result::<T>()` / `results_of::<T>()` | results are finished values: async handlers are awaited during dispatch |
| `http.Options` from `miruken.BuildUp(h, http.Format(..))` | `HttpOptions` options (format, paths, timeout, pipeline) via `with_options`; a stored one is still read for one release | |
| `openapi.Feature` builds OpenAPI 3.0 documents with kin-openapi, one per Go module, of every exported handler binding | `ApiSchema` builds one OpenAPI 3.1 `serde_json::Value` of the `#[handles]` methods whose message implements `JsonSchema` and has a json id; `/process` and `/publish` take a `oneOf` of the messages; properties have the names they have on the wire, where Go's document writes them in camel case | schemas come from `schemars`, found by the macro; Rust modules aren't versioned apart |
| `openapi.Surrogates` | implement `JsonSchema` for the type | |
| `openapi.Config` is only used for Swagger UI's client id; `openapi.Handler` replaces the base document's `servers` | `Config` is also documented as security schemes, and its scopes and PKCE are given to Swagger UI; the base's `servers` follow the request's | the application wrote the schemes by hand from `ScopeMap` |
| `ui.Handler` always serves the bundled Swagger UI | from a CDN unless the `swagger-ui` feature is on | 1.7 MB |
| `logs.Feature(logr.Logger)`: a `logr.Logger` provided per handler, named after its type, with `verbosity` | `logs::Feature` installs a filter that opens a `tracing` span per handled callback; `logs::Logger` is a dependency whose events have the handler's type name as target; `Verbosity` maps to `INFO`/`DEBUG`/`TRACE`, per binding with `#[meta(logs::Verbosity(n))]`. Failures are logged whatever the verbosity; no `WithName`/`WithValues` (use spans). "handling" is a `DEBUG` event without the message's content, where Go writes both at the filter's verbosity; a binding's verbosity replaces the feature's, where Go logs it twice, once for each | `tracing` has a global subscriber, so there is no root logger to pass; spans are its contextual loggers |
| The most specific binding answers first: exact type, interface, `any` | the same, but two traits are equals, even when one extends the other; Go puts the sub-interface first | declared upcasts aren't transitive, so the port doesn't know one trait extends another |
| A handler type answers for an interface through its constructor, after a provider of the interface itself | an `implements(dyn T)` binding is keyed `dyn T`, so it is an equal of a provider of `dyn T`: registration order decides | the binding exists so the type can answer for the trait |
| Instances (`Handlers(..)`) come before types (`Specs(..)`), and on a root context what `setup` registered comes before stored values and added handlers | the same, but each context offers its stored values before its added handlers, where Go keeps both in one list, in the order they were added; a handler inserted at 0 comes after the values of a child | values are kept apart, by key |
| `ResetHandlers` on a root context also drops what `setup` registered | `ctx.handlers().reset([..])` and `clear()` keep the registered handlers | clearing what was added shouldn't disable the application |
| A handler that returns a nil answer has handled the request | `None` means not handled, so the next handler is tried | an `Option` says which is meant; return a type of your own for "no answer" |
| Dependencies and effects that fail without waiting return at once, and leave those already started running | those already started finish first, then the first failure in order is returned | nothing is left running, or cancelled halfway |
| `next.Abort()` ends in a `RejectedError` | `next.abort()` means not handled | |
| An effect is any type with an `Apply` method, whose other arguments are resolved | `impl Effect`, which resolves from `ctx.composer()` | no reflection over methods |
| `miruken.MakeCaller(fun)` returns a function that takes the first arguments and resolves the others, with their tags | `ctx.call(closure)`: the closure captures the first arguments; up to 8 dependencies, without keys, names or other attributes; it must be `async` | closures are typed at compile time, and their parameters take no attributes |
| `SetValidationOutcome` found on any source | `ValidationAware::set_validation_outcome(&self, ..)`, for types declaring `#[implements(dyn ValidationAware)]` | traits can't be detected at runtime, and sources are shared references |
| `ValidateMe` found on any source | the `ValidateMe` trait, with `Setup::validate_me::<T>()` | traits can't be detected at runtime |
| Stash keys of any type | `Key`s: names and types | |
| `Timespan.Format(layout)`; hours wrap at 24 | `Display` with the layout of `logs`, and days in front | Rust has no time layouts |
| Decoding json ignores the case of field names, and leaves missing and `null` fields at their zero value | a missing, `null` or differently cased field is an error, unless serde attributes allow it (`default`, `alias`, `json::null_default`) | serde has no zero values |
| Json escapes `<`, `>` and `&` unless `EscapeHTML` is off, and U+2028 and U+2029 always | all five are written as they are unless `Json::escape_html(true)`; they decode alike | serde_json doesn't escape them, and few bodies end up in html |
| Malformed json and unknown type ids are often a 500 | always a 400 | they are the client's mistakes |
| A json string sent as a message fails to decode (500) | it is offered to handlers as a `serde_json::Value` (404 without one) | |

## Known limitations

- A constructor that awaits something resolved outside its own chain, such as a `Lazy` or a call on a stored
  `Context`, can still wait forever if that needs the instance being constructed. Cycle detection can't see that the
  constructor is waiting.
- A scoped instance that holds its own `Context`, and a `Contextual` object with a context (they hold
  each other), keep the context alive until it is ended (or the context cleared). Ending breaks the cycle.
- Transient open providers registered by type may be constructed just to answer "not mine". Register them
  as instances or as `single`.
- Open providers and custom-policy values are type-checked at runtime, not at compile time; so are
  `Instance` results of policy methods (a `#[creates(key = "x")]` returning `Instance` is checked when
  `create_key::<T>("x")` takes it).
- `map_into` hands its `&mut` target to the first binding that asks for it; if that binding then fails
  with a soft error (not handled), the target is gone and the next binding can only answer with a value.
- In json decoding, an id is asked of `#[creates]` handlers once per call, and only `JsonType` answers count:
  a different `#[creates]` method registered first under the same name hides a later `JsonType` one.
- Variance needs a declared `Upcast` per concrete type and trait (no transitivity, no blanket "every
  `T: Event`"), and `maps` pairs don't use it. A handler type that is both `#[handler(implements(dyn T))]`
  and `#[derive(Implements)]` for the same `dyn T` answers twice when stored: once as a stored value,
  once through inference.
- The macro recognizes return shapes (`Option`, `Result`, `Effects`, ..) from how the type is written, so a
  type alias over one of them is treated as a plain value. A trait-based approach would need
  specialization, which stable Rust does not have. Spell the wrapper out.
- **Free functions** (`#[handles] fn f(..)` and the other role attributes):
  - the function becomes a type named `f`, so `f(..)` is no longer a call; use `f::f(..)`;
  - the name `f` must be free in the type namespace of its module (no other struct, enum, trait or module
    called `f`);
  - they can't be generic, and `#[constructor]`, `#[init]` and the `#[handler(..)]` options
    (`single`, `scoped`, `implements`, handler-wide filters) need an `impl` block;
  - the role macros must be imported (`use miruken::handles;`), unlike inside an `impl`, where
    `#[handler]` strips them first.
- Interceptors (`ctx.intercept`) see every callback, including the `Provides` resolutions that inference and
  dependency injection make; a reentrant one that sends a nested call for every callback recurses forever.
  Check the callback's input before acting.
- Fetching JWKS documents (`jwks` feature) uses `reqwest`, so a login with `jwks.uri` must run inside a
  tokio runtime; `block_on` alone panics there.
- Under the `login.pwd` module, a wrong password isn't an error (as in Go): check
  `subject.authenticated()` after `login`.
- Inference resolves a handler type every way the composer can, even for a non-greedy call that uses only
  the first instance (as Go does): a type with several providers builds them all. Its explicit resolution
  skips registered instances, but a stashed value or stored context value of the handler type is still
  returned and handled.
- Nested `json::Any`/`Poly` fields ignore `#[maps(to = "application/json")]` and `type:info` overrides
  (async handler calls can't run inside serde) and always write `@type`/`@values`. They work only through
  `Json` and the api codec, not plain `serde_json`. A top-level `Vec<json::Any>` decoded with
  `polymorphic()` has its element discriminators stripped first; decode it without `polymorphic`.
- **`miruken-http`:** messages and responses must serialize as json objects (a unit struct such as
  `struct Ping;` is `null`, which has no room for `@type`; use `struct Ping {}`), and a server handler that
  answers with a `Deferred` (a routed message, say) isn't awaited: its response can't be encoded (500).
- The OpenAPI document leaves out, without a warning, messages that don't implement `JsonSchema` or have no json
  id, and those of raw handlers, trait object parameters and handlers added to a context later. Register them
  on the `ApiSchema`. It describes json bodies only.
- `Server` drops a handler that runs past `write_timeout` (2 seconds by default) where it awaits, as axum does
  when the client leaves, so work that must finish belongs in an `effect::Detached`. It serves http/1.1 only.
- `read_multipart` takes the whole body in memory (`multer` streams, but the port feeds it one chunk), and a
  media type with backslash-escaped quotes in a parameter can't be parsed (the `mime` crate rejects them;
  `format_media_type` writes them correctly).

## Tests

| File | Covers |
|---|---|
| `tests/results.rs` (27) | port of Go's result test (every `Or`/`And` table, combined errors), the `then`/`otherwise` blocks; stopping dispatch: `HANDLED_AND_STOP` ends a greedy call, `NOT_HANDLED_AND_STOP` vetoes, through instances, filters, context handlers and batcher handlers; Go's "NotHandled With Error" and `SingletonErrorHandler` Error/Panic |
| `tests/builders.rs` (38) | per-call layers: `with` (overrides a stored value without leaking, before providers, trait objects), `with_handler`/`with_handlers` (before registered handlers, most recent first, greedy, raw handlers), nested calls see the layers, captive values from layers and layer handlers, `Setup::with`, ended contexts; semantics (Go's `CallSemantics` Broadcast and BestEffort, not reaching nested calls, best-effort requests and failures, `request_optional` (an answer, none, failures, a wrong type, a handler whose own request goes unanswered or unhandled), `notify`, merging, `publish`); per-call filters (once per binding, Go's `Skip Pipeline` Implicit/Explicit/Override, skipping per-call filters); interceptors (Go's `Intercept` Default and Reentrant, short-circuit, one added by a handler); `HandlerList` (append, insert, remove, reset, clear) and context handler insert/remove seen by children; inserting around the registered handlers (M14), which `reset` and `clear` keep |
| `tests/options.rs` (13) | port of Go's options test (Inline, Creates, MergesInline, MergesCreate, Combines, AppendsSlice, NoMatch, FromOptions); per-call `FromOptions`, optional `FromOptions`, per-call before root options, `nested`/`skip` fields, tuple structs |
| `tests/handles.rs` (22) | commands, requests, `HandleResult`/`Option`/`Result`, greedy, `&dyn Any`, DI (required/optional/many/strict/keyed), custom resolver with metadata, composer injection, raw handlers; the rest of Go's handles test: several methods with a failing one, everything by type or from the callback, dependencies from the call (slice, optional, strict and optional strict), any response type, instance and inferred answers, an optional request without a handler (Go's Execute/BestEffort), functions, async handlers and dependencies |
| `tests/constraints.rs` (17) | port of Go's constraint test (No Constraints Resolve/ResolveAll/Context, Named Resolve/ResolveAll/Inject, Metadata Resolve/ResolveAll/Inject, Qualifier); metadata must match every pair, qualifiers by type, constraints not reaching nested calls, stored and `with` values ignoring constrained calls, layered constraints combining; custom, required and implied constraints on commands; callback and binding constraint accessors |
| `tests/provides_for.rs` (9) | port of Go's `provides.For` test (Default, Constructor, Method, Interface, Hierarchy); direct requests get the default; `for_type` on the immediate parent only and `for_graph` on any ancestor; `for_type` naming a trait the parent implements |
| `tests/variance.rs` (29) | declared assignability: a `&dyn Trait` handler receiving two declared message types, undeclared types and setups not matching, several traits per type; the most specific binding first (M13): concrete, trait and `any` handlers in both registration orders, greedy and not, equals in registration order, a concrete handler declining to the trait or `any` one, the three as methods of one type, instance, added and layered handler, a type inferred once where its first binding stands, groups and filters still applying, providers of `Sq`, `dyn Shape` and an open one; a custom contravariant policy, layers and context handlers; covariant providers (`resolve`, `resolve_all`, a `single` shared with the exact key, `#[creates]`); `implements` on handlers; implied resolution of stored, layered and root values, injection, captive checks, registered instances, inference still explicit; discovery of derived upcasts; ports of Go's Contravariant, Contravariant Explicit, Covariant, ResolveAll Covariant and Build Covariant cases |
| `tests/provides.rs` (21) | providers, an exact provider before an open one (also for injection), constructors, `#[init]`, lifestyles, fallible constructors, `implements(dyn Trait)`, named, cycle detection (also between the dependencies of one method); the rest of Go's provides test: implied and layered values, keys in constructors and methods, a provider that skips and fails, constructor values from the call, strict lists, no constructor, functions, open singles and scoped by type and name, async constructors, inits and arguments |
| `tests/handle_context.rs` (7) | `&HandleContext` parameters: `greedy()` under `command`, `command_all` and `broadcast`; callback, key and policy; a provider reading the requested key (typed and string keys); an open provider reading its binding; a constructor; a free function |
| `tests/callbacks.rs` (18) | port of Go's callback test (`#Result` single and multiple, async results, `#ReceiveResult`): typed results, `receive` with `many`, `Unit` and `Stop`; `Callback::builder` (input, erased input, named, many, groups, attachment); not handled without an error; a hand-written handler responding; a greedy call through layers, contexts, raw, inferred and instance handlers keeping the order of results |
| `tests/call.rs` (15) | `ctx.call` (Go's `MakeCaller`, which has no test of its own): none, one, several and eight dependencies, an optional one, a missing one named by its position, a failing provider, captured arguments, the function's own `Result`, an `async fn`, layers, from a handler, overlapping and stopping at a failure, the future being `Send` |
| `tests/metadata.rs` (5) | binding metadata: `#[meta]` on a method and on the handler (every binding, constructor included), the method's first, a filter and a handler method reading it |
| `tests/filters.rs` (19) | port of Go's filter test: order, a handler that filters itself, abort (falling through to the next binding), `skip_filters` + `required`, `order = N`, unresolvable filters, handler and global filters, merged `FilterOptions`, compound filters; `pipe_with` (later filters, dependencies and effects see the composer, earlier ones don't), `fail`, the stages of the built-in filters; `FilterSet`: add, remove and clear between and during calls, `required` and `skip_filters`, not for `Provides`, duplicates, a `single` handler with a tuple field; a `single` handler behind a filter |
| `tests/async.rs` (7) | async methods everywhere, `Send` futures, async filters, `Lazy`, `single` across 8 threads, cancelled construction |
| `tests/scoped.rs` (22) | per-context instances, stored values, per-request data, captive dependencies, `end()`/drop, `Context` injection, the `rooted` lifestyle (by hand and with the macro, release with the root, captive), handlers added to a context (visibility, providers, nearest first, captive, release); captives of a `rooted` holder (scoped directly and through a transient, from a child and the root; stored values, context handlers and per-call values, the root's allowed; along an axis; rooted and single dependencies allowed) and of `Lazy` (held by a `single` or `rooted`, scoped and stored, a transient's unaffected); a `single` taking a registered provider before the root's value |
| `tests/lifestyle.rs` (10) | custom lifestyles: per thread on a handler, a constructor and a free function, across threads and child contexts; per key on a method and an open provider, seeing the binding and key; not creating (unhandled), a failed creation not reused, not captive, `Lifestyle::Custom` on the binding; `Error::ScopeInactive` for scoped and rooted instances (cached too) from ending contexts, other callbacks still handled, an ended context's `ContextEnded` |
| `tests/context.rs` (35) | port of Go's context test (InitiallyActive, GetSelf through injection, RootNoParent, GetRootContext, GetParentContext, NoChildrenByDefault, ChildrenAvailable, Handlers, End, EndChild, EndWhenDisposed, Unwind, UnwindRoot, Store, Observe: StateEnding, StateEnded, ChildContextEnding, ChildContextEnded); dropped and ended children leave the list, the first end reason is kept, custom reasons, a child of an ended context, release after the children end, an unwound context stays usable; observer event order across three levels, unsubscribing by drop, observing an ending or ended context, ending from an observer, observers released (breaking a cycle) and callbacks handled while ending; dispatch order (M14): instances before types, registered handlers first of the root's, after a child's, stored values on the root and a child, another axis |
| `tests/contextual.rs` (22) | port of Go's `TestContextual` (ContextInitiallyEmpty, SetContext, AddsContextualToContext, RemovesContextualFromContext; Observes: SetContext, ClearContext, ReplaceContext; Resolve: ContextAssigned, SameContextualWithoutQualifier, ChildContextAssigned, DisposedWhenContextEnds, UnmanagedWhenContextNil, RootContextAssigned, FailIfContextChangedNonNil; Infer: Handles Invariant/Contravariant, Build Invariant/Covariant, RejectScopedDependencyInSingleton); an unsubscribed observer, `dyn Contextual` resolution, `end_context` |
| `tests/dispose.rs` (11) | disposal in reverse creation order, once; a child's instances on its end, descendants first on the parent's; rooted with the root; transients not disposed; disposal on drop; `dyn Disposable` resolution; a scoped instance holding its context freed after `end`; `dispose()` and `Context` as `Disposable` |
| `tests/axis.rs` (24) | port of Go's context `Traverse` cases (AncestorsByDefault, Self, Root, Children, Siblings, ChildrenOrSelf, SiblingsOrSelf, Ancestors, AncestorsOrSelf, Descendants, DescendantsReverse, DescendantsOrSelf, DescendantsOrSelfReverse, DescendantsOrSELF, AncestorsSIBLINGSorSelf, ANCESTORSSiblingsOrSelf); handlers added to the contexts on each of the 13 axes in order, a non-greedy call stopping at the first, nothing on the axis, the registry consulted once, greedy resolution across contexts, `handle_axis`, the latest axis winning, nested calls back on the default axis |
| `tests/graph.rs` (21) | port of Go's graph test (PreOrder, PostOrder, LevelOrder, ReverseLevelOrder; TraverseSelf, Root, Children, Siblings, ChildrenAndSelf, SiblingAndSelf, Ancestors, AncestorsAndSelf, Descendants, DescendantsReverse, DescendantsAndSelf, DescendantsAndSelfReverse, AncestorSiblingAndSelf) in exact order; a parentless node, `Break` ending every kind of walk, cycles detected by every walk, and `Context` as a traversing tree |
| `tests/open.rs` (8) | open providers: keys, combining, per-key `single`/`scoped`, many trait objects, type check, recursion, real cycles |
| `tests/policies.rs` (7) | `Maps` (types and formats), `Creates`, custom contravariant/covariant policies, isolation, variance misuse |
| `tests/maps.rs` (20) | the most specific mapper first (exact, one `Any` part, two); port of Go's maps test: `It` (Out, Into in place, IntoPtr as a returned value replacing the target, Open with an `Instance` result, ToMap, FromMap, Format with `to`/`from` and `map_into` under a `Format` constraint, All, Invalid as invalid formats), `Format` (StartsWith, EndsWith, Pattern with the `regex` feature); direction, formats vs plain maps, params, `*` on bindings and calls, parsing, `map_into` with nothing to map, `Format::to` panicking |
| `tests/request_all.rs` (6) | `request_all`: every response in order (several per handler, commands adding nothing), nothing handling, only commands (empty), a wrong response type, a failure (Go's `ExecuteAll` error case); `PolicyCall::request_all` for a custom policy and `Maps`, wrong variance |
| `tests/creates.rs` (9) | port of Go's creates test (Invariant, Key, InferKey, MultipleKeys, MultipleKeyCallbacks); a keyed binding answering only its key, repeated keys on `#[provides]`, `Scheduler`'s api types (Go's `Scheduler.New`), a type that creates itself (Go's Infer and Returns Promise) |
| `tests/effects.rs` (44) | ports of Go's cascade test (reservations, also through `send` and `post`) and effect test (single, multiple, errors); effects that don't wait run in order and a failure stops the next, started effects finish after a failure, a failed message stops its cascade; groups (concurrent, first failure after all finish), `ensure` mixing types; `Detached` (runs after the call, what it sees of it, `on_error`, services, no spawner); `Async` (finishes before the call, on another thread, fails it, a panic, dropped by its spawner, no spawner, stays in the batch, awaiting its own batch, dependency cycles); publish (with no handler, a failing one, next to commands, through another composer), custom effects, skipping, failures, provider cascades, `Cascade::with_handler`, `Cascade::with_constraint` (commands, greedy, events, no match, several, with `with_handler`, not in nested calls), a publish going on after an unhandled cascade |
| `tests/batch.rs` (17) | port of Go's batch test, completion results (order, tags, none when the batch fails), deferred results, failures, no batch after completion, await-inside guard, `no_batch`, batch tags, batchers that are also handlers |
| `tests/validates.rs` (23) | port of Go's validates test: `Outcome` paths and formatting, groups (validators in one, another, several, `*` and none; a custom policy, also with `named`), the filter, output validation, the outcome set on the source, self-validating types (`validate_me`, skipped when groups are requested, an open validator on `&dyn ValidateMe`) |
| `tests/validates_validator.rs` (14) | `validator` adapter (feature): field, nested and list paths, message/code, alongside `#[validates]` and after it, a failure stops later validators, skipped when groups are requested, other types ignored, the filter; Go's `play` users, with attributes and with a hand-written `Validate`; translated messages: field, nested, list and struct-level paths, rules left untranslated, one for the application and one for a call (the filter included), a type's own first, a failing provider |
| `tests/validates_garde.rs` (12) | `garde` adapter (feature): the same cases as `validates_validator.rs`, without Go's users and struct-level errors; a `custom` rule isn't translated |
| `tests/api.rs` (33) | port of Go's api tests: post/send/publish (panics, publish to all), `send_optional` (an answer, none, a panic, a wrong type), untyped messages, stash (put/get/drop/cascade/hide/provide/filter access; not created implicitly; the same by key, injected with `#[key]`), sequential and concurrent scheduling, routing (trash, pass-through, unrecognized, batched routes and their `RouteReply`s) |
| `tests/json.rs` (43) | port of Go's stdjson mapper test (plain, indent/prefix, camelCase, typed objects/arrays/primitives, .NET type ids, overrides, writers/readers, typed/late/unknown decoding, untyped arrays into `Vec<Instance>`), the api surrogates (message envelope, batches, `ScheduledResult` with errors and validation outcomes), nested `json::Any`/`Poly<T>` fields (exact round trips, `$type`/`$values`, unknown ids, unregistered types, wrong ids, inside a message payload, outside the codec) and `Poly<dyn Trait>` fields (round trip with trait calls, a type without the cast, an unregistered concrete type); type ids from `#[creates]` `JsonType`s (several keys, `*id`, `[]id`, `$type`, nested, in messages, ids nothing creates); Go's primitive ids round-tripping; `Vec<json::Any>` as `[]interface {}`, and as a message with typed, untyped, `null`, nested and unknown elements; `null_default` with `null`, a missing field and a value, for a `Vec`, a map and a `String`; html escaping against Go's output, with indentation, a prefix and camel case, and in a message; a `()` message as `{"payload":null}` |
| `tests/timespan.rs` (6) | Go's log format both ways, days, precision, shorter forms, rejected text, json |
| `tests/tokio.rs` (38) | tokio multi-threaded runtime: a `Detached` effect, and two `Async` effects that block at the same time, on `TokioSpawn` (`tokio` feature); handlers awaiting tokio timers, a `single` built once across 32 spawned tasks, batch `Deferred`s awaited after the batch, the await-inside-batch guard after the task may have moved threads, overlapping `concurrent` requests, effects and cascaded commands; `single`, `scoped` and `rooted` instances built by two tasks that need each other are a cycle (nested constructions and sibling contexts too), a diamond isn't, a cancelled wait can be retried; overlapping dependencies of a method, a constructor and an `#[init]`, next to a `#[resolver]`, the first failure in parameter order, two that need each other; overlapping handlers of `command_all`, `publish` and `broadcast`, in one type, two contexts, layers and inferred instances, providers of `resolve_all` and elements of `map_all`; a stop or failure before and after waiting, failures combined in order, calls that aren't greedy staying one at a time |
| `tests/functions.rs` (8) | role attributes on free functions: handles with injection, provides with `single`, async, `#[maps]`, `#[validates]`, `#[filter]` stacking, calling the function through its type, discovery |
| `tests/stateless.rs` (6) | methods without `&self`: handles, provides, `#[maps]` and `#[creates]`, async, and the same construction and `single` lifestyle behaviour as with `&self` |
| `tests/logs.rs` (19) | `logs` feature: "handling"/"completed" inside a `miruken.handle` span with the handler and callback fields, "failed" with the error, handler events nested in the span, no span for `provides`, configurable span level, nothing without the feature installed; port of the rest of Go's log test (`Logger` in constructors, methods, async methods and functions; Suppressed), nested handlers' own loggers, verbosity levels, errors, logger spans, `Verbosity` metadata over the handler's over the feature's, failures always logged |
| `tests/config.rs` (18) | `config` feature, port of Go's koanf provider test over `ValueProvider`: load (resolve, constructor, method with a nested command, validation), partial (path, array index, flat, method with `Flat` and `Path` metadata), flattening, caching per type/path/flatness and across `Load` parameters, unknown paths and `Option`, no feature installed, `convert_slices` (Go's Nothing, Simple, Sparse, Nested, plus mixed keys) |
| `tests/config_rs.rs` (4) | `config-rs` feature: an environment source with a `__` separator, Go's `Env` scenario with indexed arrays, a json file overridden by the environment with a `Load` provider and flat loading, missing paths |
| `tests/security.rs` (46) | `security` feature: port of Go's subject test (principals and credentials added distinct, removed, the immutable system subject), `has_all`/`has_any`/`first`/`find`, port of Go's authorizes test (default, require policy (also per call and as root options), granted, denied without role, granted with role, async policy, constrained policy; a constraint no policy declares still reads stored options), the `Required` filter (no subject, granted, denied, role requirements, system subject, global filter, `require_policy`; `Requires` metadata on methods and the handler, with the filter's own principals), parsing principals (each kind, lists, bad text, `Requires::parse` metadata and its panic at registration), login flow validation and json, name/password callbacks, a login module prompting through the composer |
| `tests/login.rs` (17) | `security` feature, the login context (S5): rollback in reverse order, logout order, cached subject and modules, unknown module, factory errors, invalid flow; port of Go's login test (S6): succeed, fail, recover, no modules, logout, login required; with `config`: flows and configurations from a file and the environment, a configured flow, a missing flow, an empty path |
| `tests/password.rs` (9) | `security` + `config` features, port of Go's password login test: json and environment configurations, success and failure (with logout), missing username and password, invalid `credentials` options, `Credentials` verification and redacted `Debug`, provided verifiers, the module on its own |
| `tests/jwt.rs` (19) | `jwt` feature: principals and claims from a token, expired token, one not valid yet, wrong or missing audience and issuer, tokens without them when none is configured, wrong signature, key choice by `kid`, a `Token` credential with `login_with`, missing and empty tokens, a module over a `DecodingKey`, invalid options; with `jwks`, against a local http server: key by `kid` and caching, refetch for an unknown `kid`, refetch after the ttl, an unreachable url, login with `jwks.uri` |
| `tests/content.rs` (18) | `content` feature: parsing, formatting and json detection of media types, headers from metadata, part and container builders (filenames, metadata strings, errors), write builder defaults and boundaries; the multipart writer (exact form-data output, mixed with `Content-Id` and `start`, json values, empty containers, errors) and reader (form-data and mixed round trips, a handwritten `multipart/related` body, an empty main part, errors); `MultipartMapper` both ways by format (subtype and boundary from it, a missing one, other messages, wildcards); part bodies mapped by their media type |
| `tests/schema.rs` (2) | `openapi` feature: the `MessageSchema` metadata of `#[handles]` bindings (responses inside `Result`, `Option` and `Effects`, lists, commands, types without a schema), on methods and free functions |
| `tests/discover.rs` (1) | link-time discovery |
| `tests/setup.rs` (29) | port of Go's setup test (Specs, ExcludeSpecs, Installs once, Installs and Overrides Dependencies, Errors, Startup and Shutdown Timeout); breadth-first order, duplicates, closures, sets, direct registrations before features; after-install hooks; observed bindings; bootstraps: concurrent startup, reverse shutdown, partial failures, dependencies, ending the root with and without a spawner |
| `tests/inference.rs` (13) | the binding index (instances and raw handlers first, then types sorted by specificity, a type's methods together, exact, `any` and raw handlers mixed, greedy and not; groups, `named`, `maps` pairs with an `Any` part); inference (a transient built once for two matching methods, every instance of a type with two providers or an instance plus the type, a scoped handler, an unconstructible handler, free functions, `implements` with `resolve_all`); ports of Go's inference tests (`Command` Single/All, `Infer` Invariant/Open/Disable, `ResolveAll` Invariant/Covariant) and `without_inference` |
| `miruken-http/tests/feature.rs` (3) | the feature installs json (its own, a given `json::Feature`, or one the application installs), the status mapper and the router |
| `miruken-http/tests/server.rs` (19) | `/process` (response, `{"payload":null}` for commands, a body written by Go with a nil slice and map, `charset`, sub-paths, one handler), `/publish` (every handler, none), missing (400) and other (415) content types, 405; errors: unhandled (404), unknown type id (400), validation (422 with the outcome surrogate), malformed json, missing payload and a wrongly typed field (400), handler failure and panic (500), an application's own status mapper |
| `miruken-http/tests/client.rs` (11) | against local axum servers: requests, commands, publish to `/publish`, custom paths, validation errors, remote errors, 415 as not handled, non-json failures as `HttpError`, timeouts, unreachable servers, other schemes, a batch sent as one `ConcurrentBatch` |
| `miruken-http/tests/policies.rs` (8) | client policies: a header added (also per call with `with_options`), per-call policies before stored ones, none, basic auth reaching the server, pipeline order, answering without sending, `WithClient` |
| `miruken-http/tests/scope.rs` (5) | request contexts: scoped instances per request, `Parts` (method, path, headers) in handlers, the context ended after the response, the extractor rejected without the layer, `router` sending through the request context |
| `miruken-http/tests/auth.rs` (18, `security` feature) | port of Go's `middleware_test` (authorize, anonymous, deny), no credentials with and without `required`, unreadable Basic credentials, no request scope (500), Bearer login and logout with a test module, a failed login's challenge, flows tried in order, flows from the configuration (a missing one is 500); access denied as 401 (anonymous, no subject) and 403 (authenticated), granted, and a `BasicAuth` client end to end |
| `miruken-http/tests/openapi.rs` (29, `openapi` feature) | the schema registry (message and response schemas with their fields, `()` responses, replacing an id, examples, an example of an undocumented type failing the setup, provided by the context); the document (`/process` and `/publish` with their status codes, the request `oneOf`, the response `oneOf` with arrays as `@values`, unregistered response ids, commands only, the error surrogates, examples with their `@type`, no `ApiSchema`); `/openapi.json` and `/docs` (content types, the Swagger UI page, 404 without a schema, merged with `router`, nested under a prefix); the messages of every handler (port of Go's `openapi_test`: operations, examples, base document, ones without a schema or id left out), every `$ref` resolving, registrations over handlers, unique operation names, extra components, OAuth and OpenID Connect schemes, `servers` from the request, Swagger UI's sign-in and bundled files |
| `miruken-http/tests/content.rs` (9) | formats: `Accept` (exact, wildcards, `q`, 406), `Content-Type`, json errors, the client's format; multipart requests (the message and its files, malformed ones), content sent by the client, `Part` and `PartContainer` responses |
| `miruken-http/tests/handler.rs` (13) | ports of Go's `handler_test` and `pipeline_test`: handlers and middleware as instances, functions and resolved types, options, dependencies in axum handlers; unresolved ones, no scope, panics, scoped lifestyles, order, nested pipelines, answering without going on, going on with another composer (handlers, extractors and messages see it) |
| `miruken-http/tests/serve.rs` (13; 11 without `security`) | `serve`, `app` and `Server`: a round trip until the context ends, an address in use, finishing requests when stopped, each timeout (headers, body, handler, a client that doesn't read, idle), the header limit, the installed `Authentication`, and in a pipeline |
| `miruken-http/tests/poly.rs` (12) | end to end (port of Go's `poly_test` `Route` cases): a client context routing to a server on `127.0.0.1:0` with validated `CreateTeam` handlers; send (and the published `TeamCreated` seen by `GetTeamNotifications`), publish, a routed `ConcurrentBatch` with one request, one failing request and a mix, the same through `ctx.batch`, validation errors (422 → `Error::Validation`), an unknown format (415); a `Vec<json::Any>` as an answer, as a message, and both in a routed `ConcurrentBatch` |
| `tests/ui.rs` (1) | `trybuild` compile-fail cases in `tests/ui/`: `#[init]` without a receiver, `&mut self` and `self` by value on `#[handles]`, conflicting lifestyles (`lifestyle = ..` included), `#[derive(Options)]` on an enum or with an unknown option, `#[maps]` with `key`, an empty format or both `to` and `from`, `disposable` with `no_constructor`, `filters_from` given twice or naming a field that isn't a `FilterSet`, `ensure` on a type that isn't an `Effect` |

**Go cases that can't apply.** Every other case of miruken-go's tests has a Rust test. These don't, and the
Rust test file named says so too:

| Go case | File | Why |
|---|---|---|
| `handles_test` PointerIndirect | `tests/handles.rs` | messages are always passed by reference |
| `handles_test` EverythingSpec | `tests/handles.rs` | a second syntax for the same binding; there is one here |
| `handles_test` Metadata/Invalid, Invalid; `provides_test` Invalid | `tests/handles.rs`, `tests/provides.rs` | these don't compile (`tests/ui/`) |
| `handles_test` Execute/Mixed | `tests/handles.rs` | a method has one role |
| `options_test` Errors (Nil Options, Not Struct Options) | `tests/options.rs` | these don't compile |
| `validates_test` Cannot add path outcome directly | `tests/validates.rs` | errors are messages, so an `Outcome` can't be added as one |
| `log_test` Build, verbosity | `tests/logs.rs` | the `tracing` subscriber is global, so no logger is resolved from a context |
| `message_test` Success, Failure | `tests/api.rs` | the `either` monad, `Result` here |
| `runtime_test`, `promise/test`, `either/test`, `internal/*/test` | none | reflection helpers, promises and slices helpers that Rust doesn't need |
| every `feature_test.go` | `tests/setup.rs` | generated handler lists without cases |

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

- **A 100% port, in idiomatic Rust.** Every miruken-go feature, concept and behaviour is ported unless
  Rust can't express it. Port the behaviour, not the Go shape: methods, `async fn`, `Result`, builders,
  traits and macros instead of free functions, promises, struct tags and reflection. `GO_FEATURE_MAP.md`
  tracks every Go package against the port, and `TASKS.md` schedules each remaining gap.
- **No co-author trailers in commits.** Commit messages don't carry a `Co-Authored-By:` line (or any
  other AI attribution trailer), even when a tool adds one by default. Leave it out.
- **Formatting follows rustfmt.** All code, including tests and the proc-macro, is formatted with
  `cargo fmt --all` using rustfmt's default style; there is no `rustfmt.toml`. Don't hand-format around
  it or add `#[rustfmt::skip]` without a stated reason. CI runs `cargo fmt --all --check`, and the
  pre-commit hook rejects unformatted code.
- **No `unwrap`/`expect` in library code.** Propagate failures with `?`, or handle them with `match`,
  `if let` or `let … else`. When a value is "always present", encode that in the types (for example a
  struct with a guaranteed last segment rather than a non-empty `Vec`), or return an error. Both crates
  set `#![warn(clippy::unwrap_used, clippy::expect_used)]`, so CI's `-D warnings` rejects new ones.
  Tests and doctests compile as separate crates and may unwrap; doctests should still prefer `?`.
- **Non-`mod.rs` module layout.** A module with submodules is `foo.rs` next to a `foo/` folder holding
  only the submodules, never `foo/mod.rs`. Every crate sets `#![warn(clippy::mod_module_files)]`, so CI's
  `-D warnings` rejects a new `mod.rs`. Integration tests are separate crates and keep the usual
  `tests/common/mod.rs` for shared fixtures (a `tests/common.rs` would be built as a test of its own).
- **No `unreachable!()` in the proc-macro.** Match exhaustively and return a `syn::Error`, so a bug shows
  up as a compile error at the user's code instead of a panic inside the macro.
- **Extension traits use `async fn`.** Public traits declare `fn x(..) -> impl Future<Output = ..> + Send`,
  so implementors write `async fn`. Where the library needs trait objects, a crate-private object-safe
  twin (`DynFilter`, `DynHandler`, `DynEffect`, `DynBatcher`) with a blanket impl does the boxing.
  `BoxFuture` never appears in what users implement.
- **Errors are specific.** The library reports its own failures with dedicated `Error` variants
  (`Captive`, `TypeMismatch`, `WrongVariance`, `ContextEnded`, `MissingResponse`, `Json(..)`, ..) so they
  can be matched without comparing strings. `Error::Invalid(String)` is reserved for handler authors.
  `Error` and the other enums that may grow are `#[non_exhaustive]`.
- **Every public type implements `Debug`** (`#![warn(missing_debug_implementations)]`), builder types
  are `#[must_use]`, and compile-time assertions keep the core types `Send + Sync`.
- **Prefer methods to free functions** taking the composer first: `ctx.send(..)`, `ctx.stash().put(..)`.
  Free functions are kept where they mirror a well-known API, such as `json::to_vec` and
  `serde_json::to_vec`.
- **Panics are only for programming errors**, such as an empty route or `Routes` with no schemes, and
  are documented in a `# Panics` doc section. The `check_shape` panics run during const evaluation and
  are how a bad `#[policy]` method becomes a compile error.
- **Keep this README current.** Every change that adds or alters behaviour, public API or conventions
  updates the relevant guide section, the status, differences, limitations and tests tables, and gets a
  numbered entry in the development log below.

---

## Internals (for contributors)

Background for implementing the tasks in [TASKS.md](TASKS.md). It describes the code as it is; verify a
detail in the source before relying on it for something subtle.

### Where to change what

| To… | Look in |
|---|---|
| change how a callback reaches handlers | `composer.rs` (`Composer::handle`, `handle_context`, `places`), `setup.rs` (`Registry::handle`, `candidates`, `next_step`, `type_step`, `infer`), `binding.rs` (`HandlerDescriptor::dispatch_bindings`, `provides_guard`, `invoke`) |
| add a dependency (parameter) type | `dependency.rs` (`Dependency`, `DepSpec`, `Lazy` as a model) |
| change how functions are called with resolved arguments | `call.rs` (`Callable`, its `callable!` impls) |
| add a lifestyle or change caching | `lifestyle.rs` (`LifestyleProvider`, `Create`) for a custom one; `binding.rs` (`Lifestyle`, invoke), `context.rs` (`Scope::cell`), `rt.rs` (`InstanceCell`), `waits.rs` (`WaitGraph`) |
| change captive checks | `Composer::captive_holder`, `captive_in`, `checked` (`composer.rs`), `invoke` (`binding.rs`), `layer::walk` |
| add a policy or `Composer` call shape | `policy.rs` (`Policy`, `Variance`, `PolicyRef`), `composer.rs` (`PolicyCall`) |
| add a filter | `filter.rs` (`Filter`, `DynFilter`, `FilterSpec`); `validates.rs` (`Required`) and `api/route.rs` (`Routes`) as models |
| add an error | `error.rs` (`Error` + `Display` + `source`) |
| add a feature module | `feature.rs` (`Feature`), `api/json.rs` (`Feature` + `JsonTypes`) as a model, `Cargo.toml` `[features]` |
| change attributes or generated code | `miruken-macros/src/lib.rs` |
| change how a role attribute works on a free function | `free_function` and `role_attribute!` in `miruken-macros/src/lib.rs` |
| change variance (assignability) | `upcast.rs` (`Upcast`, `Upcasts`), `Binding::is_variant` and `dispatch_bindings` (`binding.rs`), `Registry::candidates` (`setup.rs`), `Scope::provide_own` (`context.rs`), `layer::walk` |
| add a per-call builder | `layer.rs` (`Layer`, `walk`), `composer.rs` (`handle`, the builder methods); `options.rs` for an options type |
| change map formats or `map_into` | `maps.rs` (`Format`, its `Constraint` impl), `callback.rs` (`TargetSlot`, `Target`), `Invocation::target` (`binding.rs`), `composer.rs` (`map_to`, `map_from`, `map_into`) |
| add messaging / transport pieces | `api.rs` (`Message`, `post`/`send`/`publish`, `Feature`), `api/route.rs`, `api/schedule.rs` |

### How a callback is handled

1. **`Composer::handle(cb, greedy)`** (`composer.rs`):
   - fails with `Error::ContextEnded` if the context has ended;
   - with **layers** (`layer.rs`, Go's `BuildUp`): reads the semantics of the layers added since the
     composer was handed over (`broadcast` replaces `greedy`), then `layer::walk` offers the callback to the
     layers, most recent first. A value layer answers a `Provides` for its key, a handler layer dispatches
     to its instances, an interceptor runs with `Proceed` as the rest; options and semantics layers are
     skipped. Each stops by the usual rule or goes on to the next, and the last goes on to
     `handle_context`, which does what follows. Handlers get a copy of the composer whose `boundary` is
     the current layers: for its calls they count as inherited (Go's `Composition`), so their semantics and
     non-reentrant interceptors don't apply again. Best effort is applied to the final result;
   - for callbacks other than `Provides`, inside a batch, first offers the callback to **batchers that are
     handlers** (`Composer::batch_handler`), returning a handled result unless `greedy`;
   - for `Provides` callbacks only, tries the **stash** chain (`api/stash.rs`);
   - then goes through the contexts, from this one to the root (`Composer::places` lists the steps). Each offers its
     **stored values** (`Context::store`, for `Provides` only: `Scope::provide_own`), then its **added handlers**
     (`Context::add_handler`). At the root the **registry** comes before both, except for handlers inserted ahead of
     it: the root's `HandlerList` holds an entry that marks its place (`HandlerKind::Registry`,
     `HandlerList::around_registry`). When no context has anything of its own, the registry is called directly;
   - a value a context provides is rejected with `Error::Captive` if a `single` is being built, or a `rooted` one and
     the context isn't the root (`Composer::checked`, `captive_in`). Nothing else is tried then. The registry's own
     answers are checked in `Binding::invoke`;
   - with an **axis** layer (`Composer::axis`, read like semantics: only above the boundary) other than the default
     `SelfOrAncestor`, the contexts are those on that axis, in its order, and the registry comes once, after them.
2. **`Registry::handle`** (`setup.rs`) visits the registered entries: instances (`Setup::instance`/`shared`)
   and raw `Handler`s (`Setup::raw`) in registration order, then the bindings of the types (`Setup::handler`)
   together, most specific first (Go's inference handler, `policy.go`'s `Less`). `Setup::catch_all` registers a raw
   handler that comes among the types' `any` bindings: the validation adapters, which Go registers as specs taking
   `any`. It stops at the
   first handled result unless `greedy`, and always stops at a stopping result (Go's `result.stop ||
   (result.handled && !greedy)`, stop checked first): a failure, or a handler returning
   `HANDLED_AND_STOP`/`NOT_HANDLED_AND_STOP`. `layer::walk`, `Composer::handle_context`, `infer`,
   `dispatch_bindings` and the batcher and context-handler loops use the same rule, through one
   macro, `offer_each!` (`callback.rs`). `Registry::next_step` turns the candidates into the steps the loop
   offers the callback to (`Step`: a raw handler, an instance's bindings, a constructor, an inference).
   - **Greedy calls fork the callback.** `offer_each!` gives each place it offers a greedy callback to a
     `Callback::fork`: the same callback without results, sharing the one-shot `map_into` target. The forks run through
     `rt::overlap` and are merged in dispatch order, so results keep it however the handlers finish. Forks nest: a
     context loop forks for each context, `dispatch_bindings` for each binding.
   - A call that isn't greedy, or a loop with a single thing to offer the callback to, passes the caller's callback on
     and allocates nothing for this.
   - **The index.** `Setup::build` indexes every binding by policy and key (`PolicyIndex`): `exact` maps a
     key to its `(entry, binding)` positions, and `wild` lists the bindings whose key holds `Key::Any` (`any`,
     open providers, `maps` pairs with an `Any` part) with their `Rank`. `Registry::candidates` merges the
     callback key's exact positions (`Rank::Exact`), those of the keys related to it by a declared upcast
     (`Upcasts::related`, `Rank::Upcast`), the policy's wild ones (`Rank::Wild(n)`, `n` the `Any` parts) and
     every raw handler into `Slot`s. They sort by `(place, rank, entry, binding)`: `place` is the entry's own
     position, except that every type slot comes after all entries. So instances and raw handlers
     come first, in registration order, then the types, most specific first. A single candidate isn't
     sorted. Consecutive slots of an instance go to `dispatch_bindings` together.
   - **Inference** (Go's `infer.go`, `Registry::type_step`). Each slot of a type is a step of its own. A
     matching `Constructor` binding runs directly (`Source::Construct`). The first other matching binding
     triggers `Registry::infer`, with all of the type's non-constructor candidates in rank order, once per
     entry and dispatch (Go's `inferenceGuard`): `next_step` skips the type's later slots. For
     `Provides` it first applies `provides_guard` (open providers, reentry) and refuses the handler's own
     key. `infer` sends `Callback::provides(T).many().explicit()` through the composer, under the frame the
     binding would push for a `Provides` callback, so cycles through the handler's construction are still
     found. `explicit` makes registered instances' constructor bindings decline (Go's `provides.Explicit`).
     Each resolved instance then gets the original callback on the entry's non-constructor bindings
     (`Source::Instance`), stopping at the first handled one unless greedy. A failed resolution fails the
     callback; none means not handled. `without_inference` leaves type entries' non-constructor bindings
     out of the index.
3. **`HandlerDescriptor::dispatch_bindings`** (`binding.rs`) tries the given bindings in the order given.
   `dispatch` (handlers added to a context or in a layer) gives those whose policy and key fit, sorted by
   `Binding::rank`, then declaration order.
   - `Binding::matches` checks the same policy and `key.accepts(cb.key())` (or, for a method binding, a
     declared `Upcast` relating the keys by the policy's variance: `Upcasts::variant`), then the constraints
     (`constraint::check`, Go's `constraintFilter`) against a `HandleContext` over the caller's composer, so
     an implied constraint such as `For<P>` sees the frame of the binding that asked for the dependency.
     `Registry::type_step` uses the same check.
   - Each match is invoked. A **soft** error (`NotHandled`, `Unresolved`) means "this binding doesn't
     apply" and is swallowed; any other error fails the callback.
   - A covariant match through an upcast has its values cast to the requested trait object
     (`Upcasts::cast_outcome`); `invoke` caches a `single`/`scoped` under the binding's own key then, so
     both keys share the instance. A contravariant one gets its input through `Invocation::input_dyn`.
   - `Outcome`s are collected with `Callback::receive`. An `Outcome::Stop(inner)` (a handler method
     returned a stopping `HandleResult`; filters pass it through) is received as `inner` and makes the
     result stop.
4. **`invoke`** (`binding.rs`), in order:
   1. A `Constructor` binding on a registered instance returns the instance (not handled for an
      `explicit` callback).
   2. For `Provides`:
      - open providers skip their own type and speculative loops;
      - otherwise `reentry` detects a cycle (`Error::Cycle`);
      - a `Scoped` or `Rooted` binding under a `single`, or a `Scoped` one under a `rooted`, gives
        `Error::Captive` (`Composer::captive_holder` walks the frames, then the holder a `Lazy` carried);
      - a `Scoped` binding in an ending or ended context, or a `Rooted` one while the root is, gives
        `Error::ScopeInactive`;
      - the composer then **pushes a frame** (key, lifestyle, open flag) onto the resolution stack.
   3. `Single`/`Scoped`/`Rooted` bindings lock their `InstanceCell` (an async mutex) and return the cached
      outcome if present. `Rooted` uses the root scope's cell (`Scope::root`). The lock is held while constructing,
      and the frame is marked as building the cell. `Composer::lock_cell` takes a free lock at once. For a
      contended one it first records in the `WaitGraph` (`waits.rs`, shared by a root context and its children)
      that every instance being built up the chain waits for the cell. If that closes a loop, it fails with
      `Error::Cycle`. A guard removes the record, also when the wait is cancelled.
   4. Filters are created: global and handler-level ones (then a snapshot of the instance's `FilterSet`)
      for every policy except `Provides`, plus the binding's own. `skip_filters` drops the non-required ones. They are sorted by `order`.
   5. `Next::pipe` runs the filters and then the generated binding closure, with an `Invocation` built from
      the last `HandleContext` (so `Next::pipe_with` can replace the composer). For a `Custom` lifestyle,
      steps 4 to 6 are the `Create` future handed to the binding's `LifestyleProvider`, which decides
      whether to await it.
   6. Open-provider results are type-checked. A handled outcome is cached for `Single`/`Scoped`/`Rooted`.

### Composer state

A `Composer` is cheap to clone. It carries:

| Field | What it is |
|---|---|
| `handler` | the registry |
| `scope` | the `Context`: stored values, added handlers, scoped caches, child links |
| `stack` | resolution frames, for cycle and captive detection and `for_type`/`for_graph`; a frame keeps the requested key and what its binding resolves (`FrameOwner`: the provided type, or the constructed handler and its `implements` keys) |
| `batch` | the active batch, if any |
| `stash` | per-call stash frames |
| `filters` | the registry's global filters, for batch handlers and handlers added to a context |
| `layers` | per-call layers (`with`, `with_handler`, `broadcast`, `with_options`, `with_constraint`, `intercept`, ..), most recent first, plus `Setup`'s root layers |
| `boundary` | the layers inherited from the call that handed this composer to a handler |
| `upcasts` | the `Setup`'s declared assignability (`upcast.rs`): matching, the index, stored and layered values |
| `holder` | the captive holder (`single` or `rooted` key) a `Lazy` carried from the resolution that created it |

- `push` (a new frame) keeps everything.
- `detached()` clears only the stack; it is used for the `Context` dependency. `detached_holding()` also
  keeps the chain's captive holder (`holder`); it is used for `Lazy`.
- `with_scope` (child contexts), `with_batch` and `with_stash` replace one field; `with_layer` adds a
  layer. Every one of them keeps the layers.

The batch and stash travel into nested calls automatically, because handlers receive the composer.

### Values, keys and outcomes

- **`Instance`** is an erased `Arc<T>`.
  - `Instance::new(value)` can also expose the value as `&dyn Any` (`value_any()`). `Instance::of(arc)`
    cannot. Erased sending (`api::Message`, output validation) needs `new`.
  - `take::<T>()` only succeeds when the `Arc` is unique, which is why `request::<R>()` works for values a
    handler returns by value.
- **`Key`** is one of:
  - `Type` (`TypeId` and name);
  - `Name` (string keys, such as `#[creates(key = "..")]`; map formats are constraints, `maps::Format`);
  - `Pair` (bivariant `Maps`: source → target);
  - `Any` (a wildcard on a binding, which also makes an open provider).

  `accepts` matches part by part.
- **`Outcome`** is what one binding produced: `NotHandled | Unit | Value | Many | Stop(Box<Outcome>)`.
  `Unit` counts as handled only for contravariant policies, or for a callback carrying a `map_into`
  target (a binding filled it). `Stop` marks an outcome after which dispatch
  stops; `into_parts` splits it off.
- **`HandleResult`** is what a whole dispatch produced, as in Go: handled, stop and an optional error
  (`with_error` also sets stop). `or`/`and` combine them, and two errors become `Error::Multiple`.

### How `#[handler]` generates code

The macro is in `miruken-macros/src/lib.rs`:

0. **Free functions.** `#[handles]`, `#[provides]`, `#[maps]`, `#[creates]`, `#[validates]` and
   `#[policy]` are also real attribute macros, declared by `role_attribute!`. On a function,
   `free_function` rewrites it into `struct f {}` plus a `#[::miruken::handler] impl f` that holds the
   function with its attributes, then stops: stages 1 to 6 run on that impl. On a method with a receiver it
   reports "needs #[handler] on the impl block". Inside a `#[handler]` impl they never expand.
1. **Collecting.** `collect_methods` reads each method's attributes, listed in `METHOD_ATTRS`, into a
   `MethodInfo` with a `Role` (Handles, Provides, Policy, Constructor or Init). It reads parameter
   attributes, listed in `PARAM_ATTRS`, into `ParamInfo`s, and strips both so rustc never sees them. Each
   attribute's options are parsed by `parse_binding_opts(attr, allowed)`, where `allowed` lists the valid
   option names. Add new options there and in `BindingOpts`.
2. **Generating.** `expand` emits `impl Describe for T { fn describe() -> HandlerDescriptor }` plus a
   `__register!` call (link-time discovery).
   - Bindings come from `gen_method_binding` (handles/provides), `gen_policy_binding` (`#[policy]`,
     `#[maps]`, `#[creates]`, `#[validates]`) and `gen_constructor`, with `#[init]` calls from
     `gen_inits`. A method with several `key = ".."` options gets one binding per key.
   - `binding_modifiers` emits builder calls such as `.single()`, `.named(..)`, `.group(..)`,
     `.filter(..)` and `.meta(..)`; `#[handler(meta(..))]` becomes `HandlerDescriptor::meta`, which adds
     the value to every binding, and `filters_from = field` becomes `HandlerDescriptor::filters_from`, with a
     closure borrowing the field.
   - `MethodInfo::has_receiver` records whether the method takes `&self`. `finish_method` always resolves
     the handler, then calls `__this.method(..)` or, with no receiver, `Self::method(..)`.
3. **The binding closure.** `gen_binding` emits `Binding::new(policy, key, name, move |__inv| { ..
   __private::boxed(async move { body; conv }) })`.
   - Per-parameter state is created **once per `describe()`** and cloned into each call: an
     `Arc<DepSpec>`, plus the `#[resolver]` instance.
   - `gen_dependencies` turns parameters into `<T as Dependency>::resolve(..)` futures (or `Resolver::resolve`).
     `await_dependencies` emits `.await?` for a single one. Several are pinned in place with `pin!` and nested as
     `__private::both(a, both(b, c))` (`rt::both`), which overlaps them without boxing. They are awaited where the
     first of them stands among the parameters.
   - Parameters that don't await are read in place. A
     `&HandleContext` parameter (`is_handle_context`) is `__inv.context()`; any other `&T` parameter
     after the input is read from the callback's **attachment** instead (`Callback::attach`), and a
     `&mut T` parameter is the callback's one-shot **target** (`Invocation::target`, for `map_into`),
     which also gives a `#[maps]` method without a return value its output key.
4. **Return values.** `convert` peels the return type **syntactically**: `Result`, `Option` (`None` means
   not handled), `Effects`, `HandleResult`, then `Arc`/`Vec` for providers. In a policy method
   (`ConvCtx::erased`) an `Instance` is the outcome as it is, and its key part stays `Key::Any`. A type
   alias hides this shape; see Known limitations.
5. **Policy shape check.** For `#[policy(P)]`, a `const _: () = __private::check_shape::<P>(..)` makes a
   wrong method shape a compile error. The binding key comes from `__private::policy_key::<P>`.
6. **Generated paths.** Generated code refers to `::miruken::…`.
   - The library itself can use `#[handler]` because of `extern crate self as miruken;` in `lib.rs`.
   - Another crate must depend on the library under the name `miruken`.

### Recipes

- **A new policy:** add a marker type implementing `Policy` with a `Variance`. Methods use
  `#[policy(P)]` (`key = ".."` and `group = ".."` are optional). Calls use `ctx.policy::<P>()`. A short
  attribute such as `#[validates]` is a macro alias that maps to `Role::Policy` with a fixed policy path.
  To add one, put its name in `METHOD_ATTRS` and in `collect_method`'s match, then in the `role_attribute!`
  list and the `pub use miruken_macros::{..}` line in `lib.rs`, so it also works on free functions.
- **A `Composer` method in a feature module:** write an inherent `impl Composer { .. }` block in that
  module. That's allowed within the same crate; see `api.rs`, `validates.rs` and `batch.rs`.
- **A shared service for a feature:** register it with `Setup::instance` as a `#[handler(no_constructor)]`
  type with a `#[provides] fn x(&self) -> Arc<X>`, as `api/json.rs` (`JsonTypes`) does. Wrap it in a
  `Feature` whose `install` adds it, plus any handlers and filters. A feature names
  the ones it needs in `depends_on`, so the application can replace them.
- **A filter:**
  - write `impl Filter` with `async fn next`, and override `required()` if it must survive
    `skip_filters`;
  - ship it globally with `FilterSpec::instance(..)` through `Setup::filter_spec`, or per method with
    `#[filter(instance = expr)]`;
  - orders in use are `filter::stage`: logging 10 (`Routes` just before, at 9), authorization 30,
    validation 50; the default is `i32::MAX / 2`.
- **Erased dispatch** (sending a value whose type is only known at runtime): use
  `Callback::with_input_any(PolicyRef::of::<P>(), key, &dyn Any)`. Add `.attach(&ctx)` to pass context to
  methods, and `.group(..)` to select grouped bindings. Then call `composer.dispatch_callback(cb,
  greedy)`, which is `pub(crate)`, or `composer.handle(&mut cb, greedy)`. See `validates.rs` (`run`) and
  `api.rs` (`dispatch`).
- **Trait objects of a user trait:** keep the public trait `async fn`-shaped
  (`-> impl Future<Output = ..> + Send`). Add a private `Dyn*` twin with a blanket impl that boxes, as
  `filter.rs`, `composer.rs`, `effect.rs` and `batch.rs` do.
- **An error:**
  - add a variant to `Error` with a `Display` arm (and a `source` arm if it wraps something);
  - gate it with `#[cfg(feature = "..")]` when it belongs to a feature, with matching `#[cfg]` match arms;
  - `Error` is `#[non_exhaustive]`;
  - decide whether it is soft (`Error::is_soft`), meaning "this binding doesn't apply".

### Testing patterns

- Tests live in `miruken/tests/<area>.rs`. They `mod common;` for `Counted` and the ready-made message
  types `Foo`, `Bar`, `Baz`, `Bam` and `Boo` (each wraps an atomic counter, with `inc()` and `count()`).
- Use `#![allow(clippy::disallowed_names)]` when tests use `foo`/`bar` names.
- Drive async code with `miruken::block_on(async { .. })`. A file for a feature starts with
  `#![cfg(feature = "x")]`.
- `cargo test` stops at the first failing test binary; use `--no-fail-fast` to see every failure.
- For HTTP, bind servers to `127.0.0.1:0` and read the assigned port.

### Gotchas

- `Option<T>` returned from a handler method means **not handled** when it is `None`. To return "no
  value", use your own type, such as `struct Sent(Option<String>)`.
- Messages must be `Send + Sync`, because handlers may hold them across `.await`.
- **A `single` is cached per binding, and bindings are created by `describe()` at registration.** So a
  singleton is per `Setup`/root context, not process-wide. A handler added with `Context::add_handler`
  gets its own `describe()`, so its `single` bindings are per added instance.
- `Setup::discover()` registers **every** `#[handler]` type linked in, including the library's own
  (`api::Scheduler`, `api::PassThroughRouter`).
- Open providers (`#[provides(any)]`) are offered every `Provides` key, so keep their checks cheap.
- Filters never run for `Provides` (dependency resolution).
- Effects that fail with a soft error are turned into hard errors (`effect.rs`), so a cascade that
  nothing handles doesn't make the original handler look unmatched. Best-effort calls skip that handler instead
  (`Callback::skips`).
- Run several futures that Go would start in a loop and await with `promise.All` through `rt::overlap`. It takes a
  closure returning the next future, not an iterator: a future holding a `Map` over borrowed items fails to
  compile as `Send` ("implementation of `FnOnce` is not general enough"). `rt::both` is the same rule for two futures
  of different types. A new dispatch loop uses `offer_each!`, which applies the stop rule, the forks and the overlap.
  Pin the arguments of `both` (`pin!`): nested calls that hold futures by value would copy them at each level.
- **Never hold a `std::sync::Mutex` guard across `.await`.** Clone what you need out first. Poisoned
  locks are recovered with `PoisonError::into_inner`.
- **Batches:** a `Deferred` awaited inside its own batch returns `Error::AwaitedInBatch` (a thread-local
  guard). `Deferred` is `IntoFuture`, so returning one from an async block doesn't trip clippy.
  Wrap a future that is spawned while the call waits for it in `batch::in_current_batches`, so the guard still
  works on its thread.
- `pub(crate)` APIs (`dispatch_callback`, `HandlerDescriptor::dispatch`, the json `Codec`, `Scope`) are
  **not** available to other crates such as `miruken-http`. If a task there needs one, add a small public
  wrapper in `miruken`.
- The json feature enables serde_json's `preserve_order`, so key order follows declaration order as in
  Go. Tests compare JSON text exactly.

### Go → Rust cheat sheet

| Go | Rust |
|---|---|
| `_ *handles.It, cmd Cmd` | `#[handles] fn f(&self, cmd: &Cmd)`, `fn f(cmd: &Cmd)` when it needs no handler state, or a free `#[handles] fn f(cmd: &Cmd)` |
| `_ *struct{ provides.It; provides.Single }` | `#[provides(single)]` |
| `Constructor(...)` / `Init(...)` / `NoConstructor()` | `#[constructor]` / `#[init]` / `#[handler(no_constructor)]` |
| `*struct{ args.Optional }`, `args.Strict` | `Option<Arc<T>>`, `#[strict]` |
| `key:"x"` / named constraint | `#[provides(key = "x")]` / `#[provides(named = "x")]` + `resolve_named` |
| struct-tag metadata read by a resolver | `#[meta(expr)]` + `DepSpec::metadata::<M>()` |
| `*promise.Promise[T]` | `async fn` / `Future`; `Deferred<T>` for batching; `Lazy<T>` parameter |
| `miruken.MakeCaller(fun)`, then `caller(h, a)` | `ctx.call(\|b: Arc<B>\| async move { .. })`, capturing `a` |
| `miruken.Handler` (interface) | `Handler` trait (raw) or `Composer` (to send) |
| `creates.Key[T](h, "id")`, `_ creates.It `key:"id"`` | `ctx.create_key::<T>("id")`, `#[creates(key = "id")]` (repeatable) |
| `maps.Out[T](h, v, maps.To("fmt", params))` / `maps.From("fmt")` | `ctx.map_to::<T>(&v, "fmt")` (or `Format::to("fmt").param(k, v)`) / `ctx.map_from::<T>(&v, "fmt")` |
| `maps.Format `to:"fmt"`` on a spec | `#[maps(to = "fmt")]` (`from = ..`; `/x`, `x/`, `/re/`, `*`) |
| `maps.Into(h, v, &t)` / `maps.All[T](h, vs)` | `ctx.map_into(&v, &mut t)` / `ctx.map_all::<T, _>(&vs)` |
| `handles.RequestAll[T](h, r)` | `ctx.request_all::<T>(&r)` |
| `FilterProvider` + `Filter` | `Filter` + `FilterSpec` |
| `next.PipeComposer(h)` / `next.Abort()` / `next.Fail(err)` | `next.pipe_with(composer)` / `next.abort()` / `next.fail(error)` |
| `setup.Feature` / `Installer` | `Feature` trait + `Setup::install` |
| `setup.FeatureFunc` / `setup.FeatureSet(a, b)` | a closure / `(a, b)` |
| `DependsOn()` / `b.Tag(t)` / `AfterInstall` | `Feature::depends_on` / `Feature::tag` / `Setup::after_install` |
| `setup.New(..).Context()` / `ctx.End(nil)` with `Bootstrap`s | `Setup::start().await` / `ctx.shutdown().await` |
| `context.AddHandlers` / `Store` | `Context::add_handler` / `Context::store` |
| a handler of an interface, `Resolve[Interface]` | `fn f(e: &dyn Event)` / `resolve::<dyn Event>()`, with the implementors declared (`#[derive(Implements)]`, `upcast!`) |
| `miruken.BuildUp(h, miruken.With(v), miruken.BestEffort)` | `ctx.with(v).best_effort()` |
| `handles.Request[T](miruken.BuildUp(h, miruken.BestEffort), r)` | `ctx.request_optional::<T>(&r)` |
| `miruken.GetOptions[T](h)` / `args.FromOptions` | `ctx.options::<T>()` / a `FromOptions<T>` parameter |
| `api.Post/Send/Publish(h, m)` | `ctx.post/send/publish(&m)` |
| `either.Monad[error, any]` | `Result<Instance, Error>` (`api::Response`) |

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

### 13. Idiomatic-Rust refactor

**Request:** "do 1": the refactor list from the review of how idiomatic the code is.

- **`futures` instead of hand-rolled async helpers.**
  - The network turned out to be reachable, so `futures` 0.3 (without default features; `std`,
    `executor`) was added.
  - `BoxFuture` and `block_on` are re-exports. `join_all` and `catch_unwind` come from `futures`.
  - The `single`/`scoped` once-cell became `futures::lock::Mutex<Option<Outcome>>`, held while
    constructing. It keeps the same guarantees: one construction at a time, and release on cancellation
    or failure.
  - `Deferred` now wraps `futures::channel::oneshot`. It keeps the guard against awaiting inside its own
    batch. `is_settled` takes `&mut self`, and `Settled` is `Unpin`.
- **`async fn` extension traits.**
  - `Filter`, `Handler`, `Dependency`, `Resolver`, `Effect` and `Batcher` declare
    `-> impl Future<..> + Send`, so implementors write `async fn`.
  - Private `Dyn*` twins with blanket impls box them where trait objects are stored.
  - `Composer::new` takes `impl Handler`. `Effects::into_parts` returns an opaque `EffectList`.
  - `Next::abort()` returns a `Result` directly.
  - All test implementations lost their `Box::pin(async move { .. })` wrappers. They were converted with
    a script, plus a few by hand. The script first matched too greedily, across a trait declaration; that
    was caught by the compiler and fixed.
- **`HandleResult` is an enum:** `Handled | NotHandled | Failed(Error)`. Combining keeps the first
  failure. The constructor functions were replaced by the variants, and `is_stop` became `is_failed`.
- **Specific errors.**
  - 22 library uses of `Error::Invalid(String)` became `Captive`, `ContextEnded`, `TypeMismatch`,
    `NoResponse`, `NoInput`, `WrongVariance`, `Unsettled`, `AlreadyTaken`, `AwaitedInBatch`,
    `MissingResponse`, `BatchCanceled` and `Json(JsonError)`.
  - The json module's remote-error surrogate was renamed to `RemoteError`, to free the name for the new
    `JsonError` enum.
  - The `MISSING_RESPONSE` string constant was removed.
  - Five tests that compared message strings now match variants and fields.
- **Methods instead of Go-style free functions.**
  - `api::post/send/publish/*_message/sequential/concurrent/send_routed(&ctx, ..)` became `Composer`
    methods.
  - The `stash_*` functions became a `ctx.stash()` handle, with `drop` renamed to `remove`.
  - `route_to` became `Routed::new`.
  - The composer's internal `send` was renamed `dispatch_callback` to free the name.
- **Polish:**
  - `#![warn(missing_debug_implementations)]`, with `Debug` derived or written for 27 types;
  - `#[non_exhaustive]` on `Error`, `JsonError`, `BindingKind`, `Lifestyle`, `Key` and `json::Options`;
  - `#[must_use]` on the builder types;
  - compile-time `Send + Sync` assertions.
- **Kept on purpose:**
  - the `Outcome` / `validates::Outcome` names, which are module-qualified like `io::Error` and
    `fmt::Error`;
  - the syntactic return-shape detection in the macro, since stable Rust has no specialization (see
    Known limitations);
  - the `json` free functions, which mirror serde_json.
- **Verification:** `cargo fmt --check`, clippy `--all-features --all-targets -D warnings` (one
  `or_default` fix), 140 tests and doctests, the build without default features, and rustdoc without
  warnings (after fixing intra-doc links to the moved functions).

### 14. rustfmt formatting rule

**Request:** add a rule that the code formatting follows rustfmt.

- Added it as the first item under Development → Conventions. It records the existing practice: rustfmt's
  default style, no `rustfmt.toml`, `cargo fmt --all` before committing, enforced by CI's
  `cargo fmt --all --check` and the pre-commit hook.
- No code changes; `cargo fmt --all --check` passes.

### 15. Remaining work as autonomous tasks

**Request:** a list of autonomous tasks in a `TASKS.md` file, covering all the remaining work identified
so far. Each task needs no prior context, takes 30 minutes or less, and can be worked by a less capable
model.

- Collected the remaining work from this README (Status, Differences, Known limitations, Possible next
  steps) and from the Go packages not yet ported. Skimmed the Go `logs`, `config`, `security`
  (2,279 lines), `api/http` (3,560 lines) and `api` mime/parts/multipart code to split them into small
  steps.
- Checked which Rust crates the tasks name are available and current: tokio 1, axum 0.8, reqwest 0.13,
  tower 0.5, tracing 0.1, tracing-subscriber 0.3, jsonwebtoken 12, mime 0.3, config 0.15, validator 0.21,
  garde 0.23, schemars 1. `multer` 4 is only a release candidate, so the tasks use 3.
- `TASKS.md` has:
  - shared ground rules (project overview, where the Go reference lives, key APIs, conventions, and a
    definition of done that includes the CI commands and a README log entry);
  - an index with dependencies;
  - 39 tasks in groups: core gaps (C1–C8), validation adapters (V1–V2), logging (L1–L2), config (G1–G3),
    security (S1–S9), content and multipart (P1–P3), HTTP in a new `miruken-http` crate (H1–H9) and
    OpenAPI (O1–O3);
  - a "Decisions needed" list of items that shouldn't be picked up autonomously.
- **Design choices made while splitting the work:**
  - `tracing` spans replace Go's named loggers;
  - configuration is loaded through a `Load<T>` dependency type;
  - HTTP goes in its own crate so the core stays runtime-agnostic;
  - status codes come from an overridable `Maps` mapping, as in Go;
  - OpenAPI is generated as `serde_json` with schemas from schemars.
- No code changes.

### 16. Internals notes for task implementers

**Request:** write into the README any context that can help implement the tasks.

- Added a top-level **Internals (for contributors)** section before this log. Its parts are:
  - a "where to change what" table;
  - the exact path of a callback: `Composer::handle` (ended check, stash, stored values) →
    `Registry::handle` (registration order) → `HandlerDescriptor::dispatch` (declaration order, soft
    errors) → `invoke` (constructor shortcut, cycles and open providers, captive check, frame push,
    instance cell, filters, pipe, caching);
  - the composer's fields and which operations keep them;
  - `Instance`/`Key`/`Outcome`/`HandleResult` semantics;
  - the macro's stages (collect → expand → `gen_binding`/`gen_dependencies`/`convert`, `check_shape`,
    `::miruken` paths);
  - recipes for policies, `Composer` methods in modules, feature services, filters (including the
    order bands in use), erased dispatch, `Dyn*` twins and errors;
  - testing patterns;
  - gotchas: `Option` means not handled, a `single` is per `Setup`, `discover()` includes the library's
    own handlers, never hold a mutex across `.await`, and `pub(crate)` APIs aren't visible to other
    crates;
  - a Go → Rust cheat sheet.
- Each claim was checked against the current source: the invoke order, the composer's `handle`, the
  macro's function names, the filter orders, when `describe()` runs, and `tests/common`.
- TASKS.md's ground rules now tell workers to read this section before their first task.
- No code changes.

### 17. C1: run the core under tokio

**Request:** TASKS.md C1, "Run the core under tokio".

- Added `tokio` 1 (`rt-multi-thread`, `macros`, `time`) as a dev-dependency only, so the library stays
  runtime-agnostic.
- New `miruken/tests/tokio.rs`, every test on `#[tokio::test(flavor = "multi_thread", worker_threads = 4)]`:
  - an async `#[handles]` method awaiting `tokio::time::sleep`;
  - 32 `tokio::spawn`ed tasks, each with a cloned `Composer`, resolving a `#[handler(single)]` whose async
    constructor sleeps: exactly one construction, all `Arc`s `ptr_eq`;
  - a batch whose closure returns two `Deferred`s, awaited after the batch; the batcher's `complete`
    also sleeps;
  - **added beyond the task:** awaiting a `Deferred` inside its batch after tokio sleeps, which let the
    task resume on another worker thread. The batch guard is a thread-local, so this was the one real
    risk. It still fails with `Error::AwaitedInBatch`, because `Configuring` sets the marker on every
    poll rather than once;
  - `ctx.concurrent(..)` with handlers sleeping 150, 100 and 50 ms: responses keep request order, the
    handlers finish shortest first, and the whole call takes well under the 300 ms a sequential run needs.
- Removed the "Not tested under tokio" known limitation; the Async guide now points at the tests.
- No library changes were needed: all five tests passed on the first run.
- **Verification:** the tokio tests passed 5 runs in a row. `cargo fmt --all --check`, clippy
  `--workspace --all-features --all-targets -D warnings`, `cargo test --workspace` with all features and
  with no default features, and `cargo doc --no-deps -p miruken` (no warnings) all pass.

### 18. Tasks for nested polymorphic json

**Request:** asked whether json decoding handles `@type` discriminators, then whether nested
polymorphic types could be supported, then to add that capability to the end of TASKS.md.

- **Current state:** discriminators are handled for the top-level value, array elements and the slots
  inside the api surrogates. Fields of user structs can't hold "any registered type": a nested
  `@type` reaches serde unchanged. Typed decoding also checks only that the id is registered, not that
  it names the requested type.
- **Design chosen:** serde impls get no context, but serde's traversal is synchronous, so the codec
  installs the type registry in a thread-local for the span of each `to_value`/`from_value` call, and
  new field types read it. `typetag` was rejected (separate link-time registry, no `@values`/`$type`),
  and so was `DeserializeSeed` (a hand-written impl in every containing type).
- **Added to TASKS.md** a new group, J:
  - J1: the thread-local, `json::Any` and `Poly<T>` fields;
  - J2: trait-object fields, with casts declared at registration (`implements::<dyn Trait>`).
- **Limitation recorded in the tasks:** nested values can't use the async `#[maps]` serialization or
  `type:info` overrides.
- No code changes.

### 19. C2: `Cascade::with_handler`

**Request:** TASKS.md C2, "`Cascade::with_handler`".

- `Cascade` gained `handler: Option<Composer>` and a `with_handler(composer)` builder. `apply` sends
  through that composer when set, otherwise through `HandleContext::composer` as before. `Debug` shows
  whether a handler is set rather than the composer itself.
- New test `cascades_can_target_another_composer` in `tests/effects.rs`: a `#[handler(no_constructor)]`
  instance in context A holds context B's composer and cascades `Bar` to it. B's `BarCounter` counts one,
  A's counts zero. The handler needed `no_constructor`, since it holds a `Composer` and has no `Default`.
- README: the Effects guide shows `with_handler`; `Cascade.WithHandler` is removed from the "not ported"
  row of Differences; the Tests table count is updated.
- **Verification:** `cargo fmt --all --check`, clippy `--workspace --all-features --all-targets
  -D warnings`, `cargo test --workspace` with all features and with no default features, and
  `cargo doc --no-deps -p miruken` (no warnings) all pass.

### 20. Optional `&self` on handler methods

**Request:** make the `&self` receiver optional, so stateless handlers are plain associated functions.

- `miruken-macros/src/lib.rs`: `MethodInfo` gained `has_receiver`. `#[handles]`, `#[provides]` and the
  policy attributes no longer require `&self`. `#[init]` still does, with the clearer message
  "#[init] needs a `&self` or `&mut self` receiver". `&mut self` and `self` by value are still errors.
- `finish_method` still resolves the handler for every method, so behaviour is identical. A method
  without a receiver is called as `Self::method(..)` instead of `__this.method(..)`.
- New `miruken/tests/stateless.rs` (5 tests): handles and provides without `self` and with a dependency;
  an async method; a transient handler's `#[constructor]` still runs for a method without `self`; a
  `single` handler is built once across calls; a `#[maps]` method without `self`.
- **Cleanup:** removed the unused `&self` from the 81 handles/provides/policy methods whose bodies never
  used it, in the library, the tests and the doc examples. The full suite gives the same results as before
  (151 passing, with all features and with none), which is what identical behaviour looks like.
- README: the Guide explains the optional receiver, the attribute table and the cheat sheet mention it,
  the examples drop the unused `&self`, and the Tests table and the test count are updated. TASKS.md's
  ground rules note it.
- **Verification:** `cargo fmt --all --check`, clippy `--workspace --all-features --all-targets
  -D warnings`, `cargo test --workspace` with all features and with no default features, and
  `cargo doc --no-deps -p miruken` (no warnings) all pass.
- Free functions with `#[handles]` were not supported by this change; entry 22 adds them.
- **Decision:** the first version skipped resolving the handler for a method without `&self`. That was
  reverted so a method's signature can't change construction, lifestyle or cycle checks: a method
  without `&self` is a style choice, not an optimization.

### 21. Review of the optional `&self` change

**Request:** review entry 20's refactor and apply the improvements.

- The macro's receiver errors now mention the no-receiver option: `self` by value (or a typed `self`)
  gets "handler methods take `&self` or no receiver", and the `&mut self` message says "or no receiver".
- `finish_method` lost a leftover `let this = quote!(..)` binding from the first version; the handler
  resolution line is inline again.
- New `miruken/tests/ui.rs` runs `trybuild` (a new dev-dependency) over `tests/ui/*.rs`, pinning the
  three receiver errors. The expected `.stderr` files depend on rustc's diagnostic format; regenerate
  them with `TRYBUILD=overwrite cargo test -p miruken --test ui` after a toolchain upgrade if needed.
- `tests/stateless.rs` gained `#[creates]` without `self`. Validators, filters, `#[policy(P)]` and
  `&dyn Any` handlers without `self` were already covered by the converted tests.
- The `reserve` examples in the Effects guide and in `effect.rs` take `&self` again: the real method
  stores the reservation in handler state.
- **Verification:** `cargo fmt --all --check`, clippy `--workspace --all-features --all-targets
  -D warnings`, `cargo test --workspace` with all features and with no default features, and
  `cargo doc --no-deps -p miruken` (no warnings) all pass.

### 22. Role attributes on free functions

**Request:** support `#[handles]` on free functions, and likewise `#[provides]`, `#[validates]` and the
other role attributes.

- `miruken-macros/src/lib.rs`: `handles`, `provides`, `maps`, `creates`, `validates` and `policy` are now
  real attribute macros (via a `role_attribute!` helper) re-exported from `miruken`. On a free function
  `free_function` rewrites
  `#[handles] fn greet(..) { .. }` into `#[derive(Default, Debug)] struct greet {}` plus
  `#[miruken::handler] impl greet { #[handles] fn greet(..) { .. } }`, so all existing machinery (injection,
  filters, lifestyles, discovery, the optional `&self` from entry 20) applies unchanged and nothing in the
  generator changed.
- Inside a `#[handler]` impl the attributes never expand, because `#[handler]` strips them first. On a
  method of an impl that lacks `#[handler]`, the macro reports "#[handles] on a method needs #[handler] on
  the impl block" instead of an unknown-attribute error.
- **Design choices:** the function becomes a type of the same name, the actix/rocket pattern, so it is
  registered with `.handler::<greet>()`. The struct uses braces: a unit struct also exists as a value, and
  the first test failed because a parameter named `prefix` was read as the unit struct `prefix`. Alternatives
  considered: keeping the function callable under its own name and generating a differently named type,
  which would make registration awkward.
- `miruken/src/lib.rs` re-exports the macros. Two intra-doc links to the `validates` module became
  `mod@validates`, since the module and the macro now share a name in different namespaces.
- New `miruken/tests/functions.rs` (8 tests): handles with injected dependency, provides with `single`,
  async function, `#[maps]`, `#[validates]`, `#[filter]` plus doc comments on a function, calling the
  function as `greet::greet(..)`, and `discover()` finding free functions.
- **Go:** I could not confirm how miruken-go registers plain functions, so these semantics are the port's own.
- **Verification:** `cargo fmt --all --check`, clippy `--workspace --all-features --all-targets
  -D warnings`, `cargo test --workspace` with all features (159 tests including doctests) and with no
  default features, and `cargo doc --no-deps -p miruken` (no warnings) all pass.

### 23. Doctests for `Handler`, `Filter` and `Composer::batch`

**Request:** turn three `ignore`d doc examples into real doctests.

- `Handler` (`composer.rs`): a complete `Echo` raw handler that answers a `Ping`, registered with
  `Setup::raw` and called with `request`.
- `Filter` (`filter.rs`): a `LogFilter` attached with `#[filter(LogFilter)]` to a free-function handler.
- `Composer::batch` (`batch.rs`): the batch call from the docs, with the batcher and handler hidden by
  `# ` lines. It asserts that the deferred result settles when the batch completes.
- Left `ignore`d on purpose: the `Effects` example (needs a reservation, a stateful handler and an `Effect`
  type), the `api::route` example (a fragment inside a larger setup) and the macro's expansion sketch.
  They show a shape, not a runnable program.
- **Verification:** `cargo test --doc` passes with 10 tests (2 ignored in `miruken`, 1 in the macros crate).
  fmt, clippy `-D warnings`, the full suite and `cargo doc` also pass.

### 24. C3: batch tags

**Request:** port Go's batch tags (`Batch(handler, configure, tags...)`, `ShouldBatch`, `GetBatch(handler, tags...)`).

- `BatchState` keeps the batch's tags (`Vec<&'static str>`); `should_batch(tag)` is true when the list is
  empty or contains the tag, as in Go.
- `Composer::batch_tagged(tags, configure)` starts a tagged batch; `batch` now calls it with no tags.
- `Composer::batcher_tagged::<B>(tag)` returns `None` for a tag the batch doesn't accept, otherwise behaves
  like `batcher::<B>()`. It takes one tag rather than Go's variadic list.
- **Go discrepancy:** Go's `GetBatch` checks `ShouldBatch(tag)` but on a rejected tag only `break`s out of
  the tag loop, then returns the batcher anyway, so in Go tags never filter anything. The port implements
  the evident intent (and this task's spec): a rejected tag gives `None`.
- `batcher::<B>()` ignores tags, matching Go's `GetBatch` with no tags.
- Tags are `&'static str` rather than Go's `any`: string literals cover the tested uses and keep the API simple.
- **Tests** (`tests/batch.rs`): an untagged batch gives the same batcher for any tag; a batch tagged
  `["email"]` batches `"email"` notifications but handles `"sms"` immediately; completion still runs and
  delivers only the tagged work.
- **Verification:** `cargo fmt --all --check`, clippy `--workspace --all-features --all-targets -D warnings`,
  `cargo test --workspace` with all features and with no default features, and `cargo doc --no-deps -p
  miruken` (no warnings) all pass.

### 25. C4–C8: batch handlers, context handlers, rooted lifestyle, untyped json arrays

**Request:** TASKS.md C4 (batchers that are also handlers), C5 (handlers added to a child context), C6 and
C7 (rooted scoped lifestyle: core, then macro option and tests) and C8 (decode untyped json arrays into
`Vec<Instance>`).

- **Global filters on the composer.** C4 and C5 dispatch handler instances outside the registry, and the
  registry's global filters weren't reachable from `Composer`. `Setup::build` now shares them
  (`Arc<[FilterSpec]>`) with the registry and the root composer (`Composer::filters`), so batch handlers
  and context-added handlers get the same global filters as registered ones. `Composer::new` over a raw
  handler has none. Both paths go through `Composer::dispatch_instances`, which mirrors `Registry::handle`
  (registration order, stop at a failure, stop at the first handled result unless greedy).
- **C4.** The batch `Entry` gained an optional `(Arc<HandlerDescriptor>, Instance)`.
  `Composer::batch_handler::<B: Batcher + Describe + Default>()` stores `B::describe()`; a batcher first
  fetched with `batcher::<B>()` gains the descriptor when `batch_handler` is called for it later.
  `Composer::handle` offers non-`Provides` callbacks to these handlers first (cloned out of the batch mutex,
  so no lock is held across `.await`). A failure or a non-greedy handled result returns at once; otherwise
  the normal path continues. Go returns any handled result even when greedy; the port follows the task and
  lets greedy calls reach the registered handlers too. Once the batch completes, the handlers no longer
  apply.
- **C5.** `Scope` gained `handlers`; `Context::add_handler` / `add_shared_handler` push
  `(Arc::new(T::describe()), Instance::of(arc))`. `Composer::handle` dispatches the scope chain's handlers
  (nearest scope first) after the stash and stored values and before the registry. A value they provide
  to a `single` under construction is rejected with `Error::Captive { stored: true }`, like a stored
  value, since it comes from a context. `Scope::end` drops them.
- **C6.** `Lifestyle::Rooted` and `Binding::rooted()`. `Scope::root()` (the old constructor of that name
  became `Scope::new_root()`) walks `parent` to the top, and `invoke` uses the root scope's cell for a
  rooted binding. The captive rule treats rooted as scoped. Go also refuses a rooted instance that depends
  on a non-rooted scoped one; that isn't ported and is listed under Known limitations.
- **C7.** The macro's `single: bool, scoped: bool` pairs became one `Option<LifestyleOpt>` (`Single`,
  `Scoped`, `Rooted`). `rooted` is accepted wherever `scoped` is (`#[handler(..)]`, `#[provides(..)]`,
  `#[constructor(..)]`), and any two lifestyles give the one conflict error, now "`single`, `scoped` and
  `rooted` are mutually exclusive". A trybuild case (`tests/ui/lifestyle_conflict.rs`) covers it.
- **C8.** The task named `Json::from_slice_many_any`, but the decoding methods are `decode_slice_*`, so it
  is `Json::decode_slice_many_any` (async, like `decode_slice_any`) plus `decode_reader_many_any`. It accepts
  a plain array or a `{"@type": "[]id", "@values": [..]}` wrapper. Elements with their own discriminator use
  `decode_poly`. The others take the wrapper's element type when it is registered (Go's `[]test.TeamData`),
  or decode as `decode_poly` does for `[]interface {}`. A wrapper id that isn't `[]..` or a non-array is
  `JsonError::Malformed`, and an unknown element id is `JsonError::UnknownTypeId`.
- **Tests:**
  - `tests/scoped.rs` (+7): a hand-written `Describe` with `.rooted()`; `#[handler(rooted)]`,
    `#[constructor(rooted)]` and `#[provides(rooted)]` shared by children and the root; release with the
    root but not with a child; a `single` capturing a rooted instance; context-added handlers visible to the
    child and grandchild but not the root or a sibling; context-added providers feeding a registered type,
    nearest first, and captive for a `single`; release on `end()`.
  - `tests/batch.rs` (+2): a `#[handler]` batcher answering requests inside a batch after `batch_handler`,
    the registered handler before that and outside the batch; a plain batcher becoming a handler,
    `no_batch`, greedy commands.
  - `tests/json.rs` (+1): `[{"@type":"test.TeamData",..},"text",5]`, the wrapped forms and the errors.
- The Status line's test count was stale (155, actually 158); it is now 168.
- **Verification:** `cargo fmt --all --check`, clippy `--workspace --all-features --all-targets -D warnings`,
  `cargo test --workspace` with all features and with no default features, and `cargo doc --no-deps -p
  miruken` (no warnings) all pass.

### 26. V1–V2: validation adapters for `validator` and `garde`

**Request:** TASKS.md V1 (validation adapter for the `validator` crate) and V2 (validation adapter for the
`garde` crate).

- `validates.rs` became `validates/mod.rs` with `validator.rs` and `garde.rs` submodules, gated by the new
  `validator` (`validator` 0.21 with `derive`) and `garde` (`garde` 0.23 with `derive`) features.
- **Shape.** `ValidatorAdapter<T>` / `GardeAdapter<T>` (`PhantomData<fn() -> T>`, so they are `Send + Sync`
  whatever `T` is) implement `Handler`: under `Validates`, when the input is a `T` and the callback carries a
  `Validation` attachment, they run the crate's `validate()` and add each error to the outcome, then return
  `Handled`. Go's govalidator adapter returns `HandledAndStop` on failure; here other validators still run, so
  `#[validates]` methods and the adapter both report. The adapters also implement `Feature` (installing
  themselves with `Setup::raw`), and `validates::{validator,garde}::register::<T>()` returns them, so setup
  reads `.install(validates::validator::register::<T>())`.
- **Paths.** `validator` nests `ValidationErrorsKind::{Field, Struct, List}`; the adapter walks it, joining
  `parent.field` and `field[i]`, and maps the `__all__` key (struct-level `schema` errors) to the parent path.
  Messages fall back to the error `code`. `garde`'s `Path` already displays as `a.b[0].c`, which
  `Outcome::add_error` parses, so the garde adapter just stringifies it. garde types need
  `T::Context: Default`.
- **Naming.** The submodules are called `validator` and `garde`, the same as the crates, so they refer to the
  crates as `::validator` / `::garde`.
- **Tests:** `tests/validates_validator.rs` and `tests/validates_garde.rs` (5 each, `#![cfg(feature = ..)]`):
  valid values; `name`, `address.city` and `lines[1].quantity` errors (and none at `lines[0]`); running
  alongside a `#[validates]` method; other types ignored; the filter accepting a valid command and rejecting
  an invalid one with `Error::Validation`. Each module has a doctest.
- **Verification:** `cargo fmt --all --check`, clippy `--workspace --all-features --all-targets -D warnings`,
  `cargo test --workspace` with all features and with no default features, and `cargo doc --no-deps -p
  miruken` (no warnings; also with `--all-features`) all pass.

### 27. L1–L2: `logs` with `tracing`

**Request:** TASKS.md L1 (`logs`: tracing filter and feature) and L2 (`logs`: tests).

- New `logs` feature (`tracing` 0.1, optional) and `miruken/src/logs.rs`: `Emit` (a `Filter`) and `Feature`
  (`new()` at `INFO`, `.level(..)`), which installs `FilterSpec::instance(Emit)` globally. Go's `logs`
  provides a `logr.Logger` per handler, named after its type; the port opens a `miruken.handle` span instead,
  with `handler` and `callback` fields, and handlers log with plain `tracing` macros that nest inside it. So
  there is no logger factory to port.
- **Policy check.** The filter applies only when `ctx.callback.policy().is::<Handles>()` (Go's
  `AppliesTo(*handles.It)`); other callbacks just pipe.
- **Span level.** `tracing::span!` needs a constant level, so `Emit::span` matches on the configured level and
  calls `trace_span!` .. `error_span!`. The events keep fixed levels (`debug` handling, `info` completed,
  `error` failed), as the task specifies; Go logs all three at the configured verbosity.
- **Order** 500 (`logs::FILTER_ORDER`, exported with `logs::SPAN_NAME`), outside validation's 1000, matching
  Go's `FilterStageLogging` coming before validation.
- Duration is `duration_us` (`u64` microseconds, saturating) instead of Go's formatted timespan.
- **Tests:** `tests/logs.rs` (7, `#![cfg(feature = "logs")]`) records events with a small
  `tracing_subscriber::Layer` that stores each event's level, message, fields and enclosing spans (span fields
  are kept in the span's extensions), installed with `tracing::subscriber::with_default` around `block_on`.
  It covers: a smoke test; "handling" (debug) and "completed" (info, `duration_us`) nested in the span with
  `handler` ending in `Shipping` and `callback` naming `Ship`; "failed" (error) carrying the error text; a
  handler's own `info!` nested in the span; `provides` producing no span or events; `.level(TRACE)`; and
  nothing recorded without the feature installed. Two doctests (module and `Feature`).
  `tracing` and `tracing-subscriber` (no default features; `registry`, `std`) are dev-dependencies.
- **Verification:** `cargo fmt --all --check`, clippy `--workspace --all-features --all-targets -D warnings`,
  `cargo test --workspace` with all features and with no default features, and `cargo doc --no-deps -p
  miruken` (no warnings; also with `--all-features`) all pass.

### 28. G1–G3: `config`

**Request:** TASKS.md G1 (`config`: provider trait, `Load<T>` dependency, feature), G2 (port the Go provider
tests) and G3 (adapter for the `config` crate).

- New `config` feature (`= ["json"]`, reusing `serde_json`) and `miruken/src/config.rs`: `Provider`,
  `ValueProvider`, `Settings`, the `Path` / `Flat` metadata, `Load<T>`, `ConfigFactory` and `Feature`. The
  factory is provided by a private `Configs` handler instance, like `JsonTypes`. `Error::Config(String)` is
  new, behind the feature.
- **Metadata.** The task suggested `config::Path("server")`; Go's `,flat` option became a separate `Flat`
  marker, since `#[meta]` values stack. An empty path is the root, as in Go.
- **Flat** flattens nested objects into dotted keys and keeps arrays as values, which is what koanf's
  `FlatPaths` does with the `path` tag; Go's flat test and its `Repository` method port directly.
- **Unknown paths** read as `null` and fail with `Error::Config` (naming the type and path) unless the type
  accepts `null`. G2 asked to choose between `Unresolved` and `Config`: `Unresolved` is soft, so a missing
  configuration would silently make a handler not match and surface as `NotHandled`, far from the cause. Go's
  `Validate` scenario loads a missing path into a zero `AppConfig` and fails validation; serde has no zero
  values, so the port fails validation on a present path without `env` (`services`) and tests the missing
  path separately.
- **Caching** keys on `(TypeId, Option<String>, flat)` and stores `Instance`s. The lock is a std `Mutex`
  that is never held across `.await` (providers are synchronous). Two racing first loads both deserialize;
  the first cached wins, so callers still share one `Arc`.
- `Settings` has impls for the primitive and json types so that Go's `env string` and `map[string]any`
  parameters port as `Load<String>` / `Load<Value>`, plus `Option`, `Vec` and string-keyed maps.
- `Composer::config` / `config_flat` load outside a handler (Go's `provides.Type[T](h, &config.Load{..})`),
  defined in `config.rs`.
- **`config-rs`** (`= ["config", "dep:config_rs"]`, `config` 0.15 without default features, with `json` and
  `toml`): `ConfigRsProvider` reads the root with `try_deserialize::<Value>()` and paths with
  `get::<Value>(path)`, maps `ConfigError::NotFound` to `null`, then applies `convert_slices` and flattening.
  Go applies `ConvertSlices` only through its koanf merge function; the adapter applies it to every load,
  since the `config` crate has no merge hook. The submodule is `config/config_rs.rs` and refers to the crate
  as `::config_rs`.
- **Problems hit:** the `config` crate lowercases environment keys (and its `convert_case` runs after
  that), so Go's `Env` scenario uses lowercase field names; environment values are strings unless
  `try_parsing(true)`. Tests use `Environment::source(Some(map))` instead of the real environment.
- **Tests:** `tests/config.rs` (18) and `tests/config_rs.rs` (4), see the Tests table; doctests on the
  module and on `ConfigRsProvider`.
- **Verification:** `cargo fmt --all --check`, clippy `--workspace --all-features --all-targets -D warnings`,
  `cargo test --workspace` with all features and with no default features, and `cargo doc --no-deps -p
  miruken` (no warnings; also with `--all-features`) all pass.

### 29. S1–S4: `security`

**Request:** TASKS.md S1 (`security`: `Subject` and principals), S2 (`Authorizes` policy and
`Composer::authorize`), S3 (authorization filter and `Error::AccessDenied`) and S4 (`security::login`:
callbacks, `Module` trait, flow configuration).

- New `security` feature (`= ["dep:serde", "dep:serde_json"]`, both already optional dependencies, needed
  only by the login configuration) and `miruken/src/security/{mod.rs, authorizes.rs, login.rs}`.
  `Error::AccessDenied { action }` and `Error::Login(String)` are new, behind the feature; neither is soft.
- **Principals.** `Principal: Any + Send + Sync + Debug` with only `name()`. Equality, `as_any`, `is` and
  `downcast_ref` are inherent on `dyn Principal`, using trait upcasting to `dyn Any`, so implementors write
  one method. `find::<P>()` upcasts `Arc<dyn Principal>` to `Arc<dyn Any + Send + Sync>` and downcasts.
  The standard principals are string newtypes generated by a local macro.
- **Subject.** A struct rather than a trait (Go has one mutable implementation and the system one); the
  system subject is a flag plus a `OnceLock<Arc<Subject>>`. Mutating it panics with Go's message
  ("system subject is immutable"), documented under `# Panics`: it's a programming error. Credentials are
  `Instance::new` values so they can be compared by downcasting; the credential methods are generic over
  `C: PartialEq` (`add_credential`, `add_credentials`, `remove_credential`, plus `remove_credentials::<C>()`
  and `credential::<C>()`). `remove_principals` and `has_all`/`has_any` take `&[&dyn Principal]`, which
  array literals of mixed types coerce to.
- **Authorize.** `authorize_any` builds `Callback::with_input_any(PolicyRef::of::<Authorizes>(), ..)` and
  calls `Composer::handle` directly (rather than `PolicyCall::request`) so "not handled" is told apart from
  a handler's `NotHandled` error. A handled callback without a `bool` result is `NoResponse` or
  `TypeMismatch`. Go reads `Options` from the handler chain; the port takes them per call
  (`authorize_with`) or resolves an `AuthorizeOptions` stored in the context, which is how a context turns
  `require_policy` on for the filter.
- **Filter.** Go's filter reads required principals from binding metadata; the port has no binding
  metadata, so they are given to the filter (`Required::principals([..])`, `.principal(p)`). The filter is
  `required` like Go's `Required()`. A missing subject aborts (not handled), matching Go's unresolved
  `subject` argument. The system check is `has_all(&[&System])`, as in Go, so any subject carrying `System`
  passes. Constraint arguments (`Access(h, action, "fast")`) are not ported.
- **Login.** `Module` is an `async fn` trait with a private `DynModule` boxing twin (allowed dead until S5's
  login context uses it). `ModuleEntry`/`Flow`/`Configuration` derive `Deserialize` (with `Module`/`Options`
  aliases for Go-cased json). `NameCallback`/`PasswordCallback` keep their answer in a `Mutex<Option<..>>`
  because handlers get `&T`; `clear_password` zeroes the bytes. Their `Debug` hides the password.
  `NameHandler`/`PasswordHandler` are `#[handler(no_constructor)]` types registered as instances.
- **Problems hit:** none worth noting; all 32 tests passed on the first run.
- **Tests:** `tests/security.rs` (32), see the Tests table; doctests on the module, `Principal`,
  `Required` and `security::login`.
- **Verification:** `cargo fmt --all --check`, clippy `--workspace --all-features --all-targets -D warnings`,
  `cargo test --workspace` with all features and with no default features, and `cargo doc --no-deps -p
  miruken` (no warnings; also with `--all-features`) all pass.

### 30. S5–S9: login context, password, jwt and jwks

**Request:** TASKS.md S5 (`security::login`: login `Context`), S6 (port the Go login tests), S7
(`security::password`: password login module), S8 (`security::jwt`: JWT login module) and S9
(`security::jwt`: JWKS key set).

- **Creating modules by name.** `PolicyCall::resolve_key::<T>(key)` is new (`resolve_many` now delegates to
  a shared `resolve_with(output_key, many)`), and `#[creates]` accepts `key = ".."` like `#[maps]` and
  `#[policy]` do, so a module factory is `#[creates(key = "login.pwd")]`. Factories return `AnyModule`, a
  public type-erased wrapper over the private `DynModule` twin (no longer dead code), so users never name the
  boxed trait.
- **Module options.** The task suggested a callback attachment read as `&ModuleOptions`. That doesn't work
  for `#[creates]`: the macro treats a covariant method's first `&T` parameter as the callback input, and the
  `check_shape` const assertion then rejects the method. The context instead puts a `ModuleOptions` in a
  fresh stash frame (`Composer::with_stash`) and the factory takes `Arc<ModuleOptions>` as an ordinary
  dependency, the analogue of Go's `BuildUp(h, With(opts))`. `get_ignore_case` serves Go's
  `strings.ToLower` option matching.
- **Context.** `Context::new(flow)` validates and returns `Result` (Go panics). Modules are created on the
  first login and kept, because they remember what they added for logout. Errors from loading the flow,
  creating a module or a module's login are wrapped in the new `Error::LoginFailed(Box<Error>)` (displayed
  `login failed: {cause}`, like Go's `login.Error`); logout errors and "login must succeed first" are not.
  Unlike Go, `logout` forgets the subject so a later `login` starts over. `login_with(subject, composer)` was
  added so a subject that already carries a credential (a jwt `Token`) can be logged in.
  `Context::from_config(path)` (config feature) loads the flow lazily with `composer.config::<Flow>`. `Flow`
  now deserializes `null` as an empty flow and implements `Settings` (as does `Configuration`) with the flow
  checks, so Go's "No Modules" case gives exactly `login failed: config: flow requires at least one module`.
- **Password.** `Verifier`, `Credentials` (XOR-fold comparison, early exit on a length mismatch,
  documented), a `Password` credential that zeroes its bytes on drop, and `LoginModule::from_options` porting
  Go's `Init` (object or array `credentials`, trimmed, with Go's error names as `Error::Login` messages).
  Verifiers are injected as `Vec<Arc<dyn Verifier>>`. As in Go, wrong credentials are not an error.
- **JWT.** Feature `jwt = ["security", "dep:jsonwebtoken"]`; `jsonwebtoken` 12 needs a crypto backend, so
  it uses `default-features = false, features = ["rust_crypto"]` (pure Rust; `aws_lc_rs` would need a C
  build). `KeySet` is an `async fn` trait with a private `DynKeySet` twin, implemented for `DecodingKey`,
  `JwkSet` and `jwks::Remote`. Validation uses `Validation::new_for_family(key.family())` so the token's
  header can't pick another algorithm family, and drops the `exp` requirement (Go's parser checks `exp` only
  when present). The token comes from a `Token` credential, then from a `NameCallback` (Go's only source).
  Go's `addKnownPrincipals` maps groups to `Role`; the port uses `Group`. `hmac_jwk` (with a small local
  base64url encoder, to avoid a dependency) builds an `oct` JWK for tests and HMAC deployments.
- **JWKS.** Feature `jwks = ["jwt", "dep:reqwest"]`. `JwksCache` caches documents per url with a ttl (an
  hour) and refetches for an unknown `kid` at most once per `refresh_limit` (five minutes), standing in for
  keyfunc's `RefreshUnknownKID` and `RefreshRateLimit`. The module resolves an installed cache
  (`jwks::Feature`) or falls back to `JwksCache::shared()`, so `jwt::Feature` doesn't need to install one (Go's
  `DependsOn`).
- **Problems hit:** `EncodingKey::from_secret`/`DecodingKey::from_secret` return `Result` in jsonwebtoken 12;
  a JWK with an unknown `kty` deserializes (as `Other`) rather than failing, so the invalid-keys test uses a
  non-array; `#[allow(unused_variables)]` covers the composer parameter that only the `jwks` build uses.
- **Tests:** `tests/login.rs` (17), `tests/password.rs` (9), `tests/jwt.rs` (15, 5 of them with `jwks`
  against a hand-written HTTP/1.1 server on `127.0.0.1:0`), and doctests on `security::login`,
  `security::password` and `security::jwt`. The tokio dev-dependency gained `net` and `io-util`.
- **Verification:** `cargo fmt --all --check`, clippy `--workspace --all-features --all-targets -D warnings`,
  `cargo test --workspace` with all features and with no default features, `cargo test -p miruken
  --no-default-features --features security`, and `cargo doc --no-deps -p miruken` (no warnings; also with
  `--all-features`) all pass.

### 31. P1–P3: content, parts and multipart

**Request:** TASKS.md P1 (`api`: media types, `Content`, parts), P2 (multipart writer) and P3 (multipart
reader).

- New `content` feature (`= ["json", "dep:mime", "dep:multer", "dep:bytes"]`) and
  `miruken/src/api/content/{mod.rs, multipart.rs}`; `Error::Content(String)` is new behind it (displayed
  as the message, which carries Go's wording such as `multipart: missing "boundary" parameter`). One feature
  for all three tasks, since the writer and reader are the only users of the parts.
- **Types.** `Content` is a trait as the task asked; `Part` and `PartContainer` are structs rather than
  traits because Go has a single private implementation of each. `body()` is `Option<&Instance>` instead of
  `&Instance`: Go's container returns nil without a main part, and the reader builds a main part without a
  body when it is empty. Metadata and parts are `BTreeMap`s rather than `HashMap`s so headers and parts are
  written in a stable order (Go's map order is random). `WritePartsBuilder` wraps a `ReadPartsBuilder` and
  delegates (Go embeds it). Builders defer validation to `build()`, which returns `Result`.
- **Media types.** On `mime` 0.3. Its parser rejects backslash escapes in quoted values, so
  `format_media_type` checks only the type with `mime` and builds the parameters itself (first attempt
  validated the whole result and failed on `title="say \"hi\""`). `canonical_header_key` and `new_header`
  port `textproto.CanonicalMIMEHeaderKey` and `api.NewHeader`.
- **Writer.** Hand-written rather than through a crate: the output matches Go's `multipart.Writer` byte for
  byte (sorted headers, `\r\n--boundary` separators, `--boundary--\r\n` close) and boundaries are checked
  like `SetBoundary`. `write_multipart` is `async` because `Json` is. The random boundary comes from four
  `RandomState` hashes (each randomly keyed by std) of the time, a counter and the round: no `rand`
  dependency.
- **Reader.** `multer` 3 over `futures::stream::once`; `multer::parse_boundary` only accepts
  `multipart/form-data`, so the boundary comes from the parsed media type. multer lowercases header names;
  they are canonicalized back to Go's form for the metadata. Surrogates (Go's `Late`→`Surrogate.Original`)
  aren't applied separately: `decode_slice_any` already decodes registered types.
- **Problems hit:** the `mime` escape limitation above; nothing else.
- **Tests:** `tests/content.rs` (16) and doctests on `api::content`, `parse_media_type` and
  `format_media_type`.
- **Verification:** `cargo fmt --all --check`, clippy `--workspace --all-features --all-targets -D warnings`
  (and with only `content`), `cargo test --workspace` with all features and with no default features, and
  `cargo doc --no-deps -p miruken` (no warnings; also with `--all-features`) all pass.

### 32. H1–H4: the `miruken-http` crate, server and client

**Request:** TASKS.md H1 (`miruken-http` crate skeleton), H2 (HTTP server: `/process` and `/publish`), H3
(error responses and status-code mapping) and H4 (HTTP client: route messages over http(s)).

- **Crate.** New workspace member `miruken-http` on axum 0.8, reqwest 0.13 and tokio, with the same lint
  attributes as `miruken`. `Feature` *wraps* a `json::Feature` rather than installing a fresh one: each
  `json::Feature` provides its own `TypeRegistry`, so a second one would hide the application's
  registrations. `Feature::register` forwards to it and `with_json` takes one. It installs both the server's
  `StatusCodeMapper` and the client's `HttpRouter` (Go has separate client and server features; one is
  simpler and both are cheap). An optional `tracing` feature logs 5xx failures.
- **Core change.** `Json::encode_error_message` and `decode_error_message` (`{"payload": <error
  surrogate>}`) are new public methods over the codec's existing `encode_error`/`decode_error`, which
  `ScheduledResult` already used, so single errors and batched errors share one wire format.
- **Server.** `router(ctx)` takes the `Context` as axum state. The `Content-Type` check is a plain
  essence comparison (no `mime` dependency). `/publish` really publishes (Go sets `publish = false` there,
  which looks like a bug). Unit responses and publish answer `{}`. The whole dispatch runs under
  `catch_unwind` (Go's `handlePanic`); `send_message` already turns handler panics into errors, this covers
  serializers and mappers.
- **Status codes.** Errors are one enum, so the mapper is a single `#[maps(key = "http:status-code")]`
  method on `&Error`. It returns `Option<u16>` so unknown errors fall through to other mappers (`None` is
  "not handled") and finally 500; to override a code it does give, an application registers its mapper
  first (registration order) — documented and tested. Malformed json is a `serde_json::Error` inside
  `Error::Failed`, detected by downcasting (syntax, eof and data errors; not io). `JsonError::Malformed`
  (no `payload`) is 400 too, while `Unregistered`/`NotInstalled` are server faults and stay 500.
- **Client.** Publish vs process: handler methods can't see `greedy`, and the `Published` wrapper only
  exists inside batches. Of the task's two options, extending `Invocation` would need a macro change for
  one user, so the router's binding instead carries a private, required filter ordered after `Routes`
  (order 1) that sees `HandleContext::greedy` and posts published messages to the publish path itself;
  sent messages continue to the handler method. Batched messages never reach it (`Routes` groups them
  first). A shared `reqwest::Client` (30 s timeout) lives in a `OnceLock`; `HttpOptions` (non-exhaustive,
  builder setters) is resolved as `Option<Arc<HttpOptions>>`. A non-json error body becomes `HttpError`.
- **Problems hit:** a unit struct test message (`struct Explode;`) serialized as `null`, so its envelope
  had no `@type`; messages must be json objects (now a known limitation). The client tests first expected
  failures from the `Deferred`, but outside a batch the `Routes` filter returns them from `send_routed`
  itself (as for the pass-through route); the tests and docs now say so.
- **Tests:** `miruken-http/tests/feature.rs` (2), `server.rs` (18, with `tower::ServiceExt::oneshot`) and
  `client.rs` (11, against axum servers on `127.0.0.1:0`), plus 3 doctests.
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -- -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features`, and
  `cargo doc --no-deps` for `miruken` and `miruken-http` (no warnings) all pass.

### 33. H5: HTTP end-to-end tests

- **Request:** H5, port the `Route` cases of Go's `api/http/httpsrv/test/poly_test.go`.
- **Decisions:** `miruken-http/tests/poly.rs` defines Go's team messages (`CreateTeam`, `TeamData`,
  `TeamCreated`, `GetTeamNotifications`) and handlers. `TeamApiHandler` and `TeamApiConsumer` are
  `#[handler(single)]` so the id counter and the notifications live for the server context; each test
  starts its own server, so ids start at 1 as in Go's per-test `SetupTest`. The "Name is required" rule
  is a `#[validates]` method run by `validates::filter()` on the server, and `CreateTeam` publishes
  `TeamCreated` through the injected `Composer`. Go's `ConcurrentBatchSingle*` cases check the batch's
  `RouteReply` results; Rust's `batch` returns the closure's output, so they await the `Deferred`
  instead. `Pipeline` is left to H6. `UnknownFormat`: the Rust client only speaks json (Go's
  `http.Format("bad")` has no equivalent), so the test posts an `application/bad` body with `reqwest` and
  checks the 415; the client's mapping of 415 to `Error::NotHandled` is already in `tests/client.rs`.
- **Problems hit:** none; the existing server, router, batch router and json surrogates
  (`json.Concurrent`, `stdjson.ScheduledResult`, `json.Outcome`, `[]test.TeamCreated`) handled every case.
- **Tests:** `miruken-http/tests/poly.rs` (9); passed 5 runs in a row.
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -- -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps -p miruken` (no warnings) all pass.

### 34. H6–H9: client policies, request contexts, authentication, access-denied codes

- **Request:** TASKS.md H6 (HTTP client policies), H7 (request-scoped context for axum handlers), H8
  (HTTP authentication middleware, Basic and Bearer) and H9 (HTTP status codes for access denied).
- **H6.** `HttpPolicy` is an RPITIT trait with the task's `apply(request, next)` signature; Go also passes
  the composer, so `PolicyNext` exposes it (`next.composer()`) along with `client()` and
  `with_client(..)`. `DynHttpPolicy` is the object-safe twin with a blanket impl, public because
  `HttpOptions::pipeline` (a public field) holds `Arc<dyn DynHttpPolicy>`; `HttpOptions::policy(p)` is
  the usual way to add one. `HttpPolicy` requires `Debug` so `HttpOptions` stays `Debug`. The router now
  builds a `reqwest::Request` (timeout included, so it applies whatever client sends it) and runs it
  through the pipeline. `BasicAuth` uses `RequestBuilder::from_parts(..).basic_auth(..)`, so the client
  needs no base64. `WithClient` swaps the client for the rest of the pipeline instead of ending it as Go's
  `http.Client` does, so its position doesn't matter.
- **H7.** A hand-written tower `Layer`/`Service` pair (`RequestScopeLayer`/`RequestScope`, new deps
  `tower-layer` and `tower-service`, which axum already uses) rather than `axum::middleware::from_fn`,
  whose layer type can't be named in a return type. It stores a clone of the request `Parts` (before the
  request context is inserted into the extensions, so the context doesn't hold itself) and ends the
  child after the inner service answers. `RequestContext` implements `FromRequestParts` (500 without the
  layer) and `OptionalFromRequestParts`. `router(ctx)` takes an `Option<RequestContext>` and sends
  through it, which is what lets message handlers and the status mapper see per-request values.
- **H8.** `auth::Authentication` (feature `security` = `miruken/security` + `base64`) is itself the
  layer, so it composes as `router.layer(auth).layer(request_scope(ctx))`. Each flow is tried as in Go's
  `ServeHTTP`; the scheme's answers (`NameHandler`, `PasswordHandler`) are added to a child of the request
  context, so they never leak to message handlers. Bearer answers the `NameCallback` with the token, as
  Go does, rather than adding a `Token` credential as the task suggested: the jwt module reads either, the
  name callback needs no `jwt` feature, and a pre-added credential would make `Subject::authenticated()`
  true before any module ran. The scheme is added to the subject as a credential, as in Go. Go's Basic
  challenge says `Bearer` (fixed: `Basic`), and a required authentication now sends a challenge per
  scheme. An invalid flow is a 500 per request (Go panics when building it). The challenge's
  `error_description` is the login error without the "login failed" wrapper, with quotes replaced.
- **H9.** `StatusCodeMapper` has two `#[handler]` impls selected by `cfg`: with `security` its method also
  takes `Option<Arc<Subject>>` and maps `AccessDenied` to 403 for an authenticated subject, else 401.
  Note that the `Required` filter answers *not handled* (404) when there is no subject at all; behind
  `Authentication` there always is one (anonymous), which gives the 401.
- **Problems hit:** the authentication future held the inner service's error across the logout await,
  so it needed `S::Error: Send` (axum's routes are `Infallible`).
- **Tests:** `miruken-http/tests/policies.rs` (6), `scope.rs` (5) and `auth.rs` (14, `security`
  feature), plus doctests for policies, request contexts and authentication.
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -- -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps` for `miruken` and `miruken-http` (no warnings) all pass.

### 35. O1–O3: OpenAPI schema registry, document and Swagger UI

- **Request:** TASKS.md O1 (OpenAPI: schema registry for message types), O2 (document `/process` and
  `/publish`) and O3 (serve the document and Swagger UI).
- **O1.** New module `miruken_http::openapi`, behind the `openapi` feature (`schemars` 1, re-exported as
  `openapi::schemars`). `ApiSchema` is a `#[must_use]` builder: `register::<Req, Res>(id)` runs one shared
  `schemars` generator (draft 2020-12, definitions at `/components/schemas`) so the types' schemas are
  named once and referenced as `#/components/schemas/<Name>`; `Res = ()` means no response. The response's
  json id isn't known to `ApiSchema`, so it keeps `TypeRegistry::id_of::<Res>` as a function pointer and
  asks the json registry when the document is built. `SchemaGenerator` is `Send` but not `Sync`, so it
  sits in a `Mutex` touched only through `get_mut` while registering. `ApiSchema` implements
  `miruken::Feature` and is provided as `Arc<ApiSchema>`, as `json::Feature` provides its `TypeRegistry`.
  `register_example(value)` attaches to the message or response of that type; an unregistered type is a
  documented panic (a programming error).
- **O2.** `ApiSchema::document(&TypeRegistry) -> serde_json::Value` (pure) and `ApiSchema::openapi(&composer)`
  (resolves both). A payload is `allOf [<type schema>, {"@type": {"const": id}}]`, or
  `{"@type", "@values"}` when the type's schema is an array, matching what `Json::encode_message` writes.
  Responses are deduplicated by id; a response type missing from the json registry gets `@type: string`.
  Examples go into the request body's `examples` map with their `@type`. Error responses reuse the server's
  surrogates as components `json.Error`, `json.Outcome` and `json.OutcomeField` (named after their type ids
  so they can't clash with an application's `Error` type); 401/403 appear only with `security`, and 404
  only on `/process` (publishing without handlers succeeds). Go's per-message operations at
  `/process/<name>` were left out: the task asked for a `oneOf` on `/process`, and the server's sub-paths
  accept any message anyway.
- **O3.** `docs_router(ctx)` with `GET /openapi.json` (built per request; 404 without an `ApiSchema`) and
  `GET /docs`, an HTML page loading `swagger-ui-dist@5.17.14` from unpkg. The page points Swagger UI at
  `openapi.json` relative to its own url rather than the absolute `/openapi.json`, so it still works
  when the router is nested under a prefix (tested).
- **Problems hit:** none worth noting beyond the `Sync` bound above (the Swagger UI page needed a `r##`
  raw string because of `"#swagger-ui"`).
- **Tests:** `miruken-http/tests/openapi.rs` (19), plus a doctest in the module docs.
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -- -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps` for `miruken` and `miruken-http --all-features` (no warnings) all pass.

### 36. J1–J2: nested polymorphic json (`json::Any`, `Poly<T>`, `Poly<dyn Trait>`)

- **Request:** TASKS.md J1 (nested polymorphic json: `json::Any` and `Poly<T>` fields) and J2 (trait-object
  fields, `Poly<dyn Trait>`).
- **Registry in scope.** A private thread-local holds the registry for the span of each synchronous serde
  call (`serde_scope`), with a guard that restores the enclosing scope on drop, so nested and panicking
  calls are safe. `Json::to_vec` and `decode_slice` now resolve the registry in every mode (it stays
  optional outside `polymorphic`), and the registry's serde entries open a scope too, so fields nested
  inside message payloads, batches and `ScheduledResult`s work. `Codec` now holds `&Arc<TypeRegistry>` so
  the entries can make it current.
- **Errors.** A field's failure is a serde error with the library error's text. The field also records the
  library error in the scope, and `serde_scope` returns that instead of the text when serde passed the
  error through unchanged (checked by its message, since an untagged enum may swallow one attempt). So a
  nested unknown id is `Error::Json(UnknownTypeId)`, not `Error::Failed`. New `JsonError` variants:
  `NoRegistry` (outside the codec), `WrongTypeId { expected, found }` and `NotImplemented { id, target }`.
- **`json::Any`** (named `Any` as the task preferred; the module now imports `std::any::Any as StdAny`)
  wraps an `Instance` and reuses `Codec::encode_poly`/`decode_poly`.
- **One `Poly<T: ?Sized>(pub Arc<T>)`** rather than J1's owned `Poly<T>(T)` plus a separate `PolyDyn`:
  a trait object needs the `Arc`, and one type keeps `Vec<Poly<dyn Shape>>` reading as the task's goal.
  The cost is no `DerefMut` (use `Arc::get_mut` on `.0`). Decoding finds the entry by id and accepts it if
  it is `T`'s own entry (so id aliases such as `int64` work), else applies a registered cast
  `(concrete TypeId, TypeId of T) → Fn(&Instance) -> Option<Instance>`. Encoding goes through the new
  `AsAny` trait (blanket impl for sized types) to the concrete `TypeId`. `Entry` gained its `TypeId` for
  this.
- **`Feature::implements(cast)`** takes the cast closure; its argument type names the concrete type, so no
  "last registered type" state is needed and `register` still returns `Feature`.
- **camelCase:** `camel_key` lowercases only the first character and drops underscores, so `@type`,
  `$type` and `@values` are unchanged; no adjustment needed (tested).
- **Problems hit:** `self.0.as_any()` on the `Arc<T>` picked the blanket `AsAny` impl for `Arc<T>` itself
  and reported `Arc<dyn Shape>` as unregistered; the call now goes through `&T`.
- **C8** was already done; `Vec<json::Any>` now also covers its use case inside structs.
- **Tests:** 11 new tests in `tests/json.rs` (8 for J1, 3 for J2), plus a doctest in the module docs.
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -- -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps -p miruken` (no warnings) all pass.

### 37. Planning: Go's inference handler

- **Request:** compare Go's inference handler (`infer.go`) with the port, then add tasks to port it and
  update the README.
- **Findings.** Go wraps all `Specs(..)` types in one `inferenceHandler` that indexes their bindings by
  key and, on a match, sends a `Resolves` for the handler type: every instance the composer resolves for
  that type then gets the callback (all when greedy), once per type per dispatch (`inferenceGuard`). The
  port's `Registry` scans every binding and resolves the receiver with `resolve::<T>()` per matching
  binding, so greedy calls reach only one instance and a transient may be built several times. Recorded
  in Differences and Known limitations.
- **Decisions.** Every generated binding except constructors already resolves the handler (`&self`-less
  methods, `implements` bindings and free functions included), so inference can key on
  `BindingKind::Constructor` with no new binding metadata. Go's `Explicit` constraint needs no port: Rust
  never treats a handler as answering for a type it is merely assignable to. `CanInfer` has no consumer
  in the port and is documented rather than added.
- **Tasks:** TASKS.md I1 (index the registry's bindings), I2 (dispatch through resolved handler
  instances) and I3 (port Go's inference tests, `Setup::without_inference`).
- **Verification:** documentation only; no code changed.

### 38. I1–I3: Go's inference handler

- **Request:** TASKS.md I1 (index the registry's bindings by policy and key), I2 (dispatch through
  resolved handler instances) and I3 (port Go's inference tests and `Setup::without_inference`).
- **I1.** `Setup::build` now builds a per-policy index (`exact` by key, `wild` for keys holding `Any`), and
  `Registry::handle` visits only the candidate slots plus raw handlers, merged by position, so dispatch
  order is unchanged. `HandlerDescriptor::dispatch` became a wrapper over `dispatch_bindings(indices, ..)`.
- **I2.** Type entries dispatch through `Registry::dispatch_type` and `infer`: constructors run directly;
  any other match resolves the handler type once per dispatch and hands the callback to every instance.
  `Source::Resolve` became `Source::Construct` (constructors only), and `Invocation::handler` fails there.
- **Decisions.**
  - The planning note (log 37) said Rust's provides already behave as Go's `Explicit`. They don't: a
    registered instance's constructor binding answers for its own type, which is Go's implied resolution.
    Go's `ResolveAll` counts (5 and 8) need it excluded, so callbacks gained a crate-private `explicit`
    flag, set only by inference. Without it, `instance(t)` plus `handler::<T>()` would dispatch to `t` twice.
  - The handler type is resolved under the frame the triggering binding would push for a `Provides`
    callback. The first version resolved it outside, and `open::real_cycles_are_still_reported_next_to_open_providers`
    overflowed the stack: open providers were inferred for the type being resolved, which resolved them
    again, with no frame to stop it.
  - Inference never answers a `Provides` callback for the handler's own type (only constructors do), or it
    would resolve the type to provide itself.
  - `Setup::without_inference()` keeps only constructor bindings of type entries in the index.
- **Problems.** `scoped::rooted_binding_is_shared_by_every_child` registered a hand-written descriptor
  without a constructor by type; it now needs one (added, and documented under Hand-written handlers).
- **Go ports.** `handles_test` `Command` Single/All Invariant (1 and 2), `provides_test` `Infer`
  Invariant/Open (6)/Disable and `ResolveAll` Invariant (5)/Covariant (8). Go's covariance (`[]*Foo` and
  `[2]*Bar` answering `Counter`) became two providers of `Vec<Arc<dyn Counted2>>`; `OpenProvider` is
  reduced to the `Foo` key.
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps -p miruken` (no warnings) all pass; 13 new tests in `tests/inference.rs`. The
  Status test counts were recounted (319 in `miruken`, 191 with default features); they had drifted.

### 39. R1–R2: `HandleResult` with Go's stop

- **Request:** TASKS.md R1 (`HandleResult` with Go's handled/stop/error and combinators) and R2 (stop
  through handler methods, filters and every dispatch loop).
- **R1.** `HandleResult` is now a struct `{handled, stop, error}` with private fields, the constants
  `HANDLED`, `HANDLED_AND_STOP`, `NOT_HANDLED`, `NOT_HANDLED_AND_STOP`, the accessors `is_handled`,
  `is_stop`, `is_error`, `error`, `into_error`, the builders `with_error` (sets stop) and `without_error`,
  and the combinators `or`, `or_else` (Go's `OrBlock`), `and`, `then`, `then_if`, `otherwise`,
  `otherwise_if`, `otherwise_handled_if`; Go's `HandleResultBlock` became `FnOnce` closures. Two errors
  combine into the new `Error::Multiple(Vec<Error>)` (flattened; displayed one per line, like
  `errors.Join`). `HandleResult::Failed(e)` became `NOT_HANDLED.with_error(e)`, `err()` became `error()`.
  `PartialEq` compares handled, stop and the error's message (errors aren't `PartialEq`), so tests read
  like Go's `assert.Equal`. Because of that hand-written `PartialEq`, the constants can't be used as
  `match` patterns; one test switched from `matches!` to `assert_eq!`.
- **R2.** `Outcome` gained `Stop(Box<Outcome>)`. `HandleResult::into_outcome` wraps a stopping result's
  outcome in it (an error still becomes `Err`, so a handled-with-error result loses its handled flag, which
  no caller sees: an error fails the call either way). Filters pass it through; `Callback::receive`
  unwraps it, and `dispatch_bindings` turns it into a stopping result. Every loop now checks `is_stop()`
  instead of `is_failed()`, before handled, as Go does. The routing filter strips the marker before
  wrapping the response. The `validator` and `garde` adapters return `HANDLED_AND_STOP` on failure, like
  Go's govalidator and play adapters (log 26 had chosen to keep running other validators).
- **Decisions.** Go's batch handler passes a handled-and-stopped batch result on to the real handler
  (`r.Handled() && !r.Stop()`); the port applies the ordinary stop rule to batchers that are handlers,
  which is what the task's tests ask for. Go's `SingletonErrorHandler` "Panic" case is checked through
  `post`, since only the api methods turn panics into errors; the single's cell stays empty after the
  panic, so the third call builds it.
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps -p miruken` (no warnings) all pass; 27 new tests in `tests/results.rs` and one more
  in each validation adapter test file.

### 40. B1–B6: per-call builders, semantics, options, filters and handler lists

- **Request:** TASKS.md B1 (composer layers: `with`, `with_handler`, `with_handlers`), B2 (call semantics:
  `best_effort`, `broadcast`, `notify`), B3 (options: the `Options` trait, `#[derive(Options)]`,
  `with_options`, `FromOptions`), B4 (move the stand-ins onto options), B5 (per-call filters, filter
  options and `Reentrant`) and B6 (mutable handler lists).
- **Layers (B1).** `Composer` carries a persistent list of layers (`layer.rs`, `Arc<LayerNode>`): values,
  handler instances, handler lists, semantics, options and interceptors. Each builder method returns a
  composer with one more layer. `handle` walks them most recent first (`layer::walk`), then
  `handle_context` does what `handle` did before (batch handlers, stash, stored values, context handlers,
  registry). `HandlerInstance` became a public type (a described `#[handler]` instance or a raw `Handler`)
  replacing the crate's tuple alias; `Setup::with`/`with_options` add root layers.
- **Go's `Composition` (B2, B5).** In Go a decorator sees calls made by the handlers it reached as
  `Composition` callbacks: semantics ignore them, options and values unwrap them, non-reentrant
  `FilterFunc`s skip them. The port records it as a `boundary` on the composer handed to handlers (the
  layers at that point); a layer at or below it is inherited. So `broadcast()` never reaches nested
  calls, while values and options do, and an interceptor added by a handler still runs.
- **Semantics (B2).** Computed once per call from the layers above the boundary, the most recently added
  explicit setting first (Go's `GetSemantics`/`MergeInto`), and applied to the whole call wherever the
  layer sits, rather than where the decorator would be in Go's chain: with only enabling builders (Go's
  `CallWith` can't express "off") the outcome is the same, and it is easier to reason about. Best effort
  follows Go's `callSemantics.Handle`: no error, or a `NotHandled` one, is handled. A request then fails
  with `NoResponse`, where Go returns a zero value. `publish`/`publish_message` now use `notify()`.
  `CanInfer` needs no port: semantics and options are read from the composer, never sent as callbacks.
- **Options (B3).** `Options: Clone + Default + Send + Sync + 'static` with `merge(&mut self, from)`. The
  derive (`miruken-macros`) follows Go's mergo settings: `Option<T>` fills when `None` (Go's `Option[T]`),
  `Vec` appends (`WithAppendSlice`), other fields fill when equal to their `Default` (zero values), plus
  `#[options(nested)]` and `#[options(skip)]`. The generated `merge` allows `clippy::clone_on_copy`, since
  it clones every field. `options_into(&mut t)` is `GetOptionsInto` (MergesInline, MergesCreate). Go's
  "Nil Options" and "Not Struct Options" panics are compile errors (the trait bound; a derive on an enum,
  covered by a UI case). The `FromOptions<T>` dependency fails as `Unresolved`, so the binding doesn't
  apply, as Go's resolver error does.
- **Stand-ins (B4).** `HttpOptions` and `AuthorizeOptions` derive `Options`; they are read with
  `options::<T>()` and then merged with a stored value, kept as a fallback for one release. Login module
  options are a value layer (`composer.with(ModuleOptions(..))`) rather than `with_options`, which the task
  suggested: Go passes them with `miruken.With(opts)`, and the factories keep their `Arc<ModuleOptions>`
  parameter. `Setup::with` and `Setup::with_options` are Go's builder `With`/`Options`; `Builders(..)`
  needs no separate form.
- **Filters and interceptors (B5).** `FilterOptions { providers, skip_filters }` is an options type, so
  `use_filters`, `skip_filters` and `enable_filters` merge like Go's (the latest `SkipFilters` wins, and an
  explicit one overrides the binding's, as in `orderFilters`). Per-call filters don't run for `Provides`,
  like every other filter here. `FilterFunc` became the `Interceptor` trait with `Proceed`: an `async`
  closure can't return a `Send` future borrowing the callback. Interceptors see every callback, `Provides`
  included, as Go's do; the reentrant test had to look at the input before nesting, or inference's own
  resolutions recursed.
- **Handler lists (B6).** `HandlerList` is an `Arc<Mutex<Vec<HandlerInstance>>>` with `append`, `insert`
  (an index past the end appends), `remove::<T>()`, `reset`, `clear`. A context keeps its added handlers in
  one (`ctx.handlers()`, `insert_handler`, `remove_handler::<T>()`), so removal hides them from children.
  Go's `RemoveHandlers` compares instances; the port removes by type. `SuppressDispatch` needs no port.
- **Problems.** `descriptor.type_id()` on an `Arc<HandlerDescriptor>` resolved to `Any::type_id` of the
  `Arc`, so `remove::<T>()` matched nothing; it now calls `HandlerDescriptor::type_id` explicitly. A UI case
  for `with_options(1)` was dropped: rustc's "implemented for" list changes with the enabled features.
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps -p miruken` (no warnings) all pass; 31 new tests in `tests/builders.rs`, 14 in
  `tests/options.rs`, one in `tests/security.rs`, two in `miruken-http/tests/policies.rs`, two UI cases and
  four doctests.

### 41. D1–D3: what a handler can see

- **Request:** TASKS.md D1 (a `HandleContext` parameter), D2 (public callbacks and results) and D3
  (binding metadata).
- **`HandleContext` (D1).** The filters' `HandleContext` is now also a handler parameter. Its fields became
  private with accessors (`callback()`, `key()`, `policy()`, `binding()`, `handler()`, `composer()`,
  `greedy()`), so the same type reads the same way in filters, effects and handlers; the filters, effects
  and tests in the workspace were updated. The macro recognizes `&HandleContext` (any path ending in
  `HandleContext`, with or without a lifetime) in `gen_dependencies`, before the `&T` attachment rule, and
  passes `&__inv.context()`; `gen_policy_binding` doesn't take it for the input. The http router's private
  `Publishes` filter is gone: `HttpRouter::route` takes the context and posts to the publish path when
  `greedy()`.
- **Callbacks (D2).** `Callback::builder(policy, key)` returns a `CallbackBuilder` (`input`, `input_any`,
  `many`, `named`, `group`, `attach`, `build`); a separate builder avoids clashing with the `input::<T>()`
  getter. `result::<T>()`, `results_of::<T>()` and `result_count()` read results; `receive(outcome)` is
  public as Go's `ReceiveResult`. Go's async results are promises that `Result` awaits; Rust handlers are
  awaited during dispatch, so the async cases check results from `async fn` providers. Go's `#ReceiveResult`
  case is empty; the port tests `receive` with `many`, `Unit`, `Stop` and an empty `Many`.
- **Metadata (D3).** `Binding::meta(m)`, `metadata::<M>()` and `metadata_all::<M>()` hold type-erased
  `Arc`s. `#[meta(expr)]` is a method attribute (also a parameter attribute, as before) and
  `#[handler(meta(expr))]` a handler option; handler metadata follows each binding's own, so a method value
  wins in `metadata::<M>()`. `#[meta]` on a constructor or `#[init]` is a compile error (UI case) pointing
  to `#[handler(meta(..))]`. Go's `Required` checks every metadata value that is a `Principal`; erased
  values can't be tested for a trait, so the port adds a `security::Requires` value (`roles`,
  `principals`, `principal`). `Required` checks its own principals and every `Requires` on the binding,
  after the `System` bypass, as Go's `checkBindingPrincipals` does.
- **Problems.** None beyond updating two UI `.stderr` files for the new attribute and option lists.
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps -p miruken` (no warnings) all pass; 7 new tests in `tests/handle_context.rs`, 17 in
  `tests/callbacks.rs`, 5 in `tests/metadata.rs`, 3 in `tests/security.rs`, one UI case and three
  doctests.

### 42. K1–K3: constraints

- **Request:** TASKS.md K1 (the `Constraint` trait, metadata constraints and qualifiers), K2 (contextual
  providers: `provides.For` and `ForGraph`) and K3 (constraints on authorization).
- **The trait (K1).** `miruken::constraint` holds `Constraint` (`required`, `implied`,
  `satisfies(Option<&dyn Constraint>, &HandleContext)`; `Any` is a supertrait, so `dyn Constraint` has
  `downcast_ref`/`is` through trait upcasting) and the built-ins `Named`, `Metadata` (a `BTreeMap` of
  strings), `Qualifier<Q>`, `Group`, `For<P>`, `ForGraph<P>`, plus `constraint::first` (Go's
  `constraint.First`). `constraint::check` is Go's `constraintFilter`, rule for rule. It runs in
  `Binding::matches`, which now takes the composer, handler name and `greedy` to build a `HandleContext`
  (only when either side has constraints), instead of in a filter: a filter would run after `invoke` pushed
  the binding's own frame, and skipping the binding before its filters is what Go's abort amounts to.
- **`named` and `group` on top.** `Callback` and `Binding` keep a `Vec<Arc<dyn Constraint>>` instead of
  `named`/`groups` fields; `named(..)` adds a `Named`, `Binding::group(..)` merges into one `Group` (Go's
  `Merge`). `name_constraint()`, `groups()` and `Callback::group` keep working. Go's `validates.Group` is
  required and not implied, and a callback's groups are themselves constraints, which would stop
  group-less validators from running for a group; the port's `Group` is implied and reads the callback's
  groups (which stay a plain list, like Go's `validates.It.groups`), so the documented behaviour is
  unchanged. Stored values, stash values and `with(..)` values skip any constrained call (Go's
  `len(p.Constraints()) == 0`), not only named ones.
- **Calls.** `Composer::with_constraint(c)` is a new `Layer::Constraint`; `Composer::handle` adds the
  constraints above the boundary to the callback, so like semantics they never reach nested calls.
  `DepSpec` and `Lazy` hold constraints (`#[named]` adds a `Named`, the new `#[constraint(expr)]` parameter
  attribute anything else); `provide_with(key, constraints, many)` is the untyped entry point. Callbacks
  gained `constrain`, `constrain_shared`, `constraints()` and `CallbackBuilder::constraint`.
- **Macro.** Binding attributes accept `named`, `meta(k = "v", ..)` (keys are identifiers or strings),
  `qualifier = T` and `constraint = expr`; `#[provides]` and `#[constructor]` also `for_type = T` and
  `for_graph = T`. `#[policy(P, ..)]` parses `named`, `meta`, `qualifier` and `constraint` by hand.
  Constructor constraints are copied onto the `implements` bindings: in Go the constructor binding answers
  for the interface directly, here the `implements` binding does. `meta(..)` as a binding *option* is the
  `Metadata` constraint, while `#[meta(expr)]` as an *attribute* stays D3's binding metadata.
- **Contextual providers (K2).** `For<P>`/`ForGraph<P>` are implied and required and pass any non-`Provides`
  callback. A `Frame` now records a `FrameOwner` (Go's logical output type): the provided type for a method,
  or the handler and its `implements` keys (cached on `HandlerDescriptor`) for constructors and
  `implements` bindings. `Composer::resolving_for(key, graph)` checks the innermost frame, or every frame.
  Go's `Hierarchy` case also collects `ApiService3`, whose provider returns a type implementing `Worker`;
  without assignability the port's cluster gets the three `implements(dyn Worker)` services.
- **Authorization (K3).** `ctx.with_constraint(Named::new("fast")).authorize(&action)` with
  `#[policy(Authorizes, named = "fast")]` needed no new API. `authorize_options` now resolves a stored
  `AuthorizeOptions` through `Composer::inherited()` (the composer as handlers get it), so the caller's
  constraint doesn't hide the stored options.
- **Problems.** None in the core; one UI `.stderr` updated for the longer option list of `#[handles]`.
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps -p miruken` (no warnings) all pass; 17 new tests in `tests/constraints.rs`, 9 in
  `tests/provides_for.rs`, 2 in `tests/security.rs` and two doctests.

### 43. A1–A2: declared assignability and implied resolution

- **Request:** TASKS.md A1 (declared assignability: contravariance, covariance) and A2 (implied resolution
  for declared traits).
- **The declaration.** `Upcast` (new `upcast.rs`) holds both casts Rust needs: `&C → &dyn T` for handler
  inputs and `Arc<C> → Arc<dyn T>` for values. A single `Arc` cast, as the task sketched, can't turn the
  borrowed callback input into a `&dyn T` without unsafe pointer surgery, so `Upcast::new` takes two
  `fn` pointers and `upcast!(C => dyn T)` writes the identity pair (`|c| c` coerces). Declarations live
  per `Setup` (`assignable(upcast)`, `implements::<C>()`) and travel on the `Composer` (`upcasts`); there is
  no global registry, so tests and contexts don't leak declarations into each other.
- **The derive.** `#[derive(Implements)] #[implements(dyn Event, ..)]` implements the new `Implements` trait
  (`fn upcasts() -> Vec<Upcast>`) and, with `discover`, submits an `UpcastRegistration` so
  `Setup::discover()` registers it. The task suggested `#[derive(Message)] #[message(implements(..))]`;
  `api::Message` is already the untyped envelope and variance is core (not `api`), so the derive is named
  after what it declares.
- **Contravariance.** The macro keys a `&dyn Trait` input (anything but `dyn Any`) by the trait object and
  reads it with `Invocation::input_dyn::<dyn Trait>()`, which finds the upcast for the input's concrete
  `TypeId`. Before this a `&dyn Trait` parameter didn't compile, so nothing changes for existing handlers.
- **Matching.** `Binding::matches` accepts a method binding whose key is related to the callback's through
  an upcast (`Upcasts::variant`: callback → binding for contravariant policies, binding → callback for
  covariant ones; bivariant `maps` pairs stay exact). `Registry::candidates` adds the exact slots of the
  related keys, so the order is still registration order. Constructors are left out: a handler answers for
  a trait through its `implements` bindings, and letting the constructor also match would answer twice.
- **Covariant values.** `dispatch_bindings` casts a variant match's outcome to the requested trait object;
  `invoke` caches `single`/`scoped`/`rooted` outcomes under the binding's own key for a variant match, so
  `resolve::<Created>()` and `resolve::<dyn Event>()` share the singleton.
- **Implied resolution (A2).** `Scope::provide_stored` and `Layer::Value` (so `with`, `Setup::with`) also
  answer with values whose type declares the requested trait, upcast; captive checks are unchanged.
  Registered handler instances already answered through `implements`; inference still resolves with
  `explicit`.
- **Problems.** A first version had `#[handler(implements(dyn T))]` also register an upcast for the handler
  type. A stored handler then answered twice for `dyn T` (as a stored value, and through inference and the
  `implements` binding), so `implements` stays about the handler's own answers and values are declared
  separately (noted in Known limitations).
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps -p miruken` (no warnings) all pass; 22 new tests in `tests/variance.rs` and three
  doctests.

### 44. Q1–Q5: greedy requests, map formats, `map_into`, the `maps` tests and `creates` by key

- **Request:** TASKS.md Q1 (greedy requests: `request_all`, `map_all`), Q2 (map formats: direction, params
  and rules), Q3 (map into an existing target), Q4 (port the remaining `maps` tests) and Q5 (`creates` by
  string key, and Go's type-name polymorphism).
- **Greedy requests (Q1).** `Composer::request_all` and `PolicyCall::request_all` send a greedy `many`
  callback and take every result. The task said nothing handling it gives an empty `Vec` "as in Go", but
  Go's `ExecuteAll` returns `NotHandledError` then; the port follows Go's code, and a call that handlers
  accept without values (commands) gives the empty `Vec`. `map_all` is Go's `maps.All`: it maps each
  element of a slice in order (not a greedy map), so it takes `&[S]`.
- **Formats (Q2): a constraint, not a key part.** `maps::Format` (name, `Direction`, `FormatRule`, params)
  implements `Constraint` (required, not implied) with Go's `Satisfies` table rule for rule. The task left
  the choice open: a key part can only match by equality (the index hashes keys), while StartsWith,
  EndsWith, patterns and `*` on either side need a predicate, and params must reach the method; the K1
  constraint machinery already gives both, and it is what Go does. So the key stays the (source, target)
  pair and `map_to::<String>(&v, "fmt")` requires both the target type and the format, as Go's
  `maps.Out[string](h, v, maps.To(..))` does. `#[maps(to = "..")]`/`#[maps(from = "..")]` add the
  constraint (the macro rejects an empty name and both options at once); `map_to`/`map_from` take a string
  (parsed in the method's direction, `Error::InvalidFormat` when invalid) or a `Format` (`IntoFormat`).
  `Format::requested(ctx)` reads the call's format and params. Patterns use `regex` behind a new `regex`
  feature; without it a `/re/` format is invalid. Go records the binding's format on the callback
  (`Matched`) when the call used a rule; handlers here see the callback read-only, so that part is left out.
- **Breaking change.** `#[maps(key = "fmt")]` (a target *key*) is gone; every in-repo use (json overrides,
  `type:info`, the http status mapper, tests) became `#[maps(to = "fmt")]`, which `map_to` reaches. The
  macro now rejects `key` on `#[maps]` with the list of options. `policy::<Maps>().request_to(v, key)`
  still sends a raw target key for `#[policy(Maps, key = "..")]` methods.
- **`map_into` (Q3).** The callback carries the target as `&'a (dyn TargetSlot + 'a)` (a trait object
  keeps `Callback` covariant, which `Invocation::callback`'s `&'a Callback<'a>` needs); `Target` holds the
  `&mut dyn Any` in a `Mutex<Option<..>>` and hands it out once, type-checked first
  (`Callback::take_target`, `Invocation::target`). A `&mut T` parameter on a `#[maps]` method reads it
  and gives a method without a return value its output key; `Outcome::Unit` counts as handled for a
  callback with a target. When no binding took the target, the first returned `T` replaces it, which is
  how Go's `IntoPtr` case (an `Out`-style method) ports. `clippy::mut_from_ref` is allowed on
  `TargetSlot::take` with the reason: the `&mut` is moved out, never aliased.
- **The `maps` tests (Q4).** Every case of `maps_test.go` is in `tests/maps.rs`. `OpenMapper` needed a
  method answering any target: a policy method may now return `Instance` (also in `Option`/`Result`),
  which is the outcome as it is with an open (`Key::Any`) part, like Go's `any` result. Go's `Invalid`
  checks handler shapes, which are compile errors here; it ports as invalid formats plus a UI case.
  `feature_test.go` is only Go's generated spec list.
- **`creates` by key (Q5).** `key` may repeat on `#[creates]`, `#[provides]` and `#[policy]`: the macro
  emits one binding per key (`BindingOpts::keys`); the method reads the requested key from a
  `&HandleContext`. `Composer::create_key::<T>(id)` is Go's `creates.Key`. For json, Rust can't decode into
  an `any` prototype, so a `#[creates(key = "id")]` method returns a `json::JsonType` (two `fn` pointers
  that add `T`, or `Vec<T>`, to a registry under an id). Before decoding, `Json` collects the
  discriminators the registry lacks, asks `create_key::<JsonType>` for each (`[]id` and `*id` ask for `id`,
  as Go's `Dynamic` does), and decodes with a clone of the registry extended with the answers
  (`TypeRegistry` is now `Clone`; its casts are `Arc`s). Doing it up front keeps the codec synchronous,
  so nested `json::Any` fields get the same types. Go's static names were already built into the
  registry; a test now round-trips them. `Scheduler` gained `#[creates(key = "api.ConcurrentBatch", ..)]`
  (Go's `Scheduler.New`), returning fresh values as `Instance`s.
- **Problems.** A role attribute written as a path (`#[miruken::creates]`) inside a `#[handler]` impl
  isn't recognized (the macro matches bare names) and expands as a free function; the tests use the bare
  name. The `sed` that renamed `#[maps(key` also touched historical text in TASKS.md and this log, which was
  restored. `maps` is now both a module and an attribute macro, so the crate docs link `macro@maps`.
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps -p miruken` (no warnings) all pass; 19 new tests in `tests/maps.rs`, 6 in
  `tests/request_all.rs`, 8 in `tests/creates.rs`, 4 in `tests/json.rs`, a UI case and three doctests.

### 45. X1: context state, end reasons, unwind, children and root

- **Request.** TASKS.md X1: Go's `State` (Active, Ending, Ended), `End(reason)`, `Unwind`, `UnwindToRoot`,
  `Children`, `HasChildren` and `Root`.
- **Decisions.** `Scope` keeps its state in an `AtomicU8` (replacing the `ended` flag) and the reason in a
  `Mutex<Option<EndReason>>`. `end` follows Go's order: a compare-and-swap from Active to Ending (so only
  the first end wins and keeps its reason), unwind the children most recent first for `Unwound`, store
  Ended, leave the parent's child list, then release the values, handlers and cache outside the locks as
  before. Callbacks fail only once Ended, as in Go, where handling during Ending still works. `EndReason`
  adds an `Ended` case for plain `end()` (Go passes `nil`); `Custom` holds an `Arc<dyn Any + Send + Sync>`
  and compares by pointer, so `EndReason` is `PartialEq` without requiring it of custom values.
  `end_reason()` exposes the reason now; X2's observers will receive it. Children stay weak references
  (making them strong would keep every un-ended request context alive), so `children()` lists the live
  ones; a child of an ended context is no longer added to the list. `unwind()` and `unwind_to_root()`
  return an owned `Context`. `Context` is now `PartialEq`/`Eq` by scope identity, which the Go `Same`
  assertions need. `dispose()` is left to X6; `EndReason::Disposed` exists for it.
- **Problems.** Go's GetSelf resolves `*Context` from the context; here `Context` is an injected
  `Dependency`, not a resolvable value, so the port checks it through a handler parameter.
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps -p miruken` (no warnings) all pass; 19 new tests in `tests/context.rs`.

### 46. X2: context observers

- **Request.** TASKS.md X2: Go's `Observe` with Ending, Ended, ChildEnding and ChildEnded observers.
- **Decisions.** One `ContextObserver` trait with four default-empty methods replaces Go's four
  interfaces (Rust can't ask an object which traits it implements); `on_ending` and friends wrap a
  closure for one event. The methods are synchronous, not `async fn` like the other extension traits,
  because `end` is synchronous (like `Drop`). Each scope keeps its observers as `(id, Arc<dyn
  ContextObserver>)`; `observe` returns a `#[must_use]` `Subscription` holding a weak scope reference
  and the id, removing the entry on drop, with `detach()` for Go's habit of ignoring the `Disposable`.
  Ending moved from `Scope` to `Context::end_with`, because observers receive `&Context` and only a
  `Context` has the composer to build one for a child or parent. Go routes child events through
  observers it installs on each child; the port calls the parent's observers directly from the child's
  `end_with`, in Go's order (parent first, then the context's own). The Active → Ending and Ending →
  Ended transitions happen with the observer list locked, and `observe` reads the state under the same
  lock, so a concurrent observer is either notified or told at once, never missed. Observers are
  snapshotted and called with no lock held, so they may observe, end or use contexts. Observers are
  dropped with the rest of the scope on end, which also breaks the cycle of an observer holding its own
  context. Go panics when observing a context that is not active; the port reports `AlreadyEnded`
  instead (Go's own `Observe` has dead branches doing that).
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps -p miruken` (no warnings) all pass; 11 new tests in `tests/context.rs`.

### 47. X3: graph traversal

- **Request.** TASKS.md X3: Go's `Traversing`, `TraversingAxis`, the four orders, the visitor that can
  stop early and `TraversalCircularityError`.
- **Decisions.** A new `graph` module. `Traversing` has `parent() -> Option<Self>` and `children() ->
  Vec<Self>`; every walk is a provided method, so Go's free `TraverseAxis` and `Traverse*Order`
  functions become `node.traverse(axis, ..)` and `node.traverse_pre_order(..)`. The trait requires
  `Clone + Eq + Hash + Debug`: the cycle check keeps visited nodes in a `HashSet`, the sibling axes skip
  the node by `==`, and the error carries the culprit's `Debug` text (`Error::TraversalCycle { node }`),
  since a generic node can't live in the error enum. The visitor is `FnMut(&T) -> ControlFlow<()>`, as
  the task specified; walks return `Result<(), Error>`. Internally the visitor is passed as `&mut dyn
  FnMut`, so the recursive pre- and post-order walks instantiate once. `Break` ends the whole walk in
  every case; Go ignores `stop` in several walks and in pre-order only prunes a subtree, which looks
  accidental. `TraverseSelf` is `TraversingAxis::Itself` because `Self` is a keyword; the enum is
  `#[non_exhaustive]` and defaults to `SelfOrAncestor`, ready for X4. `Context` gets `Hash` (by scope
  pointer, matching its `==`) and implements `Traversing` over its live children.
- **Problems.** The test tree holds parents weakly, and `let (_, .., x) = ..` drops the unbound nodes
  at once, so the first run walked trees missing their roots; the tests bind them by name.
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps -p miruken` (no warnings) all pass; 21 new tests in `tests/graph.rs`.

### 48. X4: dispatch along an axis

- **Request.** TASKS.md X4: Go's `Context.HandleAxis` and the `Axis(..)` builder, sending a callback to
  the handlers and stored values of the contexts on an axis rather than only self and ancestors.
- **Decisions.** The axis is a layer (`Layer::Axis`), added with `Composer::axis(TraversingAxis)`. It is
  read like semantics, only from the layers above the boundary, so the nested calls handlers make go
  back to self and ancestors, as Go's `axisScope` hands handlers a `Composition` that skips the axis; the
  most recently added axis wins. `layer::walk` and `Proceed` carry the axis down to `handle_context`,
  which now takes it. Scope dispatch is split: `Scope::provide_own` and `own_handlers` cover one scope,
  and `provide_stored` loops over `provide_own`. The default axis keeps the old path and order (every
  stored value of self and ancestors, then every added handler); any other axis collects the scopes
  with `Context::traverse` and offers each its own values, then its own handlers, stopping by the usual
  rule. Batch handlers and the stash still come first and the registry once at the end, as the task
  specified. Go's registry lives in the root context's handlers, so it differs there: `Itself` on a child
  still reaches the registered handlers. `Context::handle_axis` is `self.axis(axis).handle(..)`. Go's
  `Publish` builder and `PublishFromRoot` are not ported (one line with `axis` and `notify`).
- **Problems.** A stash `Hidden` or `Found` hides only the stored values, not the added handlers or the
  registry; the first draft of the split returned straight to the registry and had to be corrected.
  `Recorder` in the tests needed `#[handler(no_constructor)]`.
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps -p miruken` (no warnings) all pass; 24 new tests in `tests/axis.rs` and a doctest
  on `Composer::axis`.

### 49. X5: contextual objects

- **Request.** TASKS.md X5: Go's `Contextual`/`ContextualBase`, an object bound to a context, told when
  the context changes, added to and removed from the context's handlers, and ended with it; scoped
  bindings that are contextual get their context on creation.
- **Decisions.** The task asked for a `Contextual` struct and also `implements(dyn Contextual)`; a struct
  can't be a trait object, so the port follows Go's names: trait `Contextual` (one required method,
  `contextual()`, returning the embedded `ContextualBase`) and the struct `ContextualBase`, whose
  `change_context(&owner, ctx)` is Go's `ChangeContext(contextual, ctx)`. The trait's `set_context` takes
  `self: &Arc<Self>` because the object goes into the context's `HandlerList`, which needs a shared
  handle; `HandlerList::remove_instance` takes it out by identity, as Go does. `ContextualObserver` has
  `changing(contextual, old, new: &mut Option<Context>)` (Go's `**Context`) and `changed`; the object is
  passed as `&dyn Any`. Changes are serialized by a mutex, but no lock is held while observers run, so a
  panicking observer leaves the object unchanged. `#[handler(scoped, contextual)]` adds
  `Binding::contextual::<Self>()` to the constructor binding plus `implements(dyn Contextual)`; when the
  scoped or rooted cache stores a new instance, the scope (`Scope::manage`) sets its context and watches
  it with an internal observer, Go's `scoped.ContextChanging`: clearing the context removes the cache
  cell and disposes the instance; moving it panics ("managed instances cannot change context"). On end
  the scope unsubscribes, disposes and clears the context, in Go's order. `Subscription` now wraps an
  unsubscribe closure so context and contextual observers share it. Go's `provides.Explicit` became
  `Composer::resolve_explicit`, needed for ChildContextAssigned.
- **Problems.** None in the port itself; the object and its context hold each other (the context's
  handler list holds the object), so the cycle note in Known limitations now covers contextual objects
  too.
- **Verification:** `cargo fmt --all --check`, `cargo clippy --workspace --all-features --all-targets -D
  warnings`, `cargo test --workspace --all-features`, `cargo test --workspace --no-default-features` and
  `cargo doc --no-deps -p miruken` (no warnings) all pass; 22 tests in `tests/contextual.rs` and a doctest
  on `Contextual`.

### 50. X6: deterministic disposal

- **Request.** TASKS.md X6: dispose scoped and rooted instances that implement `Disposable` when their
  context ends, and give `Context` a `dispose()`.
- **Decisions.** `trait Disposable: Send + Sync { fn dispose(&self); }`. Rust can't test for a trait at
  runtime, so it is declared: `#[handler(scoped, disposable)]` adds `Binding::disposable::<Self>()` to the
  constructor binding and `implements(dyn Disposable)`. A binding's hooks (`ScopedHooks`: a dispose
  `fn` pointer and a contextual hook, both monomorphized for `T`) are applied in `invoke` right after a
  scoped or rooted outcome is cached, while the cell lock is still held, like Go's `sync.Once`. The scope
  keeps those managed instances in creation order and, on end, disposes them in reverse before
  dropping its cache, so an instance goes before its dependencies; children are ended (and dispose)
  first. `Scope` also implements `Drop`, so a context dropped without `end()` still disposes. Transient
  and single instances are not managed, as in Go. `Context::dispose()` is `end_with(Disposed)`, and
  `Context` implements `Disposable`.
- **Problems.** The macro's unknown-option message lists the new options, so the
  `unknown_handler_option` trybuild snapshot changed; a new case covers `disposable` with
  `no_constructor`.
- **Verification:** the five CI commands pass; 11 tests in `tests/dispose.rs`, among them a scoped
  instance holding its own context freed after `end`.

### 51. Y1: captive checks Go has and the port lacked

- **Request.** TASKS.md Y1: refuse a `rooted` instance that depends on a child's `scoped` instance (Go
  does), and stop `Lazy<T>` from bypassing the single/scoped captive check. Both were Known limitations.
- **Decisions.** `Composer::single_ancestor` became `captive_holder`: the nearest `single` frame anywhere on
  the chain wins, otherwise the nearest `rooted` one. A scoped binding under a rooted holder fails with
  `Error::Captive`, which gained `rooted: bool` (the `single` field names the holder either way). As in
  Go's `isCompatibleWithParent` this holds from the root too, so the result doesn't depend on which context
  resolves first. Go has no check for stored values; the port's single rule covers them, so a rooted
  holder rejects values stored in, or provided by handlers added to, any context but the root, and every
  per-call (`with`, stash) value, but keeps the root's own (configuration stored in the root is the common
  case). Under a rooted holder the default walk becomes `handle_ancestors_checked`, which offers each
  context's values and handlers in the usual order and checks where an answer came from; the axis walk
  checks per context too. For `Lazy`, the composer it keeps is `detached_holding()`: still no frames (so
  `Lazy` still breaks cycles), but a new `holder` field carries the holder, consulted after the frames.
- **Problems.** A test resolving the rooted type along an axis couldn't reach the axis check, because
  nested calls fall back to the default axis; a constructor that resolves along an axis itself covers it.
  The README's test totals had drifted; they were recounted.
- **Verification:** the five CI commands pass; 6 new tests in `tests/scoped.rs` (now 21).

### 52. Y2: custom lifestyles

- **Request.** TASKS.md Y2: pluggable lifestyles (Go's `LifestyleProvider`, `LifestyleInit`) selected with
  `#[handler(lifestyle = L)]`, and `Error::ScopeInactive` for a scoped resolution in an inactive context.
- **Decisions.** `single`, `scoped` and `rooted` stay built in, with `Lifestyle::Custom` added, because
  their cache cells, captive rules and disposal/contextual hooks live in `invoke` and `Scope`, and
  rewriting them as providers wasn't simple. `trait LifestyleProvider { async fn get(&self, ctx:
  &HandleContext<'_>, create: Create<'_>) -> Result<Outcome, Error> }` with a private `DynLifestyle` twin;
  the binding is in `ctx.binding()`, so it isn't a separate parameter. It returns an `Outcome` rather than
  an `Instance` so providers returning many values work. `Create` wraps the rest of the pipeline
  (filters, method, open-provider check) as a boxed future that runs only if awaited. `invoke` calls the
  provider after cycle detection and the frame push, where the cache lock would be; captive checks treat a
  custom lifestyle as transient (its lifetime is unknown). One provider per binding, made with `Default`
  in `describe()`, like a `#[resolver]`; `Binding::custom_lifestyle(l)` by hand. The macro's
  `LifestyleOpt` gained `Custom(Type)` (no longer `Copy`), accepted on `#[handler]`, `#[provides]` and
  `#[constructor]`, and conflicting with the other three. `Error::ScopeInactive { dependency }` is
  checked before the cache, as Go's `getContext` checks the state first; a context that has fully ended
  still fails earlier with `ContextEnded`, so the new error shows while it is ending.
- **Problems.** The conflict message now names `lifestyle = ..`, so the `lifestyle_conflict` and
  `unknown_handler_option` trybuild snapshots changed; the conflict case gained a custom lifestyle.
- **Verification:** the five CI commands pass; 10 tests in `tests/lifestyle.rs` and a doctest on
  `LifestyleProvider`.

### 53. F1: filter stages, filtered scopes and `Next` helpers

- **Request.** TASKS.md F1: Go's stage constants used by the built-in filters, filters a handler changes at
  runtime, `Next::pipe_with`, `abort` and `fail`, and the rest of `filter_test.go`.
- **Decisions.**
  - `filter` is now a public module, with `filter::stage::{FILTER, LOGGING, AUTHORIZATION, VALIDATION}` at
    Go's values. The `FILTER_ORDER` constants stay, as aliases. **The built-in orders changed**: logging 500
    → 10, authorization 750 → 30, validation 1000 → 50, `Routes` 0 → 9. Their relative order is the same,
    but a filter with an explicit order between the old and new values now runs on the other side of them.
  - `Next` holds the pieces of the invocation instead of a closure bound to one composer, and builds the
    `Invocation` when it reaches the method. `pipe_with` continues with a new `HandleContext`. The filters
    of a call are chosen before it starts, so options on the new composer affect nested calls only, as in Go.
  - `abort` existed already. `fail` takes an `Error`, so a foreign one goes through `Error::failed`.
  - Go puts a `FilteredScope` on each binding; here bindings are immutable and shared, so a `FilterSet`
    (a shared `RwLock`) lives in the handler, and `#[handler(filters_from = field)]` generates
    `HandlerDescriptor::filters_from`. Each call takes a snapshot. Go compares providers by identity;
    `FilterSpec::is_same` compares the filter type, or the shared instance.
- **Tests already covered elsewhere:** `Skip Pipeline` in `tests/builders.rs`, the `single` error and panic
  cases in `tests/results.rs`. Go's compound handlers (reflection over `Next` methods) are ported as plain
  filters with the same results.
- **Verification:** the five CI commands pass; 12 new tests in `tests/filters.rs` (now 18), 2 compile-fail
  cases and doctests on `Next::pipe_with` and `FilterSet`. The `unknown_handler_option` snapshot changed.

### 54. E1: `effect::Async`, `effect::Group`, `effect::ensure`

- **Request.** TASKS.md E1: Go's effect helpers, with a resolved `Spawn` service and a tokio implementation.
- **Decisions.**
  - `effect` and `rt` are now public modules. `rt::Spawn` is object-safe, resolved as `dyn Spawn`;
    `rt::TokioSpawn` is a `Feature` behind the new `tokio` feature. A missing one is `Error::NoSpawner`.
  - **The context of an `Async` effect.** `HandleContext` borrows the callback, whose input belongs to the
    caller, so it can't outlive the call. The effect gets a copy: key, policy, constraints, groups, the
    binding's description and metadata, and the composer without its resolution chain or batch, but no input
    or attachment (`Callback::detached`, `Binding::detached`).
  - Go's `Async` returns a promise that the callback awaits. The task asks for an effect that isn't awaited,
    so a failure has no caller to go to: `on_error` gets it, else the `logs` feature logs it.
  - `Group` waits for every effect rather than dropping the others at the first failure, which could cut I/O
    short. Go also leaves the started ones running.
  - Go's `Ensure` checks a value at runtime. `ensure` takes an `impl Effect` and returns a type-erased
    `AnyEffect`; a `diagnostic::on_unimplemented` message explains what to do with a type that isn't one.
- **Verification:** the five CI commands pass; 10 new tests in `tests/effects.rs` (now 19, including Go's
  `effect_test.go`), one in `tests/tokio.rs`, a compile-fail case and doctests on `Group` and `Spawn`.

### 55. E2: batch completion results and `RouteReply`

- **Request.** TASKS.md E2: return each batcher's completion result, and the router's `RouteReply` list.
- **Decisions.**
  - `Batcher` gained an associated `type Output`, so `complete` stays typed and the batch erases it into an
    `Instance`. **This breaks existing batchers:** add `type Output = ();` to keep one as it was (associated
    types can't have defaults in stable Rust).
  - `batch` and `batch_tagged` are unchanged; `batch_with_results` and `batch_tagged_with_results` also
    return a `Vec<Instance>`. Every batcher has an entry, `()` included, as in Go. A failed batch
    returns only its error, though every batcher still completes.
  - `RouteReply.responses` holds `api::Response`s, so a failed message is an `Err` there and doesn't fail the
    batch. It is empty when the route gave no per-message responses, as in Go. Routes are in the order they
    were first used (Go's map order is random).
- **Verification:** the five CI commands pass; 4 new tests in `tests/batch.rs` (now 17), one in
  `tests/api.rs` (now 26) plus Go's result assertions in the existing route batch tests, and a doctest on
  `batch_with_results`.

### 56. U1: fallible features, feature closures and feature sets

- **Request.** TASKS.md U1: Go's `Install` error, `FeatureFunc` and `FeatureSet`.
- **Decisions.**
  - `install(self, Setup) -> Setup` stays; `Setup::fail(error)` records a failure and the setup goes on.
    `try_build` returns the errors as a flat `Error::Multiple` (`Error::join`, now also used by
    `HandleResult`). `build` panics on them, so existing callers are unchanged.
  - Closures implement `Feature` through a blanket impl over `FnOnce(Setup) -> Setup`. It coexists with the
    impls on structs, tuples and `Vec` because `FnOnce` is a `#[fundamental]` trait.
  - Sets are tuples of up to eight features and `Vec<F>`, which covers `Vec<Box<dyn DynFeature>>` since a
    boxed feature is a feature.
  - A failed setup ends its context, which Go leaves open.
- **Verification:** see U4.

### 57. U2: feature dependencies, install-once and overrides

- **Request.** TASKS.md U2: `DependsOn` with level-order installation, and `Tag`.
- **Decisions.**
  - **Features are now installed when the context is built, after everything registered on the `Setup`
    directly.** Before, `install` ran at once, in call order. Go does the same, and overriding in any order
    needs it, but it changes which handler is asked first when a feature and the application both answer.
    Two tests relied on the old order (a `validator`/`garde` adapter installed before a `#[validates]`
    handler); they now register the adapter with `Setup::raw`.
  - `Feature::tag()` returns an `Option<Key>`, by default the feature's type. The task proposed a `TypeId` for
    every feature, but closures returned by one function share a type while capturing different values, and
    the second would silently be dropped. So closures and sets return `None`, as Go's `FeatureFunc` never
    tags itself. `Key::name` gives a feature a tag of its own.
  - In Go a duplicate's dependencies are still queued, because `Install` checks the tag itself. Here the
    duplicate is dropped whole, which also ends dependency cycles.
  - `Feature` requires `Send + 'static`, so a `Setup` can wait in a queue and cross threads.
  - `json::Feature` depends on `api::Feature`, `miruken_http::Feature` on its `json::Feature` (now `Clone`),
    and `jwt::Feature` on the new `jwks::Feature::shared()`, which installs the process-wide cache. A
    `json::Feature` the application installs replaces the http feature's, registrations included.
- **Verification:** see U4.

### 58. U3: after-install hooks and bootstrap

- **Request.** TASKS.md U3: `AfterInstall` and `Bootstrap`, with timeouts and shutdown on root end.
- **Decisions.**
  - The task proposed `Feature::after_install(&self, ctx)`, but `install(self, ..)` consumes the feature, so
    nothing is left to call it on. `Setup::after_install(hook)`, called from `install`, can move the
    feature's state into the hook. Go only calls `AfterInstall` on the features given to `setup.New`; here
    a dependency's hook runs too.
  - `Bootstrap` has `async fn` methods, with the object-safe twin `DynBootstrap`. The twin is public because
    it is the key bootstraps are resolved by.
  - **After a failed startup** Go returns the error and leaves the other bootstraps running. `start` waits for
    every startup, then shuts down those that succeeded. After a timeout the unfinished ones are dropped.
  - **`shutdown` runs before the context ends**, so a server can finish its requests and bootstraps can still
    use scoped instances. Go shuts down while disposing the ended context, and panics on a failure.
  - **`end()` can't await.** Blocking on the current thread would panic inside `block_on`, and could
    deadlock a runtime. So the work goes to the `rt::Spawn` service, or to a thread `end()` joins, which keeps
    Go's blocking behaviour for applications without a runtime.
  - **Timeouts** use a timer thread (`rt::timeout`) that ends as soon as the work does, since the core has no
    runtime. So the timeout tests use a short real timeout against work that never finishes, instead of
    tokio's paused clock, which doesn't affect that thread.
- **Verification:** see U4.

### 59. U4: excluding specs and observing bindings

- **Request.** TASKS.md U4: `ExcludeSpecs` and the observers that features such as openapi need.
- **Decisions.**
  - `Setup::exclude(predicate)` applies to handler types, as in Go: instances are always kept. Both `exclude`
    and `observe` run at build, after the features, so the order of the calls doesn't matter.
  - `Setup::observe` passes the whole `HandlerDescriptor` instead of one call per binding. Its accessors, and
    those of `Binding` (policy, key, kind, name, lifestyle, constraints, metadata), were already public;
    `HandlerDescriptor::is::<T>()` is new.
- **Verification (U1 to U4):** the five CI commands pass. 29 new tests in `tests/setup.rs` (Go's
  `setup_test.go`, plus partial startup failures, `end()` with and without a spawner, and install order), one
  each in `tests/tokio.rs`, `tests/jwt.rs` and `miruken-http/tests/feature.rs`, and 6 doctests.

### 60. N1: stash entries keyed by name

- **Request.** TASKS.md N1: Go's `StashPutKey`, `StashGetKey`, `StashGetOrPutKey(Func)` and `StashDropKey`.
- **Decisions.**
  - The `*_key` methods on `Stash` take `impl Into<Key>`. `Key` gained `From` for `&'static str`, `String` and
    `Cow<'static, str>`, which make names.
  - `get_key` is typed, where Go returns `any`: a value of another type is `None`, and `get_or_put_key`
    replaces it. `hide_key` is Go's `StashPutKey(h, key, nil)`.
  - Injection needed no change: `#[key("..")]` already looks in the stash first.
- **Verification:** see N3. Go's `stash_test.go` has no keyed cases, so the tests repeat its typed ones by name.

### 61. N2: `Timespan`

- **Request.** TASKS.md N2: Go's `Timespan`, with `Display`, `FromStr` and serde.
- **Decisions.**
  - The task describes a .NET-style wire type, but Go's `Timespan` only has `Format(layout)`, and only `logs`
    uses it, with `15:04:05.000000`. `Display` writes that format. Go's clock starts over after 24 hours,
    which can't round-trip, so days go in front as in .NET's `TimeSpan`.
  - Precision (`{:.3}`) stands in for Go's layout argument; other layouts aren't supported.
  - The fraction is cut to six digits by default, in json too. .NET reads at most seven, so nine would
    break it.
  - `logs` keeps its numeric `duration_us` (entry 27).
  - Parse failures are the new `Error::InvalidTimespan`.
- **Verification:** see N3.

### 62. N3: the remaining `api` and json tests

- **Request.** TASKS.md N3: a Rust equivalent, or a reason, for every case in Go's `api/test`,
  `api/json/stdjson/test` and `cascade/test`.
- **Decisions.**
  - Most cases were already ported. Added: the stash "Unmanaged" case, the cascade test's calls through
    `send` and `post`, `[]any` holding a typed value, the camelCase writer, decoding into a map, and
    polymorphic decoding of an untyped object.
  - Not applicable: `message_test.go` "Success" and "Failure" (the `either` monad, which is `Result` here),
    and both `feature_test.go` files (generated handler lists without cases). Comments in `tests/api.rs` and
    `tests/json.rs` say so.
- **Problem.** The `[]any` case found a bug: polymorphic json wrote a `Vec<json::Any>` with its Rust type name
  instead of `[]interface {}`. The type is now registered under that id. Decoding the id still gives a
  `Vec<Value>`; `decode_slice_many_any` gives the typed elements.
- **Verification (N1 to N3):** the five CI commands pass. 12 new tests: 5 in `tests/api.rs`, 1 in
  `tests/effects.rs` and 6 in `tests/timespan.rs`, plus new assertions in `tests/json.rs` and doctests on
  `Stash` and `Timespan`.

### 63. L3: `logs`: a per-handler logger and verbosity

- **Request.** TASKS.md L3: Go's logger per handler, named after its type, and a verbosity the filter honours.
- **Decisions.**
  - **The handler's name comes from the parameter's `DepSpec`**, which `#[handler]` now fills in
    (`DepSpec::for_handler`, read with `DepSpec::handler()`). The task proposed the frame stack or
    `HandleContext`, but only `provides` calls push frames, so a `#[handles]` method called while something is
    being resolved would get the resolving handler's name, and a `Dependency` isn't given the `HandleContext`.
  - **Runtime targets.** The `tracing` macros need a constant target, so `logs/callsite.rs` builds callsites on
    first use, one per target and level, with `tracing-core` (now a direct optional dependency; it was already
    in the tree). They are leaked, which `tracing` requires of callsites, so the number is bounded by the
    handlers. A disabled level returns before any of that.
  - **`Logger` doesn't hold a span**, as the task suggested: one kept by a `single` would keep its parent open
    forever. `Logger::span()` makes one on demand.
  - **`Logger` works without `logs::Feature`.** In Go the feature supplies the root logger; here the subscriber
    is global.
  - **Verbosity.** A binding's `Verbosity` metadata, else `Feature::verbosity`, sets the span's level and lowers
    "handling" and "completed" to it. `Feature::level` still sets only the span's. Go drops failures along with
    the rest when the filter is suppressed; here they are still logged as errors.
- **Not ported:** Go's "Build" case resolves a logger from the context. `Logger::of` and `Logger::named` need none.
- **Verification:** the five CI commands pass. 12 new tests in `tests/logs.rs` and 3 doctests.

### 64. S10: `security`: principal parsing and principal metadata

- **Request.** TASKS.md S10: parse principals from text, and declare required principals in metadata that way.
- **Decisions.**
  - **The `kind:name` text is the port's own.** The task describes Go's `principal.Parse("role:admin")`, but Go's
    `Parse[T](val)` turns a claim (a string or a list) into principals of one type `T`, and the tag is
    `name:"admin"` on a typed field. The claim form already exists in the `jwt` module; elsewhere it is
    `names.map(Role::new)`.
  - The name is everything after the first colon, so scopes such as `orders:read` work. `scope` is a kind only
    with the `jwt` feature, which defines `Scope`. `System` has no kind, so text can't name the principal that
    bypasses security.
  - **Mistakes fail closed.** An empty name (an error in Go's `InitWithTag` too), an unknown kind, an empty list
    and a stray comma are all the new `Error::InvalidPrincipal`, never a shorter list.
  - **`Requires::parse` panics** on bad text, since `#[meta(expr)]` takes a value, not a `Result`. It happens
    when the handler is registered, so a misspelled literal can't leave a method unprotected. `Requires`
    implements `FromStr` for text that isn't a literal.
- **Verification:** the five CI commands pass. Go has no tests of `Parse`, so the 8 new tests in
  `tests/security.rs` cover its one-or-several behaviour and the port's syntax, with 3 doctests.

### 65. V3: validation: outcome on the source, and self-validating types

- **Request.** TASKS.md V3: Go's `SetValidationOutcome`, and validating any type that implements `ValidateMe`.
- **Decisions.**
  - **The outcome is set by every validation**, not only by the filter as the task says: Go sets it in
    `Constraints`, which explicit validations use too, and its "Default" and "Group" tests check that.
  - `ValidationAware` is found through the type's declared `Upcast`. It receives a clone of the outcome,
    since the caller and `Error::Validation` need it as well (Go shares a pointer).
  - `validate_me::<T>()` registers a raw handler for `T`, like the `validator` and `garde` adapters, so it
    also works with `without_inference`. Unlike them it doesn't stop later validators, as in Go.
  - `OpenValidator` is in Go's tests, not its library. With A1 the same validator can be written over
    `&dyn ValidateMe`, so the port has a test and a Guide note for it rather than a type.
- **Not ported:** Go's "Cannot add path outcome directly" panic. Errors are messages here, so an `Outcome`
  can't be added as a nested one that way. A comment in `tests/validates.rs` says so.
- **Verification:** the five CI commands pass. 6 new tests in `tests/validates.rs`, outcome assertions in the
  ported ones, and 2 doctests.

### 66. W1: `serve(ctx, config)`

- **Request.** TASKS.md W1: Go's `httpsrv.ListenAndServe` and `Config`.
- **Decisions.**
  - `axum::serve` has no timeouts, so `Server` accepts connections itself and hands them to hyper. hyper has one
    timer for reading headers, which also runs while a connection is idle, so a short header timeout would close
    idle connections. The stream (`TimedStream`) has the deadlines instead, like Go's `SetReadDeadline`: what the
    connection is doing decides which applies. The body's deadline is on the body, so that its handler fails.
  - **A handler past `write_timeout` is answered 503** and dropped. Go lets it finish and then can't write.
  - `serve` runs until the context ends. `Server` is separate for applications with their own routes, and because
    `serve` can't tell the port it was given for port 0.
  - "Auth from the installed features" needed `Authentication` to be a feature. The docs routes aren't added to
    `app`: publishing the schema should be a decision.
- **Verification:** see W4.

### 67. W2: http handlers and middleware resolved through miruken

- **Request.** TASKS.md W2: Go's `H[T]`, `M[T]`, `Handler`, `Middleware`, `Use` and `Pipe`.
- **Decisions.**
  - The traits take a `&Composer`, where the task says `&Context`. Go passes a `miruken.Handler`, and a
    middleware can go on with another: `composer.with(..)` is a `Composer`, not a `Context`. The request's context
    is still there as `RequestContext`.
  - The composer a middleware goes on with travels in the request's extensions, so `handler::<T>()`, `Inject` and
    `router(ctx)` see it past any axum layers in between.
  - `Next` is owned, not borrowed, so that `async fn` functions can be middleware.
  - Blanket impls for functions sit beside impls for types because the `Fn` traits are fundamental.
- **Verification:** see W4. The Go cases that find a method by reflection resolve from the composer instead.

### 68. W3: content negotiation, `api::Content` and multipart over http

- **Request.** TASKS.md W3: formats picked through the maps, content messages and multipart bodies.
- **Decisions.**
  - Formats map between `Message` and `Vec<u8>`. The json one (`json::MessageMapper`) is in the json feature and the
    multipart one in `api::Feature`, as in Go. Both skip filters, so an application's global filters don't see the
    transport. `miruken-http` now enables `content`.
  - For a wildcard the server must know which mapper answered. Go has `It.Matched`; here a required per-call filter
    reads the binding's `Format`.
  - `read_multipart` reports a malformed body as `Error::Content`, not `Error::Failed`, so the server can answer 400.
  - The client names what it accepts: reqwest sends `*/*` otherwise.
- **Verification:** see W4.

### 69. W4: OpenAPI from bindings, servers, OAuth and a bundled UI

- **Request.** TASKS.md W4: the document built from every handler, `servers`, `Config`, `ExtraComponents` and the UI.
- **Decisions.**
  - **`#[handler]` wraps `#[handles]` bindings in `__message_schema!`**, which is only the binding without
    `miruken`'s new `openapi` feature. With it, autoref specialization on the concrete types attaches a
    `MessageSchema` as binding metadata, so the core needed no new field.
  - Json ids are only known once the context is built, so the `ApiSchema` is completed by an after-install hook.
    An example can therefore no longer be checked when it is given: one that matches nothing fails the setup, where
    it used to panic.
  - Messages without a json id are left out, since they can't be sent.
  - `base` takes json, in place of Go's `openapi3.T`, so every part of the document is open without a builder for
    each.
  - The client id is written into a script, so `<` is escaped.
  - The bundled files are Go's (Swagger UI 5.9.1). `oauth2-redirect.html` is served with the CDN too: it must have the
    page's origin.
- **Verification (W1 to W4):** the five CI commands pass, and rustdoc and the tests also for `miruken-http` without
  features and with `openapi` alone. 48 new tests and 11 doctests. The bundled page was opened in a browser, nested under a
  prefix: it lists the operations, the server and the sign-in button. Its "Try it out" was not clicked through (the
  same request was sent with curl), nor was a sign-in with a real provider.
- **Found on the way.** The `miruken` test totals in Status were 18 short; they are measured again.
  `WithFlowAlias` was marked as ported in `GO_FEATURE_MAP.md` and isn't.

### 70. `WithFlowAlias`

- **Request.** Port Go's `auth.WithFlowAlias`, found missing in entry 69.
- **Decisions.**
  - `flow_alias` and `with_flow_alias` use `login::Context::from_config`. The http crate's `security` feature now
    enables `miruken`'s `config`, which adds no dependency.
  - **A missing or invalid configured flow is a 500.** Go challenges with the error as its description, which
    blames the client and shows it the configuration.
- **Verification:** the five CI commands pass, with 4 new tests in `miruken-http/tests/auth.rs`.

### 71. T1: the remaining core tests

- **Request.** TASKS.md T1: a Rust equivalent, or a reason, for every case in Go's `test/` and `context/test/`.
- **What was missing.** Most cases were ported with their features. Added: in `tests/handles.rs` Multiple,
  Everything, EverythingImplicit, the Dependencies cases with values from the call, Execute (any type, All),
  Function Binding and the async cases; in `tests/provides.rs` Implied, NotHandledReturnNil, Key, Open, OpenScoped,
  Multiple, Specification, Constructor, With, Function Binding and the async cases; Infer and Returns Promise in
  `tests/creates.rs`; a filtered `single` in `tests/filters.rs`; No Batch After Await in `tests/batch.rs`. The
  context, constraint, graph, options, result, callback and effect tests were complete.
- **A bug.** A `#[strict] Vec<Arc<T>>` that nothing provides was an empty `Vec`. In Go it is unresolved, so the
  binding doesn't apply, and StrictSlice checks that. The port now does the same, and `Option<Vec<Arc<T>>>` is a
  dependency for Go's `args.Optional` with `args.Strict`. **This is a breaking change** for a handler that relied
  on the empty `Vec`.
- **Not applicable:** PointerIndirect, EverythingSpec, Metadata/Invalid, Execute/Mixed and Invalid of the handles
  test, Invalid of the provides test, Errors of the options test, and all of `runtime_test.go`. The Tests section has
  the reasons.
- **Ported with another outcome:**
  - Execute/BestEffort is `Error::NoResponse` instead of a zero value.
  - No Batch After Completed: awaiting a batched result in the batch's own body fails, where Go completes the batch
    meanwhile.
  - Lists/Array: a provider returns a `Vec`, not an array.
- **Verification:** see T3.

### 72. T2: the remaining package tests

- **Request.** TASKS.md T2: the same for the config, logs, security, validation, http, setup, `provides.For` and maps
  tests.
- **What was missing.** Only `validates/play`'s users with and without tags, now in `tests/validates_validator.rs`.
  Go gives the rules of an untagged type to a validator; here they are a hand-written `validator::Validate`. The
  test compares which rule fails on which field, not Go's message texts.
- **Not applicable:** Build and verbosity of the log test, and Cannot add path outcome directly of the validates test.
- **Verification:** see T3.

### 73. T3: the feature map

- **Request.** TASKS.md T3: every row of `GO_FEATURE_MAP.md` ✅, or ➖ with the reason.
- **Decisions.**
  - Most open rows were stale: X1 to X4, Y1, Y2 and U4 had landed without updating them.
  - **Parts of multipart bodies that aren't json** were a real gap. Go maps them by their media type, and since W3
    the formats to do that with exist, so `write_multipart` and `read_multipart` use them. A nested multipart main
    part stays bytes, so that a body can't make the mapper recurse. A main part nothing decodes stays bytes too.
  - Two rows were split, so that what can't be ported has its own ➖ row: `maps` overrides inside nested polymorphic
    json fields, and multipart over readers and writers. Nil slices and zero values for a missing configuration path
    are ➖ as well.
  - The links of the Source column had drifted from the code. They were traced back to the line they first pointed
    at and updated.
  - None of the "Decisions needed" in TASKS.md was resolved by a task, so all four stay.
- **Verification (T1 to T3):** the five CI commands pass. 22 new tests.

### 74. Tasks for the remaining behaviour differences

- **Request.** Check that the port is at parity with miruken-go before optimizing it, then write tasks for the gaps.
- **How.** Compared Go's exported functions and test cases with the port, then ran the same small programs against both
  libraries where the code looked different.
- **Found.**
  - A cascaded `publish` that nothing handles fails the call. Go ignores it.
  - Async handlers of a greedy call, async dependencies, and async effects run one after the other. Go overlaps them.
  - `Cascade.WithConstraints` and the play validator's `UseTranslator` are missing.
  - Three differences were recorded but can be closed: `effect::Async` isn't waited for, requested validation groups
    don't exclude validators without one, and a best-effort request has no form without an error.
- **Decisions.**
  - The tasks are M1 to M12 in `TASKS.md`. The rows concerned in `GO_FEATURE_MAP.md` are ⚠️ again.
  - Overlapping dependencies would turn some `Error::Cycle`s into deadlocks, so M4 (cycle detection across
    resolutions) comes before M5. It also covers the cross-task `single` deadlock.
- **Verification:** documentation only; no code changed.

### 75. M1: a cascaded publish that nothing handles

- **Request.** TASKS.md M1: `Effects::publish` behaves like `ctx.publish`, so an event without a handler doesn't fail
  the call, as in Go.
- **Cause.** It was a greedy *command*, and a cascaded command that nothing handles is a hard error.
- **Decisions.**
  - `Cascade::publish(event)` is new and sends with `Composer::publish`. `Effects::publish` uses it. Each message
    knows how it is delivered, so a cascade can mix commands and events.
  - As with `ctx.publish`, and in Go, an event now gets a stash of its own, and a subscriber that panics is an
    `api::Panicked` error.
  - `Cascade::greedy()` keeps failing when nothing handles a command: it ports Go's `Cascade.Greedy`.
- **Verification:** the five CI commands pass, with 5 new tests in `tests/effects.rs`.

### 76. M2: `Cascade::with_constraint`

- **Request.** TASKS.md M2: port Go's `Cascade.WithConstraints`, so cascaded messages are sent with constraints.
- **Decisions.**
  - `Cascade::with_constraint(c)` adds one constraint and can be repeated. Go's method takes them all at once, and a
    second call replaces the first.
  - `apply` adds each one as a layer, as `Composer::with_constraint` does, on the composer it sends through. The
    constraints that a `with_handler` composer already has therefore still apply, and nested calls don't see any.
  - They apply to events too. Go's `cascade.Messages` (`Post`, `Publish`) has no constraints, but here one `Cascade`
    holds both kinds of message.
- **Problem hit.** A test handler took `&Composer` and was silently never matched. Handlers take `Composer` by value.
- **Verification:** the five CI commands pass, with 5 new tests in `tests/effects.rs` and a doctest.

### 77. Publish goes on after an unhandled cascade

- **Request.** Check that no publish fails because nothing handles a message, with or without effects, as in Go.
- **Found.** Running the same cases against both libraries, one differed: a subscriber cascading a command that nothing
  handles failed the publish, and the subscribers after it never ran. Go skips that subscriber and runs the others. A
  subscriber that fails for another reason, or panics, fails the publish in both.
- **Decisions.**
  - A best-effort call marks its callback, and the dispatch loop (`Callback::skips`) then treats an unhandled message as
    soft even when an effect wrapped it in `Error::Failed`. Ignoring the error only at the end of the call would have
    hidden the skipped subscribers.
  - `command` and `command_all` keep the hard error (log entry 7). In Go they skip the handler too.
- **Verification:** the five CI commands pass, with 2 new tests in `tests/effects.rs`.

### 78. M3: effects and cascaded messages overlap

- **Request.** TASKS.md M3: the effects of one result, and the messages of one `Cascade`, overlap as Go's do.
- **Decisions.**
  - `rt::overlap` is the shared rule (M5 to M7 reuse it): poll each future once, in order; go on to the next if it is
    pending; then await the pending ones together. A ready output that "stops" keeps later futures from being created.
  - A ready failure stops later effects. Those already started finish, and the first failure in order is returned, as
    in `Group`. Go returns the first failure in time, and at once when an effect fails without waiting.
  - An effect that fails *after* waiting no longer stops the next ones: they have already started.
  - `Group` still starts every effect even when one fails at once, so it keeps its own `join_all`.
- **Problems hit.**
  - The helper first took an iterator. A `Cascade`'s future then wasn't provably `Send` ("implementation of `FnOnce`
    is not general enough"), and annotating the closure didn't help. It takes a `next` closure instead.
  - Three tests asserted the old order: `effect_errors` and the two group tests. They now expect the overlap.
- **Known limitation.** Overlapping effects can reach the `single` deadlock that M4 removes; only two tasks, a
  `Group` or `concurrent` could before.
- **Verification:** the five CI commands pass, with 6 unit tests in `rt.rs`, 3 new tests in `tests/effects.rs`, and 2
  in `tests/tokio.rs` that finish only if the effects, or the cascaded commands, overlap.

### 79. M4: cycle detection across overlapping resolutions

- **Request.** TASKS.md M4: two overlapping resolutions that each build a cached instance the other needs fail with
  `Error::Cycle` instead of waiting forever. M5 needs this, and it ends the cross-task `single` deadlock.
- **Decisions.**
  - `waits.rs` holds a graph of waits, shared by a root context and its children. A wait that would close a loop is
    refused. Only a contended lock gets there, so a cached instance costs no more than before.
  - The design had only the *nearest* instance being built wait. That misses a deadlock: `Outer` builds `Inner`
    itself, `Inner` waits for `Other`, and `Other` waits for `Outer`. So every instance being built up the chain is
    recorded as waiting. A test covers it, and hangs with the nearest alone.
  - A frame is marked as building only while it holds the cell. A composer kept after the construction still carries
    the frame, but no longer counts as waiting.
  - The error's path is the chain's own keys, then those the graph leads through, so it ends where the loop started.
- **Problem hit.** The tests first stored their fixtures in the context, which a `single` may not capture
  (`Error::Captive`). They are `single` handlers now.
- **Verification:** the five CI commands pass, with 5 unit tests in `waits.rs` and 6 new tests in `tests/tokio.rs`.
  Without the graph, the 4 that expect a cycle time out.

### 80. M5: dependencies of a method overlap

- **Request.** TASKS.md M5: the dependencies of a handler method, constructor or `#[init]` resolve together, as Go's do.
- **Decisions.**
  - `rt::both` is M3's rule for two futures of different types, and the macro nests it: `both(a, both(b, c))`. The
    result is typed, so there are no slots to unwrap and no limit on the number of parameters.
  - The futures are pinned in the generated body and passed as pointers. Nothing is boxed, and nesting doesn't copy
    them.
  - Failures follow M3: one that fails without waiting keeps later ones from starting, those already started finish,
    and the first in parameter order is returned. Go returns at once when a dependency fails without waiting.
  - A method with no or one dependency generates the same code as before. So do `&HandleContext`, attachments and the
    `&mut` target, which don't await. Those that come after the first dependency are read once all dependencies are
    resolved.
- **Verification:** the five CI commands pass, with 4 unit tests in `rt.rs`, 6 new tests in `tests/tokio.rs` (run 5
  times) and 1 in `tests/provides.rs`. The four overlap tests finish only if the dependencies overlap. `tests/ui` is
  unchanged.

### 81. M6: greedy dispatch: results apart from the callback

- **Request.** TASKS.md M6: each handler of a greedy call gets its own place for results, so that M7 can run them
  together. A refactor with no change in behaviour.
- **Decisions.**
  - `Callback::fork()` copies a callback without its results, and `merge` appends a fork's results. Both are
    `pub(crate)`.
  - The loops that repeated the stop rule now share one macro, `offer_each!`. It is a macro because the
    offered future borrows both the callback and its surroundings, which a closure bound can't express with `Send`.
  - Only a greedy loop with more than one thing to offer the callback to forks. Inference sends a greedy resolution for
    every inferred call, so the common case of one provider has to stay cheap.
  - A layer's handlers and everything below the layer are two forks, so M7 can overlap them too.
- **Visible difference.** A raw handler, a filter or an interceptor in a greedy call no longer finds the results of the
  handlers before it in `result_count()` and `results()`. Nothing in the library read them. It is documented on
  `Handler` and `Callback::results`.
- **Verification:** the existing tests passed unchanged before any were added. 5 new unit tests in `callback.rs`, and 1
  in `tests/callbacks.rs` mixing layer, context, raw, inferred and instance handlers.

### 82. M7: greedy calls and `map_all` overlap

- **Request.** TASKS.md M7: the async handlers of `command_all`, `request_all`, `resolve_all`, `broadcast`, `notify` and
  `publish` overlap, as Go's do, and so do the elements of `map_all`.
- **Decisions.**
  - The forks of `offer_each!` run through `rt::overlap` (M3), so one change covers every loop: layers, batchers,
    contexts, registered entries, inferred instances and the methods of one handler.
  - A handler that stops or fails without waiting keeps later ones from starting, as before. One that does after
    waiting can't. Handlers that have started finish, and results and failures combine in dispatch order.
  - Calls that aren't greedy stay one at a time. Go counts a pending handler as handled and never tries the next; the
    port falls through once it knows the answer. Recorded in Differences.
  - `map_all` maps its elements through `overlap` directly. Go panics there when a mapper returns a promise; the
    port does what Go meant to. Recorded in Differences.
- **This is a visible change:** handlers of one greedy call may now interleave at their `.await`s. Handlers that don't
  wait still run one after the other.
- **Verification:** the five CI commands pass, with 16 new tests in `tests/tokio.rs`. The overlap tests wait on a
  `Barrier` of 2, so they finish only if the handlers overlap. One checks that two handlers of a call whose singles
  need each other fail with `Error::Cycle` (M4) and don't hang.

### 83. M8: `effect::Async` is waited for, as in Go

- **Request.** TASKS.md M8: a call waits for its `Async` effects and fails when they do; running an effect in the
  background gets a name of its own.
- **Decisions.**
  - The old `Async` is now `effect::Detached`, unchanged: `on_error`, its detached context, `Error::NoSpawner`.
  - The new `Async` spawns its effect and awaits a oneshot channel. A panic becomes `api::Panicked` (operation
    `effect`), as in `post` and `send`. A spawner that drops the effect is the new `Error::EffectDropped`.
  - Its context has no input or attachment, like `Detached`'s: what is spawned must be `'static`. Go passes the whole
    context. Recorded in Differences.
  - The call waits, so the effect stays part of it. Its composer keeps the batch and the resolution chain, unlike
    `Detached`'s.
- **Problems.** Two checks that report a hang had to follow the effect to its thread. Dependency cycles are found
  on the composer's resolution chain, so keeping it was enough. `Error::AwaitedInBatch` relies on a thread-local, so
  `batch::in_current_batches` marks the same batches while the spawned effect is polled.
  The expected output of `tests/ui/effect_not_an_effect.rs` changed: with a fifth `Effect` type, rustc lists them in a
  shorter form.
- **This is a breaking change:** uses of `Async` become `Detached`. An `Async` without `on_error` still compiles, but
  the call now waits for it.
- **Verification:** the five CI commands pass, with 10 new tests. The tokio one runs two effects that block on
  a `Barrier` of 2, so it finishes only if each has a thread.

### 84. M9: validation groups exclude validators without a group

- **Request.** TASKS.md M9: a validation that asks for groups runs only the validators in those groups, as in Go.
- **Decisions.**
  - The rule is in `constraint::check`, before the other constraints: a callback with groups doesn't match a binding
    without a `Group`. It holds for every policy. `Group` stays implied and still compares the groups itself.
  - `validate_me` and the `validator` and `garde` adapters are raw handlers, which no binding rule reaches. They share
    `validates::ungrouped`, which skips callbacks with groups.
  - A binding in group `"*"` now runs for any requested group, as in Go's `Group.Satisfies`. Before, only a request for
    `"*"` reached it.
- **Problems.** `Binding::matches` returned early when neither side had constraints. Groups aren't among a callback's
  constraints, so that shortcut let validators without a group through; it now checks the groups too.
- **This is a breaking change:** `validate_groups` no longer runs validators without a group, `validate_me` types or the
  adapters. To run those as well, call `validate` too. A source that is `ValidationAware` keeps the outcome of the
  later call.
- **Verification:** the five CI commands pass, with 5 new tests. `tests/inference.rs` and the module's doctest asserted the
  old rule and now expect the new one.

### 85. M10: best-effort requests without an answer

- **Request.** TASKS.md M10: a request that may go unanswered, without an error to match on. Go returns a zero value.
- **Decisions.**
  - `Composer::request_optional` and `send_optional` return `Result<Option<R>, Error>`. They add a `best_effort()`
    layer themselves, so what counts as a failure is the same in both. `request` and `send` are unchanged.
  - `None` comes from the call having no results, not from catching `Error::NoResponse`. A handler whose own nested
    request gets no response fails with that same error, and it stays a failure.
  - As in any best-effort call, a handler that fails because nothing handled a message it sent is skipped, and the next
    one may answer.
- **Not done.** `PolicyCall` has no optional form: the task asks for `request` and `send` only. `send_routed` needs
  none, since a route always answers.
- **Verification:** the five CI commands pass, with 8 new tests and a doctest. Go's Execute/BestEffort is now ported in
  `tests/handles.rs`. The test totals in Status had not been updated since T3; they are recounted.

### 86. M11: translated validation messages

- **Request.** TASKS.md M11: an application chooses the language or wording of the adapters' messages, as with Go's
  `UseTranslator`.
- **Decisions.**
  - `validator`: a new trait `Translator`, given the path and the `ValidationError`. `None` keeps the message or the code.
    The path is the full one the error is recorded at, not only the field's name.
  - `garde`: `Translator` is an alias of `dyn garde::i18n::I18n + Send + Sync`, not a new trait. The alias is there because
    a shared value is found by its exact type, so `dyn I18n + Send` would not be found.
  - `with_i18n` takes its `I18n` by value, but garde implements the trait for `&T`, unsized ones included. Each call
    passes a reference, so nothing is cloned.
  - `translated_by(t)` on the adapter comes first, then what the composer resolves. The `validator` adapter resolves it
    only after a failure. The `garde` adapter has to before validating, since garde words its errors as it goes.
  - Without a translator, `with_i18n` isn't called, so one the application installed around the call still applies.
  - A provider of the translator that fails makes the validation fail, rather than falling back to the default messages.
- **Not done.** `garde::i18n::I18n` can't be implemented for `Arc<T>` here, so `translated_by` doesn't take an `Arc`. To
  share one translator between types, use `with_shared`.
- **Verification:** the five CI commands pass, with 11 new tests and a doctest. Go's `play`
  test declares an optional translator but never supplies one, so there was no case to port.

### 87. M12: the feature map, checked by running both libraries

- **Request.** TASKS.md M12: check the rows of `GO_FEATURE_MAP.md` by running both libraries, exchange messages between
  a Go and a Rust process, and write tasks for what doesn't match.
- **How.** The same programs for both, outside the repository, with go 1.27.5 and miruken-go at `6e291ae`. All of Go's own
  tests pass too. The top-level exported names of every Go package were checked
  against the map; their methods were not.
- **The scenarios of section M.** Each async step takes 100 ms. All match:

  | Scenario | Go | Port |
  |---|---|---|
  | a cascaded publish that nothing handles | succeeds | succeeds |
  | two async commands in one cascade | 101 ms | 101 ms |
  | a handler with two async dependencies | 101 ms | 101 ms |
  | `command_all` reaching two async handlers | 100 ms | 102 ms |
  | `effect.Async` around an effect that fails | waits 101 ms, then fails | waits 101 ms, then fails |
  | validators in groups `G` and `H` and in none; asked for `G` / `H` / `*` / no group | `G` / `H` / `G`, `H` / none's | the same |

- **Over http.** A Go client and a Rust client each called a Go server and a Rust server.
  - These match in all four pairs: a result, a validation error, a `ConcurrentBatch` of successes and failures, a
    `SequentialBatch` that stops at a failure, errors, and a publish.
  - For the same requests, the two servers' bodies are the same for primitives, arrays, nested outcomes, `$type`,
    `Accept` and multipart (form-data and related).
  - A nil slice from Go is refused with a 400 (M15). A `[]any` reaches a Rust client untyped (M16).
- **Found in the port.**
  - Go tries the most specific binding first; the port goes by registration order. A catch-all registered early hides
    specific handlers, providers and mappers (M13). A test and the Guide described this as intended, but Differences
    didn't list it.
  - Go offers instances a callback before types, and on a root context registered handlers before stored values and
    added handlers (M14).
  - `MakeCaller` was in neither the map nor Differences (M17).
- **Found in Go.** These look like bugs, and aren't ported.
  - A Go client can't decode an outcome with nested fields (`cannot add path Outcome directly`), not even from a Go
    server. A Rust client can.
  - A publish that nothing handles is a 404 from a Go server, since it treats `/publish` as `/process`.
  - A batch holding a published message, which has no answer, is a 500 (`source cannot be nil`). The port answers `null`
    for it.
- **Decisions.**
  - The tasks are M13 to M18 in `TASKS.md`. Nine rows of the map are ⚠️ again, so M12's goal of none isn't met.
  - Sixteen rows were added to Differences: the gaps above, and differences on purpose that only the map or the Guide
    mentioned.
- **Not checked by running Go:** authentication, OpenAPI, JWT and JWKS, configuration and logging. They rest on the tests
  ported from Go, and are part of M18.
- **Verification:** documentation only; no code changed. The five CI commands pass.

### 88. M13: the most specific binding answers first

- **Request.** TASKS.md M13: among the registered handlers, the binding closest to the callback's key comes first, as in
  Go: the exact type, then traits, then `any`. Registration order only decides between equals.
- **Ranks.** `Binding::rank` and `Rank` (`binding.rs`): `Exact`, `Upcast` (a declared upcast), `Wild(n)` for a key with
  `n` `Any` parts (`Key::wildcards`), so a `maps` pair with one `Any` part comes before one with two, and two pairs with
  one each (`(Made, *)` and `(*, String)`) are equals, as Go's partial order leaves them.
- **The registry.** Candidates are `Slot`s sorted by `(place, rank, entry, binding)`. `Registry::handle` no longer nests a
  loop per type entry: `next_step` yields one `Step` at a time, so a type whose exact and `any` methods are split by
  another type's trait method is still inferred once, where its first binding stands, and offered the callback on all
  its matching methods in rank order. `dispatch_type` is gone; `type_step` decides for one slot.
- **Instances.** Go doesn't sort `Handlers(..)` between them, so instances and raw handlers keep their place, and each
  offers the callback to its own methods most specific first (`HandlerDescriptor::dispatch` sorts by rank for handlers
  added to a context or a layer). Where the types go relative to instances is M14's: here they come together where the
  first matching type was registered, since Go's inference handler is one handler. A single candidate isn't sorted, and
  no allocation was added for one: the per-entry index vector is gone, and the inference guard allocates only for a type
  with more than one candidate.
- **Equals.** Declared upcasts aren't transitive, so two traits are equals; Go puts a sub-interface first. An
  `implements(dyn T)` binding is keyed `dyn T` and counts as exact, where Go's constructor matches by assignability. Both
  are in Differences.
- **Tests changed.** Three asserted the old order: `command_all_reaches_concrete_and_trait_handlers_in_registration_order`
  (now `.._most_specific_first`), the index tests of `inference.rs`, and `handles_everything_and_broadcasts`, where
  `CounterHandler`'s `Foo` now answers before `EverythingHandler`'s `any`.
- **HTTP.** An application's `#[maps(to = "http:status-code")]` on `&Error` is an equal of the built-in one, so
  registration order still lets it override; `applications_map_their_own_status_codes` passes unchanged.
- **Verification.** The M13 rows of the "Found by M12" table, each in both registration orders, in `variance.rs`,
  `provides.rs`, `maps.rs` and `inference.rs`; the five CI commands pass.

### 89. M14: instances before types, and the root's own order

- **Request.** TASKS.md M14: instances given to `Setup` come before its types, and a root context offers a callback to what
  `Setup` registered before the values stored in it and the handlers added to it.
- **Breaking.** A value stored in the root, or a handler added to it, no longer replaces a registered one. Use
  `Setup::with`, `insert_handler(0, ..)`, a per-call layer or a child context. A handler *instance* registered by a
  feature now comes before an application's handler *type* for the same key.
- **The registry.** A type's slots take a `place` after every entry, so instances and raw handlers sort first.
- **The contexts.** `Composer::places` lists what to offer a callback to, one context at a time. It replaces
  `handle_contexts`, `handle_ancestors` and `handle_ancestors_checked`: the default order used to be every stored value
  of the chain, then every added handler. A child's handler now comes before its parent's stored value, as in Go. Other
  axes use the same list, with the registry once at the end, as before.
- **Indexes.** The root's `HandlerList` really holds an entry for the registered handlers, so `insert_handler`,
  `handlers()` and `len()` agree, as in Go. `HandlerInstance::is_registry` tells it apart. `reset` and `clear` keep it,
  unlike Go's.
- **Captives.** Checked for each context as it answers, for a `single` as for a `rooted` holder. A captive value ends the
  dispatch, so one error is reported, not one for each context that has the value.
- **Problem: the validation adapters.** `garde`, `validator` and `validate_me` were raw handlers, so they would have moved
  ahead of the application's `#[validates]` methods, and a failure in them stops the validators after it. Go's are specs
  that take `any`, the last to run. `Setup::catch_all` gives them that place, whatever the registration order.
- **Not ported.** Go keeps a context's stored values and added handlers in one list, in the order they were added; here
  its values come first. It is in Differences.
- **Tests changed.** Those that asserted the old order, in `builders.rs`, `callbacks.rs`, `contextual.rs`, `inference.rs`,
  `provides.rs`, `results.rs`, `tokio.rs` and `variance.rs`. The last stored a value in the root over a discovered
  provider, and now uses a child.
- **Verification.** The M14 rows of the "Found by M12" table, and `InsertHandlers` at 0 and 1, were run against miruken-go
  at `6e291ae`, with the same order. 8 new tests and a doctest; the five CI commands pass.

### 90. M15: json from Go

- **Request.** TASKS.md M15: a Go client's messages decode without surprises (`null`, nil payloads), and the port can write
  what Go writes (html escaping).
- **`null`.** `json::null_default` is a `deserialize_with` function that reads `null` as `T::default()`. It is opt-in per
  field: dropping every `null` would lose those of `Option<Option<T>>` and `json::Any`.
- **Answers without a value.** `Json::encode_message` already wrote `{"payload":null}`; the `{}` was a special case of the
  http server. It is gone, so a `()` answer is mapped like any other, as in Go, and an application's own
  `#[maps(to = "application/json")]` on `&Message` now sees those too. **This changes the body** of commands and
  of `/publish`; clients of this port read both.
- **OpenAPI.** The document described the empty answer as an object without properties, so it would have been wrong. `NoResponse`
  is now a required `payload` of type `null`. The `payload` of `Response` is required, and may be `null` when a message has
  no response.
- **Escaping.** `Json::escape_html(bool)`, also `Options::escape_html`, wraps the compact or the pretty `Formatter` in
  `EscapeHtml`, which rewrites string fragments, keys included. The prefix isn't json and is left alone.
- **Found in Go.** With `EscapeHTML` off, `encoding/json` still escapes U+2028 and U+2029. Here all five go together, as the
  task asks; it is in Differences. Go's option also has no effect when mapping to `[]byte`, only to a writer.
- **Verification.** The body with nil fields, `{"payload":null}` and the escaped text in the tests were written by miruken-go
  at `6e291ae`. No messages were exchanged with a running Go process; that is part of M18. 6 new tests and a doctest; the
  five CI commands pass. The test totals in Status were out of date and have been counted again.

### 91. M16: typed elements of a `[]any` message

- **Request.** TASKS.md M16: a message or answer that is a `[]any` gives its receiver typed elements, as in Go.
- **The change.** `Vec<json::Any>` and `Vec<serde_json::Value>` are both registered as `[]interface {}`, and the last one
  registered decodes the id. That is now `Vec<json::Any>`. Both are still written alike. Elements decode as a `json::Any`
  field does, so nested lists and types supplied by `#[creates]` work as well.
- **Breaking.** Code that takes a `Vec<Value>` from `send_routed`, `decode_slice_any` or a decoded message must take a
  `Vec<json::Any>`. So must a handler of `&Vec<Value>` that answers messages from the wire; called in process, it still
  gets its `Vec<Value>`. An element with an unregistered type id now fails with `JsonError::UnknownTypeId`, where it used
  to stay json; Go fails too.
- **Kept.** `decode_slice_any` gives a `Value` for a plain array: it names no type.
- **Tests changed.** `to_json_typed_array` and `go_primitive_type_ids_round_trip` asserted the `Vec<Value>`.
- **Verification.** The `[]any` payload of the json test, without its `null`, was decoded by miruken-go at `6e291ae`:
  elements of the same types, with a `float64` for the number. The exchange with a running Go process over http is part of
  M18. 5 new tests; the five CI commands pass.
- **Found in Go.** The port has none of these:
  - a `null` element of a `[]any` panics (`stdjson/poly.go` dereferences a nil `RawMessage`), though Go writes them;
  - a plain array as a message's payload panics too;
  - `GoPolymorphism.Static` returns the same `*[]any` for every `[]interface {}`. A list inside a list therefore becomes
    the outer one and contains itself, and the next message decoded overwrites the list of the one before.

### 92. M17: call a function with resolved arguments

- **Request.** TASKS.md M17: Go's `miruken.MakeCaller`, which calls any function, passing some arguments and resolving the
  others.
- **The change.** `Composer::call` and the public trait `Callable<Args>` (`call.rs`), implemented by macro for functions of 0
  to 8 `Dependency` parameters that return a future. They resolve through `rt::both`, nested as `#[handler]` nests a
  method's dependencies, so they overlap by the same rule.
- **`FnOnce`.** The task says `Fn`. `FnOnce` takes every `Fn`, and also a closure that moves a captured value into its future,
  which is how the arguments Go passes first get there.
- **Errors.** `Error::Unresolved` names `parameter 2 (app::Store)`, counting from 1. Other failures, such as a provider's own
  error or a cycle, are returned as they are, as for a method; Go
  wraps those of dependencies that don't wait in an `UnresolvedArgError`.
- **A `Result` inside a `Result`.** What the function returns is kept apart from a failure to resolve, as in Go, where the
  function's own error is among its results. Flattening it would tie the function to `miruken::Error`.
- **Not ported.** Keys, names and other attributes, which closure parameters can't have, and functions that aren't `async`. A
  `logs::Logger` parameter isn't named after a handler, as there is none. A `#[diagnostic::on_unimplemented]` message says
  what a function needs.
- **Problem.** The overlap test first used a provider that is pending once. `both` polls a pending first future again before
  it starts the second, so that one finished early; the test's provider is now pending three times.
- **Verification.** 15 new tests and a doctest; the five CI commands pass. miruken-go wasn't run: its behaviour was read from
  `call.go` and `funcbind.go`.

### 93. M18: the feature map, checked a third time

- **Request.** TASKS.md M18: run the "Found by M12" rows and the http exchange against both libraries again, and try what M12
  didn't run in Go: authentication at least.
- **How.** The same programs for both, outside the repository, with go 1.27.5 and miruken-go at `6e291ae`.
- **The rows of "Found by M12".** All match. Those of M13 were run in both registration orders:

  | Scenario | Go | Port |
  |---|---|---|
  | `command(&Made)`; an `any`, a trait and a concrete handler | concrete | concrete |
  | the same with `command_all` | concrete, trait, `any` | the same |
  | the same three as methods of one handler | concrete | concrete |
  | `resolve::<Sq>()`; an open provider, one of `dyn Shape`, one of `Sq` | the one of `Sq` | the same |
  | `resolve::<dyn Shape>()`; an open provider, one of `Sq`, one of `dyn Shape` | the one of `dyn Shape` | the same |
  | `map::<String>(&Made)`; a mapper of `any`, one of `Made` | the one of `Made` | the same |
  | `command_all`; a type and an instance | instance, type | the same |
  | `command_all` on the root; a registered type and an added handler | type, added | the same |
  | the same on a child, with a handler added to each | child's, type, root's | the same |
  | `resolve::<Sq>()` on the root; a stored `Sq` and a provider | the provider | the same |
  | a Go client sends a struct with a nil slice | decoded as empty | the same, with `json::null_default` |
  | the body of an answer without a value | `{"payload":null}` | the same |
  | a client receives a `[]any` of registered types | typed elements | the same |

  `MakeCaller` and `ctx.call` (M17) agree too: passed and resolved arguments, a missing one, and the function's own error.
- **Over http.** A Go and a Rust client each called a Go and a Rust server. All four pairs agree on a result, a nil slice, a
  validation error, a command, a failure, a publish, a `ConcurrentBatch` with a `[]any` in it, and a `[]any` as the answer and as
  the message.
- **Authentication.** The same four pairs, with `login.pwd` behind `Basic` and `login.jwt` behind `Bearer`, its keys inline
  (HS256) and from a JWKS url (RS256). They agree on who is logged in, 401 and 403 for a principal that is missing, a wrong password,
  and tokens that are expired, forged, or for another audience or issuer. Only the principals differ: `Group` and `Id`, below.
- **Fixed: JWT claims that are missing.** With an `audience` or `issuer` configured, the port accepted a token **without** an
  `aud` or `iss`, and it never looked at `nbf`. `jsonwebtoken` compares only the claims a token has, and leaves `nbf` out, by default.
  `LoginModule::validate` now requires what it compares and checks `nbf`, as Go does. **Tokens that were accepted may now be
  refused.** M12's ported tests didn't show it, since Go's `security/jwt` has none.
- **Configuration.** The same json file and environment: the root, a path, flat keys, lists, validation, a login flow by its
  alias. Go's koanf also converts `"8080"` into a number and ignores the case of names. The Guide said that a path can hold array
  indices; that is true of `ValueProvider` only.
- **Logging.** The same events, from the same handlers, but for the differences now listed.
- **OpenAPI.** The two documents have the same operations for the same handlers. Their schemas were compared by reading one.
- **Differences.** Four rows added (jwt `sub`, jwt times and keys, `Authorization` headers, koanf's conversions), two completed (logging,
  OpenAPI).
- **Found in Go.** These look like bugs, and aren't ported:
  - a client can't decode an answer that is a plain string (`cannot unmarshal string into Go value of type api.Late`);
  - `InsertHandlers(i, ..)` panics when `i` is more than the number of handlers inserted, whatever the list's length;
  - `openapi.Feature` panics if a handler takes an unnamed type, such as `*[]any`, and documented every answer here as
    `NoResponse`;
  - a jwt whose `scp` is a list fails the login (`login failed`), since the module expects a string.
- **Not checked by running Go:** Swagger UI and its OAuth settings, and refetching a JWKS document.
- **Verification.** 3 new tests in `tests/jwt.rs`; the five CI commands pass.

### Possible next steps

Every task in [TASKS.md](TASKS.md) is done. What is left needs a decision from the project owner first (its "Decisions needed" section).
