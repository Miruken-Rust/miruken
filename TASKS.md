# Remaining work: autonomous tasks

Each task below is self-contained. You don't need any earlier conversation or task history: read this
file's **Ground rules** and then the task. A task should take 30 minutes or less. If a task turns out
bigger, finish a coherent part, leave the code building and passing, and note what remains in the
README log entry (see the definition of done).

Tasks list their dependencies. Do a task only when every task it depends on is done. Tick a task's box in
the index when it's finished.

---

## Ground rules (apply to every task)

**The project.** `miruken` is a Rust port of the Go library
[miruken-go](https://github.com/miruken-go/miruken). It provides callback-driven handlers, dependency
injection, filters, policies, async, lifestyles, effects, batching, validation, an `api` messaging layer
and JSON. Start with `README.md`, especially **Guide**, **Development → Conventions**, **Internals (for
contributors)** and the **Development log**. Internals covers how a callback flows through the code, the
macro's code generation, recipes for adding policies, filters, features and errors, testing patterns,
known gotchas, and a Go → Rust cheat sheet. Read it before your first task.

**Where the Go reference code is.** Each task names the Go files it ports. Read them in a local clone of
miruken-go if there is one (on the original machine, `/Users/richard/Documents/GygerGroup/projects/miruken/miruken`).
Otherwise read them on GitHub: `https://github.com/miruken-go/miruken/tree/main/<path>`.

**Repository layout.**
- `miruken/src/` is the library. `lib.rs` holds the crate docs and re-exports. The `api/` directory holds
  messaging and json.
- `miruken/tests/*.rs` holds integration tests, one file per feature area. They use `miruken::block_on`
  and may `unwrap`.
- `miruken-macros/src/lib.rs` is the `#[handler]` proc-macro.
- `README.md` is the user guide plus the development log. `TASKS.md` is this file.

**Key APIs you will use** (read the files for details):
- `#[handler] impl T { #[handles] fn ..; #[provides] fn ..; #[validates] fn ..; #[policy(P)] fn .. }`.
  See README → Guide → Handlers and policies. The role attributes also work on free functions
  (`#[handles] fn greet(..)` becomes a handler type `greet`). `&self` is optional on handles, provides and policy
  methods: leave it out when the method needs no handler state. Behaviour is the same either way.
- `Setup::new().handler::<T>().instance(t).raw(h).filter_spec(spec).install(feature).build()` returns a
  `Context`, which derefs to a `Composer`. See `miruken/src/setup.rs`. `Feature` is the trait for
  reusable setup bundles.
- `Composer`: `command`, `command_all`, `request::<R>`, `resolve::<T>`, `require::<T>`, `policy::<P>()`,
  `map`/`map_to`, `create`, `batch`, `batcher::<B>()`, `validate`; the `api` methods `post`, `send`,
  `publish`, `send_message`, `concurrent`, `sequential`, `send_routed`; and `stash()`. See
  `miruken/src/composer.rs` and `miruken/src/api/`.
- Extension traits are written with `async fn`: `Filter`, `Handler`, `Dependency`, `Resolver`,
  `Effect`, `Batcher`. Look at an existing implementation in `miruken/tests/` and copy its shape.
- Errors: `miruken::Error` (`miruken/src/error.rs`) is `#[non_exhaustive]` with specific variants. Add a
  variant for a new kind of library failure, and use `Error::failed(e)` to wrap a foreign error.

**Conventions (mandatory; README → Development → Conventions has the full text).**
- Format with `cargo fmt --all` (rustfmt default style, no `rustfmt.toml`).
- No `unwrap`/`expect` in library code: use `?`, `match`, `if let` or `let … else`. Tests may unwrap.
- No `unreachable!()` in the proc-macro: return a `syn::Error`.
- Every public type implements `Debug`. Builder types are `#[must_use]`. Public enums that may grow are
  `#[non_exhaustive]`.
- Prefer methods on the relevant type to free functions that take the composer first.
- A handler written for a task can be an `impl` method or a free function (`#[handles] fn f(..)` becomes
  the handler type `f`, registered with `.handler::<f>()`). A new short role attribute, like
  `#[validates]`, must be added to `METHOD_ATTRS`, to `role_attribute!` and to the re-export in
  `miruken/src/lib.rs`, so it works in both forms.
- Extension points are `async fn` traits. If you need trait objects, add a private object-safe `Dyn*`
  twin with a blanket impl, the way `miruken/src/filter.rs` does with `DynFilter`.
- Panics are only for programming errors, and each one is documented in a `# Panics` doc section.
- New optional dependencies go behind a cargo feature in `miruken/Cargo.toml`. Gate the module with
  `#[cfg(feature = "...")]`.

**Definition of done (every task).**
1. These commands all succeed (they are what CI runs):
   ```
   cargo fmt --all --check
   cargo clippy --workspace --all-features --all-targets -- -D warnings
   cargo test --workspace --all-features
   cargo test --workspace --no-default-features
   cargo doc --no-deps -p miruken
   ```
   The last one must report no warnings.
2. New behaviour has tests in `miruken/tests/` (or the new crate's `tests/`).
3. `README.md` is updated: the relevant **Guide** section, the **Status**, **Differences from
   miruken-go**, **Known limitations** and **Tests** tables if affected, and a new numbered entry at the end
   of **Development log**, numbered one past the highest `### N.` heading there. The entry records the
   request (the task ID and title), the decisions, the problems hit and the verification.
4. Tick the task in the index below.
5. Do not commit or push unless the person running you asks; leave the changes in the working tree.

---

## Index

| ID | Task | Depends on |
|---|---|---|
| [x] C1 | Run the core under tokio | — |
| [x] C2 | `Cascade::with_handler` | — |
| [x] C3 | Batch tags | — |
| [x] C4 | Batchers that are also handlers | — |
| [x] C5 | Handlers added to a child context | — |
| [x] C6 | Rooted scoped lifestyle: core | — |
| [x] C7 | Rooted scoped lifestyle: macro option and tests | C6 |
| [x] C8 | Decode untyped json arrays into `Vec<Instance>` | — |
| [x] V1 | Validation adapter for the `validator` crate | — |
| [x] V2 | Validation adapter for the `garde` crate | — |
| [x] L1 | `logs`: tracing filter and feature | — |
| [x] L2 | `logs`: tests | L1 |
| [x] G1 | `config`: provider trait, `Load<T>` dependency, feature | — |
| [x] G2 | `config`: port the Go provider tests | G1 |
| [x] G3 | `config`: adapter for the `config` crate (files, env, slices) | G1 |
| [x] S1 | `security`: `Subject` and principals | — |
| [x] S2 | `security`: `Authorizes` policy and `Composer::authorize` | S1 |
| [x] S3 | `security`: authorization filter and `Error::AccessDenied` | S2 |
| [x] S4 | `security::login`: callbacks, `Module` trait, flow configuration | S1 |
| [x] S5 | `security::login`: login `Context` (login/logout with rollback) | S4 |
| [x] S6 | `security::login`: port the Go login tests | S5 |
| [x] S7 | `security::password`: password login module | S5 |
| [x] S8 | `security::jwt`: JWT login module | S5 |
| [x] S9 | `security::jwt`: JWKS key set | S8 |
| [x] P1 | `api`: media types, `Content`, parts | — |
| [x] P2 | `api`: multipart writer | P1 |
| [x] P3 | `api`: multipart reader | P1 |
| [x] H1 | `miruken-http` crate skeleton | — |
| [x] H2 | HTTP server: `/process` and `/publish` (success path) | H1 |
| [x] H3 | HTTP server: error responses and status-code mapping | H2 |
| [x] H4 | HTTP client: route messages over http(s) | H1 |
| [x] H5 | HTTP end-to-end tests (port Go `poly_test`) | H3, H4 |
| [x] H6 | HTTP client policies (pipeline, basic auth) | H4 |
| [x] H7 | Request-scoped context for axum handlers | H2 |
| [x] H8 | HTTP authentication middleware (Basic, Bearer) | H7, S5, S7, S8 |
| [x] H9 | HTTP status codes for access denied (401/403) | H3, S3 |
| [x] O1 | OpenAPI: schema registry for message types | H2 |
| [x] O2 | OpenAPI: document `/process` and `/publish` | O1 |
| [x] O3 | OpenAPI: serve the document and Swagger UI | O2 |
| [x] J1 | Nested polymorphic json: `json::Any` and `Poly<T>` fields | — |
| [x] J2 | Nested polymorphic json: trait-object fields (`Poly<dyn Trait>`) | J1 |
| [x] I1 | Inference: index the registry's bindings by policy and key | — |
| [x] I2 | Inference: dispatch through resolved handler instances | I1 |
| [x] I3 | Inference: port Go's inference tests and `Setup::without_inference` | I2 |

---

## C — Core gaps

### C1. Run the core under tokio

- **Goal:** prove the runtime-agnostic core works under a real multi-threaded runtime, and remove the
  "Not tested under tokio" known limitation.
- **Background:** the core depends only on `futures` and uses `Send` futures. Tests use
  `miruken::block_on`. The `single` lifestyle uses an async mutex (`miruken/src/rt.rs`); batching uses a
  thread-local guard (`miruken/src/batch.rs`).
- **Read first:** `miruken/tests/async.rs`, `miruken/tests/batch.rs`, `miruken/src/rt.rs`.
- **Steps:**
  1. Add `[dev-dependencies] tokio = { version = "1", features = ["rt-multi-thread", "macros", "time"] }`
     to `miruken/Cargo.toml`.
  2. Create `miruken/tests/tokio.rs` with `#[tokio::test(flavor = "multi_thread", worker_threads = 4)]`
     tests:
     - an async `#[handles]` method that awaits `tokio::time::sleep`;
     - 32 `tokio::spawn`ed tasks resolving the same `#[handler(single)]` type, whose async constructor
       sleeps and counts its constructions. Assert exactly one construction and that all `Arc`s are
       `ptr_eq`. `Composer` is `Clone + Send`; clone it into each task.
     - a `ctx.batch(..)` that returns a `Deferred` which is awaited after the batch (copy a batcher from
       `tests/batch.rs`);
     - `ctx.concurrent([...])` with handlers that sleep different durations.
  3. Remove the tokio bullet from README → Known limitations.
- **Done when:** the definition of done holds, and the new tests pass reliably (run them 5 times).

### C2. `Cascade::with_handler`

- **Goal:** port Go's `Cascade.WithHandler`, which sends cascaded commands to a chosen composer instead of
  the one that handled the original callback.
- **Read first:** `miruken/src/effect.rs` (`Cascade`, `impl Effect for Cascade`) and
  `miruken/tests/effects.rs`. Go: `effect.go` (`Cascade.WithHandler`).
- **Steps:**
  1. Add `handler: Option<Composer>` to `Cascade` and a builder `pub fn with_handler(mut self, composer:
     Composer) -> Self`. Update its `Debug`.
  2. In `apply`, send through `self.handler.as_ref().unwrap_or(ctx.composer)` (no `unwrap()`:
     `Option::unwrap_or` is fine).
  3. Test: two separate `Setup` contexts. A handler in context A returns
     `Effects::none().effect(Cascade::new().command(X).with_handler(ctx_b.composer().clone()))`. Assert
     that only context B's handler received `X`.
  4. Remove `Cascade.WithHandler` from the "not ported" row in README → Differences.

### C3. Batch tags

- **Goal:** port Go's batch tags. `Batch(handler, configure, tags...)` batches only for batchers whose tag
  is listed.
- **Read first:** `miruken/src/batch.rs` and `miruken/tests/batch.rs`. Go: `batch.go`
  (`newBatch(tags...)`, `ShouldBatch`, `GetBatch`).
- **Design:**
  - `Composer::batch_tagged<F, Fut, R>(&self, tags: impl IntoIterator<Item = &'static str>, configure:
    F)` behaves like `batch`, but stores the tags in `BatchState`. Implement `batch` by calling
    `batch_tagged` with no tags.
  - `Composer::batcher_tagged::<B>(&self, tag: &str) -> Option<Arc<B>>` returns `None` when the batch has
    tags and `tag` isn't one of them; otherwise it behaves like `batcher::<B>()`. An untagged batch accepts
    every tag.
- **Tests:**
  - an untagged batch accepts any tag;
  - a batch tagged `["email"]` gives a batcher for `"email"` but not for `"sms"`, so the `"sms"` request
    is handled immediately;
  - completion still runs for the tagged batcher.
- **README:** remove "Batch tags" from Differences, and document the methods in Guide → Batching.

### C4. Batchers that are also handlers

- **Goal:** in Go, callbacks sent through a batching composer are first offered to batchers that are
  themselves handlers (`batchHandler.Handle` → `batch.Handle`). Port this.
- **Read first:**
  - `miruken/src/batch.rs` (`BatchState`, `Entry`);
  - `miruken/src/composer.rs` (`Composer::handle`, field `batch`);
  - `miruken/src/binding.rs` (`HandlerDescriptor::dispatch`, which is `pub(crate)`, and `Source`);
  - `miruken/src/setup.rs` (how the registry dispatches `Source::Instance`).
- **Steps:**
  1. Add `descriptor: Option<HandlerDescriptor>` to the batch `Entry`. Add
     `pub fn batch_handler<B: Batcher + Describe + Default>(&self) -> Option<Arc<B>>` on `Composer`. It
     works like `batcher`, but stores `B::describe()`.
  2. In `Composer::handle`: when `self.batch` is active, not completed, and the callback policy is
     **not** `Provides`, first dispatch the callback to every entry that has a descriptor, using
     `Source::Instance(Instance::of(arc))`. If that result is handled and `!greedy`, return it. Otherwise
     continue with the normal path.
  3. Avoid holding the batch mutex across `.await`: clone the entries you need first. You may need to
     store `Arc<HandlerDescriptor>`.
  4. Test: an `#[handler] impl EmailBatcher { #[handles] fn send(&self, m: &SendEmail) -> Sent { .. } }`
     that also implements `Batcher`. Inside a batch, `batch.request::<Sent>(&SendEmail(..))` is answered
     by the batcher after calling `batch.batch_handler::<EmailBatcher>()` once. Outside a batch, the
     normal handler answers.
- **README:** remove "Batchers as handlers" from Differences, and update Guide → Batching.

### C5. Handlers added to a child context

- **Goal:** Go's `context.AddHandlers`, which adds handler instances to one context and is visible to it
  and its descendants. Rust child contexts can only `store` values today.
- **Read first:**
  - `miruken/src/context.rs` (`Scope`, `Context::child`, `store`, `provide_stored`);
  - `miruken/src/composer.rs` (`Composer::handle`);
  - `miruken/src/binding.rs` (`HandlerDescriptor::dispatch`, `Source::Instance`).
- **Steps:**
  1. Add `handlers: Mutex<Vec<(Arc<HandlerDescriptor>, Instance)>>` to `Scope`.
  2. Add `pub fn add_handler<T: Describe>(&self, handler: T)` and
     `add_shared_handler<T: Describe>(&self, Arc<T>)` on `Context`.
  3. In `Composer::handle`, after the stash and stored-value lookup and before the registry, dispatch to
     the scope chain's handlers, nearest scope first. Use `Source::Instance`, and the registry's global
     filters if they're reachable; otherwise pass an empty filter slice and note it. Respect
     `greedy`/stop like `Registry::handle` in `setup.rs`. Don't hold a mutex across `.await`.
  4. `Scope::end` clears the handlers too.
  5. Tests:
     - a handler added to a child context handles a command there and in a grandchild, but not in the
       root or a sibling;
     - a provider added to a child context supplies a dependency there;
     - after `end()` it is gone.
- **README:** update the "Rooted scopes; adding handlers to a child context" row in Differences (only the
  rooted part remains), and Guide → Lifestyles and contexts.

### C6. Rooted scoped lifestyle: core

- **Goal:** Go's `context.Rooted`: a scoped instance that is cached in the **root** context, so every
  child shares the root's one instance, but it's still released when the root ends.
- **Read first:**
  - `miruken/src/binding.rs` (`Lifestyle`, `Binding::scoped`, the invoke path that picks
    `composer.scope().cell(..)`);
  - `miruken/src/context.rs` (`Scope::cell`, `parent`).
  - Go: `context/lifestyle.go` (`Rooted`, `rooted`, `getContext`).
- **Steps:**
  1. Add `Lifestyle::Rooted`. The enum is `#[non_exhaustive]`.
  2. Add `Binding::rooted(self) -> Self`.
  3. Add `Scope::root(self: &Arc<Self>) -> Arc<Scope>`, which walks `parent` to the top.
  4. In invoke, a `Rooted` binding uses the root scope's cell. Apply the same rule that stops a `single`
     capturing a scoped instance (`Error::Captive`), since a rooted instance is still scoped.
  5. Test without the macro: implement `miruken::Describe` by hand for a test type. Its `describe()`
     returns `HandlerDescriptor::new::<Self>().binding(Binding::new(PolicyRef::of::<Provides>(),
     Key::of::<Thing>(), "thing", |_inv| Box::pin(async { Ok(Outcome::Value(Instance::new(Thing::new())))
     })).rooted())`. Register it with `Setup::handler::<T>()`. Then assert that two child contexts
     resolve the same `Arc<Thing>`. The macro option comes in C7.
- **README:** add the lifestyle to Guide → Lifestyles and contexts.

### C7. Rooted scoped lifestyle: macro option and tests

- **Depends on:** C6.
- **Goal:** `#[handler(rooted)]`, `#[provides(rooted)]` and `#[constructor(rooted)]`.
- **Read first:** `miruken-macros/src/lib.rs`: `HandlerOpts`, `BindingOpts`, `lifestyle(..)`,
  `LIFESTYLE_CONFLICT`, and how `scoped` is parsed.
- **Steps:**
  1. Add a `rooted` option wherever `scoped` is accepted. `single`, `scoped` and `rooted` are mutually
     exclusive and should get the same conflict error.
  2. Emit `.rooted()`.
  3. Tests in `miruken/tests/scoped.rs`:
     - a rooted instance resolved from two different children is the same `Arc`, and the same as the
       root's;
     - a rooted instance is released when the root ends;
     - a `single` depending on a rooted instance fails with `Error::Captive`.
  4. Remove "Rooted scopes" from README → Differences.

### C8. Decode untyped json arrays into `Vec<Instance>`

- **Goal:** Go decodes `[{"@type": ..}, ..]` into `[]any` with typed elements. Rust currently returns a
  `serde_json::Value` for an untyped array.
- **Read first:** `miruken/src/api/json.rs` (`Json::from_slice_any`, `Codec::decode_poly`) and
  `miruken/tests/json.rs` (`from_json_late`).
- **Steps:**
  1. Add `Json::from_slice_many_any(&self, bytes: &[u8]) -> Result<Vec<Instance>, Error>`. It accepts a
     plain array or a `{"@type": .., "@values": [..]}` wrapper, and decodes each element with
     `decode_poly`. A non-array input is `Error::Json(JsonError::Malformed(..))`.
  2. Test with `[{"@type":"test.TeamData",..}, "text", 5]`: the elements are `TeamData`, then
     `serde_json::Value`, then `Value`.
  3. Update the "decoding `[]any` into typed elements" row in README → Differences.

---

## V — Validation adapters

### V1. Validation adapter for the `validator` crate

- **Goal:** let types that `#[derive(validator::Validate)]` be validated by miruken's validation (Go
  wraps `govalidator`). Rust can't detect a trait at runtime, so the adapter is registered per type.
- **Read first:**
  - `miruken/src/validates.rs` (`Validates` policy, `Validation`, `Outcome::add_error`, the filter);
  - `miruken/src/composer.rs` (the `Handler` trait);
  - `miruken/tests/handles.rs` (`RawFooHandler`, a hand-written `Handler`).
  - Go: `validates/go/validator.go`.
- **Steps:**
  1. Add feature `validator = ["dep:validator"]` with `validator = { version = "0.21", optional = true,
     features = ["derive"] }`. Create `miruken/src/validates/validator.rs`, or a submodule gated by the
     feature, declared from `validates.rs` (the crate uses the non-`mod.rs` layout).
  2. Add `pub struct ValidatorAdapter<T>(PhantomData<fn() -> T>)` and implement `Handler` for it. When
     `cb.policy().is::<Validates>()` and `cb.input::<T>()` is `Some`, call `validator::Validate::validate`.
     For each field error, call `validation.add_error(field, message)`. The `Validation` is the callback's
     attachment: `cb.attachment::<Validation>()`. Use the error's `message`, falling back to its `code`.
     Map nested struct and list errors to `field.sub` and `field[i]` paths. Return
     `HandleResult::Handled`.
  3. Add `validates::validator::register::<T>() -> impl Feature`, or `Setup::validator::<T>()` if that
     reads better. It calls `setup.raw(ValidatorAdapter::<T>::new())`.
  4. Tests:
     - a struct with `#[validate(length(min = 1))] name` and a nested struct;
     - `ctx.validate(&value)` reports `name` and `inner.field` errors;
     - with `validates::filter()` installed, a command carrying invalid data is rejected with
       `Error::Validation`.
- **README:** update the "govalidator / play-validator adapters" row in Differences and Guide →
  Validation.

### V2. Validation adapter for the `garde` crate

- Same as V1, but for `garde = "0.23"` (feature `garde`), with `garde::Validate::validate()` and its
  `Report` (`report.iter()` yields `(path, error)`).
- Put it in `validates/garde.rs` and the tests in `miruken/tests/validates_garde.rs`, gated with
  `#![cfg(feature = "garde")]`.
- **Read first:** V1's result, if done; otherwise follow V1's steps.

---

## L — Logging (Go `logs` package)

### L1. `logs`: tracing filter and feature

- **Goal:** port `logs`. In Go it is a global filter that logs "handling", "completed" (with duration)
  and "failed" (with error) around each `handles` callback, plus a factory for loggers named after the
  owner type. Rust idiom is `tracing`: a **span** per handled callback replaces named loggers, so a
  handler's own `tracing::info!` calls nest inside the span.
- **Read first:**
  - `miruken/src/filter.rs` (`Filter`, `HandleContext`, `Next`, `FilterSpec::instance`);
  - `miruken/src/validates.rs` (`Required`, a filter shipped as a `Feature`-style helper);
  - `miruken/src/setup.rs` (`Feature`, `filter_spec`).
  - Go: `logs/filter.go`, `logs/feature.go`.
- **Steps:**
  1. Add feature `logs = ["dep:tracing"]` with `tracing = { version = "0.1", optional = true }`. Create
     `miruken/src/logs.rs` (`pub mod logs` in `lib.rs`, gated).
  2. `pub struct Emit { level: tracing::Level }` implements `Filter` and applies only when
     `ctx.callback.policy().is::<Handles>()`; otherwise it just pipes.
     - Create a span with `tracing::span!` at the configured level, named `"miruken.handle"`, with fields
       `handler = ctx.handler` and `callback = %ctx.callback.key()`.
     - Use `tracing::Instrument` to run `next.pipe()` inside the span.
     - Emit `debug!("handling")` before, then `info!(duration_us, "completed")` on `Ok` or
       `error!(error = %e, duration_us, "failed")` on `Err`.
     - Order: before validation (`validates::FILTER_ORDER` is 1000), e.g. `500`.
  3. `pub struct Feature { level }` with `Feature::new()` (level `INFO`) and `.level(..)`. Its `install`
     adds `filter_spec(FilterSpec::instance(Emit { .. }))`.
- **Done when:** it builds and lints. Tests are L2, but add one smoke test here so the code runs.

### L2. `logs`: tests

- **Depends on:** L1.
- **Goal:** verify the events and spans, porting the intent of Go's `logs/test/log_test.go`.
- **Steps:**
  1. Add `tracing-subscriber = { version = "0.3", features = ["registry"] }` and `tracing = "0.1"` as
     dev-dependencies.
  2. In `miruken/tests/logs.rs` (`#![cfg(feature = "logs")]`), write a small `tracing_subscriber::Layer`
     that records `(span name, event message, fields)` into an `Arc<Mutex<Vec<..>>>`. Install it with
     `tracing::subscriber::with_default` around `block_on(..)`.
  3. Tests:
     - a successful command records "handling" and "completed", nested under a `miruken.handle` span
       whose `handler` field is the handler type;
     - a failing handler records "failed" with the error;
     - a handler that calls `tracing::info!("inside")` records it inside the span;
     - `provides` callbacks produce no span.
- **README:** add a Guide section "Logging (`logs` feature)", and update the Status row "Outer packages".

---

## G — Configuration (Go `config` package)

### G1. `config`: provider trait, `Load<T>` dependency, feature

- **Goal:** port `config`. In Go, handlers ask for configuration structs as dependencies, optionally at a
  path (`_ *struct{config.Load `path:"Server"`}`). A `Provider` unmarshals them, the factory caches per
  (type, path), and the struct may have a `Validate()` method.
- **Read first:**
  - `miruken/src/dependency.rs` (the `Dependency` trait, `DepSpec::metadata`, `Lazy` as an example
    dependency type);
  - `miruken/src/setup.rs` (`Feature`);
  - `miruken/src/api/json.rs` (`JsonTypes`, an instance-registered handler that provides a shared
    registry).
  - Go: `config/factory.go`, `config/feature.go`.
- **Design:**
  - Feature `config = ["json"]`. It reuses `serde_json`.
  - Module `miruken/src/config.rs`.
  - `pub trait Provider: Send + Sync + 'static { fn get(&self, path: Option<&str>, flat: bool) ->
    Result<serde_json::Value, Error>; }`.
    - `path` uses `.` separators.
    - `flat` means the keys under `path` are themselves dotted (Go's koanf `FlatPaths`).
  - `pub struct ValueProvider(serde_json::Value)` implements it by walking the path.
  - `pub trait Settings: DeserializeOwned + Send + Sync + 'static { fn validate(&self) -> Result<(),
    String> { Ok(()) } }`.
  - `pub struct Load<T>(Arc<T>)` implements `Deref<Target = T>`, and `Dependency` for `T: Settings`.
    - Read the path from `#[meta(config::Path("server"))]`, i.e. `spec.metadata::<Path>()`.
    - Resolve the `Arc<ConfigFactory>` through the composer.
    - Load, deserialize and validate. A validation failure is a new `Error::Config(String)`; add it to
      `error.rs` behind the feature. Then cache it.
  - `ConfigFactory { provider: Box<dyn Provider>, cache: Mutex<HashMap<(TypeId, Option<String>, bool),
    Instance>> }` is registered as an instance with a `#[provides]` of itself, like `JsonTypes`.
  - `pub struct Feature` with `Feature::new(provider)` installs it.
- **Done when:** it builds, and one smoke test loads a struct from a `ValueProvider`.

### G2. `config`: port the Go provider tests

- **Depends on:** G1.
- **Read first:** Go `config/koanf/test/provider_test.go`, and G1's `miruken/src/config.rs`.
- **Steps:** in `miruken/tests/config.rs`, port the scenarios that don't depend on koanf:
  - **Load:** resolve, constructor dependency, method dependency, and validation failure
    (`Error::Config`);
  - **Partial:** path and flat;
  - caching (the same `Arc` twice);
  - an unknown path gives `Error::Unresolved` or `Error::Config`. Decide which, and document it.

  Use `ValueProvider(serde_json::json!({...}))`.
- **README:** add a Guide section "Configuration (`config` feature)" and update Status.

### G3. `config`: adapter for the `config` crate

- **Depends on:** G1.
- **Goal:** a ready provider over [config-rs](https://docs.rs/config) (files, environment), the analogue
  of Go's `config/koanf`.
- **Steps:**
  1. Add feature `config-rs = ["config", "dep:config_rs"]` with
     `config_rs = { package = "config", version = "0.15", optional = true }`.
  2. Add `pub struct ConfigRsProvider(config_rs::Config)` implementing `Provider`. Convert with
     `config.get::<serde_json::Value>(path)`, or `try_deserialize` for the root.
  3. Port Go's `ConvertSlices` as `pub fn convert_slices(value: &mut serde_json::Value)`. It turns objects
     whose keys are all integers into arrays, recursively and with sparse indices filled with `null`, and
     applies to values coming from environment variables. Unit-test it with Go's cases: Nothing, Simple,
     Sparse, Nested (`config/koanf/test/provider_test.go` → `Slices`).
  4. Test an environment source: `APP__SERVER__PORT=8080` with separator `__` loads `Server { port }`.
     Use `config_rs::Environment::with_prefix("APP").separator("__")`, and set the variables with
     `std::env::set_var` inside an `unsafe` block if your toolchain requires it. Prefer
     `Environment::source(Some(map))` to avoid touching the real environment.

---

## S — Security (Go `security` packages)

### S1. `security`: `Subject` and principals

- **Goal:** port `security/subject.go`, `security/principal/{standard.go,helper.go}` and
  `security/test/subject_test.go`.
- **Design:**
  - Feature `security`, no extra dependencies. Module `miruken/src/security.rs`.
  - `pub trait Principal: Send + Sync + fmt::Debug + 'static { fn name(&self) -> &str; }`.
  - Standard principals as newtypes: `Id(String)`, `User`, `Email`, `Role`, `Group`, `Entitlement`. Each
    has `new(..)` and equality by type and name.
  - `Subject`:
    - stores principals as `Vec<Arc<dyn Principal>>` and credentials as `Vec<Instance>`;
    - methods `authenticated()`, `principals()`, `credentials()`, `add_principals`,
      `remove_principals` and the credential equivalents;
    - `Subject::system()` is an immutable system subject.
    - Interior mutability: `Mutex` inside, `&self` methods, because subjects are shared as
      `Arc<Subject>`.
  - Helpers on `Subject`: `has_all(&[&dyn Principal])`, `has_any(..)`, `first::<P>() -> Option<Arc<P>>`
    (this needs `Any`; add `as_any`), and `find::<P>() -> Vec<..>`. Implement principal equality as same
    concrete type plus equal name.
- **Tests:** port `security/test/subject_test.go` into `miruken/tests/security.rs`
  (`#![cfg(feature = "security")]`).

### S2. `security`: `Authorizes` policy and `Composer::authorize`

- **Depends on:** S1.
- **Goal:** port `security/authorizes/it.go`. Authorization is a contravariant policy. Handlers answer
  "may the subject perform this action?" with a `bool`. `Access` returns that answer, or
  `!require_policy` when no handler answers.
- **Read first:**
  - `miruken/src/policy.rs` (defining a `Policy`, `PolicyCall`);
  - `miruken/src/validates.rs` (a policy plus `Composer` methods plus a callback attachment);
  - README → Guide → Custom policies.
- **Design:**
  - `pub struct Authorizes;` with `Contravariant` variance.
  - Handlers are written `#[policy(Authorizes)] fn can_x(&self, action: &DoX, subject: Arc<Subject>) ->
    bool`.
  - `Composer::authorize<A: Any + Send + Sync>(&self, action: &A) -> Result<bool, Error>` sends the
    callback with `PolicyCall::request::<bool>`. A `NotHandled` result maps to `!require_policy`.
  - `Composer::authorize_with(&self, action, options: AuthorizeOptions { require_policy: bool })`.
  - The subject is resolved through the composer as `Arc<Subject>`, which callers typically `store` in a
    request context.
- **Tests:**
  - granted;
  - denied;
  - no policy, with `require_policy` false and with it true.

### S3. `security`: authorization filter and `Error::AccessDenied`

- **Depends on:** S2.
- **Goal:** port `security/authorizes/filter.go` and the relevant parts of
  `security/authorizes/test/authorizes_test.go`.
- **Design:**
  - `Error::AccessDenied { action: String }`, behind the feature, in `miruken/src/error.rs`.
  - `pub struct Required { principals: Vec<Arc<dyn Principal>> }` implements `Filter`. Its order comes
    before validation, e.g. `750`.
    - The system subject (`Subject::system()`) skips every check.
    - The subject must have every principal listed on the filter (`Required::principals([Role::new(..)])`).
    - Then call `composer.authorize(input)`. Access is denied unless it returns `true`.
    - The input is erased (`ctx.callback.input_any()`), so you need an erased variant of `authorize`
      taking `(Key, &dyn Any)`. Use `Callback::with_input_any`, as `validates.rs` does.
  - `security::filter()` returns a `FilterSpec` for global use.
- **Tests:**
  - a command is denied without a policy grant;
  - it is allowed with one;
  - the role requirement fails or passes depending on the subject's roles;
  - the system subject is always allowed.

### S4. `security::login`: callbacks, `Module` trait, flow configuration

- **Depends on:** S1.
- **Goal:** port `security/login/{module.go,config.go,callback/*.go}`.
- **Design:**
  - The `Module` trait is `async fn`:
    ```rust
    pub trait Module: Send + Sync + 'static {
        fn login(&self, subject: &Subject, composer: &Composer)
            -> impl Future<Output = Result<(), Error>> + Send;
        fn logout(&self, subject: &Subject, composer: &Composer)
            -> impl Future<Output = Result<(), Error>> + Send;
    }
    ```
    Add a private `DynModule` twin with a blanket impl; copy `DynFilter` in `miruken/src/filter.rs`.
  - `ModuleEntry { module: String, options: serde_json::Map<String, Value> }` and `Flow(Vec<ModuleEntry>)`,
    both `Deserialize`. Port Go's `validate()` checks, using a new error variant or `Error::Invalid`; S4
    may add `Error::Login(String)` behind the feature.
  - Callbacks are plain types a module sends to ask for input:
    `NameCallback { prompt, default, name: Mutex<Option<String>> }` and `PasswordCallback`. They are
    handled by `#[handles]` methods that fill them in, the way Go's `NameHandler`/`PasswordHandler` do.
    Port those handlers as `NameHandler(String)` and `PasswordHandler(Vec<u8>)` handler types.
- **Tests:** flow validation, and a module prompting for a name through the composer.

### S5. `security::login`: login `Context`

- **Depends on:** S4.
- **Goal:** port `security/login/context.go`. Login runs each module in order. If one fails, it calls
  `logout` on the modules that already succeeded, in reverse order, and returns the error. Logout runs
  every module.
- **Design:**
  - `login::Context::new(flow: Flow)` validates the flow; an invalid flow is an error (no panic).
  - `async fn login(&self, composer) -> Result<Arc<Subject>, Error>` caches the subject.
  - `async fn logout(&self, composer) -> Result<Arc<Subject>, Error>` fails if nobody is logged in.
  - Modules are created per entry by **name** (Go: `creates.Key[Module](h, "login.pwd")`). Today
    `PolicyCall::resolve::<T>()` only looks up by type, and `#[creates]` has no `key` option. Two parts
    are needed:
    - Declaration: a factory method `#[policy(Creates, key = "login.pwd")] fn create(&self, ..) ->
      Arc<dyn DynModule>`. The `key` option already exists on `#[policy]` and makes the binding key
      `Key::name("login.pwd")`.
    - Lookup: add `PolicyCall::resolve_key::<T>(&self, key: Key)` in `miruken/src/composer.rs`, mirroring
      `resolve_many` but with the given key, and use it from the login context.

    Pass the entry's `options` to the factory through a callback attachment (`Callback::attach`), read as
    a `&ModuleOptions` parameter.
  - Go's flow-by-alias (`login.New("flowName")`, loading `Flow` from configuration) is optional here. If
    the `config` feature (G1) exists, add `Context::from_config(alias)`; otherwise note it in the log
    entry.
- **Tests:** two fake modules where the second fails. The first module's logout runs, and the error is
  returned.

### S6. `security::login`: port the Go login tests

- **Depends on:** S5.
- **Read first:** Go `security/login/test/login_test.go` (335 lines). Port its scenarios to
  `miruken/tests/login.rs`, adapting module creation to S5's design.

### S7. `security::password`: password login module

- **Depends on:** S5.
- **Goal:** port `security/password/login.go`.
- **Design:**
  - `pub trait Verifier: Send + Sync { fn verify(&self, username: &str, password: &[u8]) -> bool; }`.
  - `Credentials(HashMap<String, Vec<u8>>)` implements it. Use a constant-time comparison if it's easy
    (a manual XOR fold); otherwise document that it isn't.
  - `LoginModule` gets its verifiers as dependencies (`Vec<Arc<dyn Verifier>>`), prompts through
    `NameCallback`/`PasswordCallback`, verifies, and adds a `User` principal. Logout removes it.
  - Port the Go errors as variants or messages: missing username, missing password, invalid
    credentials.
- **Tests:** port `security/password/test/login_test.go`.

### S8. `security::jwt`: JWT login module

- **Depends on:** S5.
- **Goal:** port `security/jwt/login.go`.
- **Design:**
  - Feature `jwt = ["security", "dep:jsonwebtoken"]` with `jsonwebtoken = "12"`. Check its docs for the
    `decode` and `Validation` API of that version.
  - `pub trait KeySet: Send + Sync { async fn key(&self, kid: Option<&str>) -> Result<DecodingKey,
    Error>; }`, using an RPITIT signature like the other traits.
  - `LoginModule` reads a bearer token from the subject's credentials (a `Token(String)` credential),
    validates it (audience and issuer from options), and adds principals: `sub` → `Id`, `scope` →
    `Scope`, and known claims such as roles and groups. Copy Go's `addKnownPrincipals`.
- **Tests:** sign a token with an HMAC secret (`EncodingKey::from_secret`), log in, and check the
  principals. Also test an expired token and a wrong audience.

### S9. `security::jwt`: JWKS key set

- **Depends on:** S8.
- **Goal:** port `security/jwt/jwks/keyset.go`: fetch a JWKS document from a URL, cache it, and pick the
  key by `kid`.
- **Design:**
  - Use `reqwest = { version = "0.13", features = ["json"] }` behind feature `jwks`.
  - Use `jsonwebtoken::jwk::JwkSet` and `DecodingKey::from_jwk`.
  - Cache per URL with an expiry.
- **Tests:** serve a JWKS document from a local `tokio`/`axum` test server on `127.0.0.1:0`, or with a
  `tokio::net::TcpListener` and a hand-written HTTP response. Resolve a key by `kid`, and check that an
  unknown `kid` is an error.

---

## P — Content: media types, parts, multipart (Go `api/{mime,parts,multipart}.go`)

### P1. `api`: media types, `Content`, parts

- **Goal:** port `api/mime.go` and `api/parts.go`.
- **Design:**
  - Use `mime = "0.3"` behind feature `content`.
  - `pub trait Content: Send + Sync { fn media_type(&self) -> &str; fn metadata(&self) ->
    &HashMap<String, serde_json::Value>; fn body(&self) -> &Instance; }`.
  - `Part`: `Content` plus `filename()`.
  - `PartContainer`: `Content` plus `parts()` (`HashMap<String, Vec<Part>>`) and `main_part()`.
  - Builders `PartBuilder`, `ReadPartsBuilder` and `WritePartsBuilder` as in Go, `#[must_use]`.
  - `parse_media_type(&str) -> Result<mime::Mime, Error>` and `format_media_type`.
- **Tests:** build parts and a container, and parse and format media types with parameters.

### P2. `api`: multipart writer

- **Depends on:** P1.
- **Goal:** port `MultipartMapper.Write`/`WriteParts` from `api/multipart.go`: encode a `PartContainer`
  as `multipart/form-data` or `multipart/mixed`.
- **Design:** `pub fn write_multipart(container: &impl PartContainer, json: &Json<'_>) ->
  Result<(String /*content-type with boundary*/, Vec<u8>), Error>`.
  - Each part's body is encoded by its media type: `application/json` through `api::json`, and
    `Vec<u8>`/`String` bodies raw.
  - Generate the boundary randomly from the system time and a counter. Don't add a `rand` dependency.
- **Tests:** round-trip with P3 if it's done; otherwise assert the output structure (boundaries, headers,
  bodies).

### P3. `api`: multipart reader

- **Depends on:** P1.
- **Goal:** port `MultipartMapper.Read`: decode a multipart body into a `PartContainer`, choosing the
  main part via the `start` parameter or the first part.
- **Design:** use `multer = "3"` (async). Feed it a `futures::stream::once(async { Ok::<_,
  Infallible>(bytes) })`. Decode JSON parts polymorphically with `Json::from_slice_any`.
- **Tests:** parse the output of P2, or a handwritten multipart body, with a JSON main part and a file
  part.

---

## H — HTTP (new crate `miruken-http`; Go `api/http`)

The HTTP layer lives in its own workspace crate, so `miruken` itself stays runtime-agnostic. It uses
axum 0.8 (server), reqwest 0.13 (client) and tokio 1.

### H1. `miruken-http` crate skeleton

- **Steps:**
  1. Create the `miruken-http/` workspace member (add it to the root `Cargo.toml` `members`) with the
     dependencies: `miruken` (path, features `json`), `axum = "0.8"`, `tokio = { version = "1", features
     = ["rt-multi-thread", "macros", "net"] }`, `reqwest = { version = "0.13", features = ["json"] }`,
     `serde_json`, `futures`, `tracing` (optional).
  2. In `src/lib.rs`, add crate docs and the same `#![warn(...)]` lints as `miruken/src/lib.rs`. Add empty
     modules `server` and `client` and a `pub struct Feature` implementing `miruken::Feature` that
     installs `miruken::api::json::Feature`.
  3. Add a smoke test that builds a context with the feature.
- **README:** add the crate to Layout, and a Status row "`api/http` (`miruken-http` crate)" = In progress.

### H2. HTTP server: `/process` and `/publish` (success path)

- **Depends on:** H1.
- **Goal:** port the success path of `api/http/httpsrv/poly.go` (`PolyHandler`). `POST /process` sends
  the message (request/response); `POST /publish` publishes it.
  - The body is the polymorphic envelope `{"payload": {"@type": .., ..}}`.
  - The response is `{"payload": <result with type info>}`, or `{}` with no payload for a unit result.
  - Note: Go's code sets `publish = false` for `/publish`, which looks like a bug; implement publish
    properly and note it in the log entry.
- **Read first:**
  - `miruken/src/api/json.rs` (`Json::decode_message`, `encode_message`, `to_vec_any`);
  - `miruken/src/api.rs` (`Composer::send_message`, `publish_message`, `Message`).
- **Design:**
  - `pub fn router(ctx: miruken::Context) -> axum::Router` with the two `POST` routes and the context as
    state.
  - Check `Content-Type`: a missing one is 400; anything other than `application/json` is 415.
  - Decode with `Json::new(&ctx).decode_message(&body)` and dispatch with
    `ctx.send_message`/`publish_message`. Encode the result as a `Message`, or as `{}` when the response
    is `()`.
- **Tests:** use `tower::ServiceExt::oneshot` (dev-dep `tower = { version = "0.5", features =
  ["util"] }`) against `router(ctx)`. Register a message type with `json::Feature::register` and a
  handler; post a request and check the JSON response.

### H3. HTTP server: error responses and status-code mapping

- **Depends on:** H2.
- **Goal:** port `api/http/httpsrv/error.go` and `PolyHandler.encodeError`. Failures are returned as
  `{"payload": <error surrogate>}` with a status code.
- **Design:**
  - The status code comes from a mapping that applications can override. Use the `Maps` policy with
    format `"http:status-code"`. A default `StatusCodeMapper` handler maps:
    - `Error::NotHandled` → 404;
    - `Error::Json(UnknownTypeId)` → 400;
    - `Error::Validation` → 422;
    - malformed json → 400;
    - anything else → 500.

    Errors aren't distinct Rust types, so map on the `Error` value itself: a `#[maps(key =
    "http:status-code")] fn status(&self, e: &Error) -> u16`. Send it with `ctx.map_to::<u16>(&err,
    "http:status-code")`.
  - The error body uses the same surrogates `api/json` already writes: `json.Error {"Message"}` and
    `json.Outcome` for validation. Reuse `Codec::encode_error` by making a `pub(crate)` or `pub` helper on
    `Json`, e.g. `Json::encode_error_message(&Error)`.
  - A panic in a handler is 500. `ctx.send` already turns panics into errors.
- **Tests:** unknown message (404), unknown type id (400), validation failure (422 with the outcome
  surrogate in the body), malformed json (400).

### H4. HTTP client: route messages over http(s)

- **Depends on:** H1.
- **Goal:** port `api/http/router.go`: a handler for `api::Routed` messages with scheme `http`/`https`.
  It POSTs the message to `<route>/process`, or `<route>/publish` when the callback is greedy
  (`HandleContext::greedy`, available to handlers through a filter; see below), and decodes the response.
- **Read first:**
  - `miruken/src/api/route.rs` (`Routed`, `Routes` filter, `PassThroughRouter`, which is the model to
    copy);
  - `miruken/src/api/json.rs`.
- **Design:**
  - `#[handler] impl HttpRouter { #[handles] #[filter(instance = Routes::schemes(["http", "https"]))]
    async fn route(&self, routed: &Routed, composer: Composer) -> Result<Instance, Error> }`.
  - Inside a batch, the `Routes` filter already groups messages into a `ConcurrentBatch` per route, so the
    router only sends single messages.
  - Body: `Json::encode_message(&routed.message)`. Response handling:
    - 2xx: decode the `{"payload"}` envelope (`decode_message`). An empty payload is `Instance::new(())`.
    - Non-2xx: decode the payload as an error (`json.Error`/`json.Outcome`) and return it as
      `Error::Failed(RemoteError)` or `Error::Validation`.
  - Configurable options (`process_path`, `publish_path`, timeout) go in a `#[derive(Default)] pub struct
    HttpOptions` stored in the context with `Context::store`, and resolved as `Option<Arc<HttpOptions>>`.
  - Publish vs process: the handler can't see `greedy`. Either add a parameter-less dependency that
    exposes it (e.g. extend `Invocation`), or decide by the `Published` wrapper the batch router already
    uses. Document the choice.
- **Tests:** a local axum server, built with H2's `router` if done or a minimal stub, on
  `127.0.0.1:0`. Route a request through `ctx.send_routed(&Routed::new(msg, format!("http://{addr}")))`.

### H5. HTTP end-to-end tests

- **Depends on:** H3, H4.
- **Read first:** Go `api/http/httpsrv/test/poly_test.go` (the `Route` cases).
- **Steps:** in `miruken-http/tests/poly.rs`, start a server context on an ephemeral port and a client
  context with `HttpRouter`, and port:
  - Send;
  - Publish;
  - ConcurrentSingle and ConcurrentBatchSingle, using `ctx.batch`;
  - ConcurrentSingleError and ConcurrentBatchSingleError;
  - ConcurrentMixed;
  - ValidationError (422 → `Error::Validation` on the client);
  - UnknownFormat (415).

### H6. HTTP client policies

- **Depends on:** H4.
- **Goal:** port `http.Policy`, `http.Pipeline`, `http.Client` and `http.BasicAuth`: middleware around
  outgoing requests.
- **Design:**
  - `pub trait HttpPolicy: Send + Sync { async fn apply(&self, req: reqwest::Request, next: PolicyNext<'_>)
    -> Result<reqwest::Response, Error>; }`, as an RPITIT. `PolicyNext` runs the rest of the chain and
    finally the client.
  - Policies are given in `HttpOptions.pipeline: Vec<Arc<dyn DynHttpPolicy>>`.
  - Built-ins:
    - `BasicAuth { username, password }` sets the `Authorization` header;
    - `WithClient(reqwest::Client)` replaces the default client.
- **Tests:** a policy that adds a header the test server echoes, and basic auth reaching the server.

### H7. Request-scoped context for axum handlers

- **Depends on:** H2.
- **Goal:** the Rust equivalent of Go's `httpsrv.H[..]`/`M[..]`, which resolves HTTP handlers and
  middleware through miruken with dependency injection per request. Rust idiom: an axum middleware layer
  creates a **child `Context` per request**, stores the request's parts in it, and an extractor gives
  handlers that context.
- **Design:**
  - `pub fn request_scope(ctx: Context) -> axum::middleware::FromFnLayer<..>`, or a
    `tower::Layer`. For each request it creates `ctx.child()`, calls `store(http::request::Parts)`, inserts
    the child into the request extensions, and ends it after the response.
  - Extractor `pub struct RequestContext(pub Context)` implements `FromRequestParts`.
  - Handlers then use `ctx.require::<Service>()`, where scoped services are per request.
- **Tests:**
  - two requests get different scoped instances;
  - a handler sees the request headers through the stored `Parts`;
  - the child context is ended after the response.

### H8. HTTP authentication middleware

- **Depends on:** H7, S5, S7, S8.
- **Goal:** port `api/http/httpsrv/auth/{middleware,basic,bearer}.go`. It authenticates a request with a
  login flow, and stores the resulting `Subject` in the request context. A failure gives a 401 with a
  `WWW-Authenticate` challenge.
- **Design:**
  - `pub struct Authentication { flow: login::Flow, schemes: Vec<Scheme>, required: bool }`, built with
    `Authentication::flow(..).basic()`, `.bearer()`, `.required()`, `#[must_use]`.
  - Basic puts the username and password into the Name and Password callback handlers.
  - Bearer adds a `Token` credential (from S8).
  - On success, `store(Arc<Subject>)` in the request context.
  - When there's no credential and authentication isn't required, continue anonymously.
- **Tests:** port `api/http/httpsrv/auth/test/middleware_test.go`.

### H9. HTTP status codes for access denied

- **Depends on:** H3, S3.
- **Goal:** Go maps `AccessDeniedError` to 401 when the subject isn't authenticated and 403 when it is.
  Add this to the default status mapping, behind the `security` feature of `miruken-http`. The mapper
  resolves `Option<Arc<Subject>>`.
- **Tests:** an anonymous request gives 401; an authenticated request without permission gives 403.

### O1. OpenAPI: schema registry for message types

- **Depends on:** H2.
- **Goal:** the first step towards porting `api/http/httpsrv/openapi/feature.go`: knowing the JSON schema
  of every message and response type.
- **Design:**
  - Use `schemars = "1"`, optional feature `openapi` in `miruken-http`.
  - `pub struct ApiSchema` collects `(type_id string, request schema, response schema)`, with
    `register::<Req: JsonSchema, Res: JsonSchema>(type_id)`. It pairs with `json::Feature::register` for
    the same id.
  - Store it in the context like `json::TypeRegistry`.
- **Tests:** register two message types and check the generated schemas contain their fields.

### O2. OpenAPI: document `/process` and `/publish`

- **Depends on:** O1.
- **Goal:** generate an OpenAPI 3.1 document as `serde_json::Value`, to avoid a heavy dependency.
  - `POST /process`: the request body is a `oneOf` of the `{"payload": <message with @type>}` variants,
    and the 200 response is a `oneOf` of the response envelopes.
  - Error responses use the `json.Error`/`json.Outcome` surrogates with the status codes from H3.
  - `POST /publish`: same request body; 200 with an empty body.
  - Include an example per message if one is registered (`register_example(value)`).
- **Tests:** generate the document for two registered types and check paths, `oneOf` and status codes.
  Snapshot-compare with an inline expected JSON fragment.

### O3. OpenAPI: serve the document and Swagger UI

- **Depends on:** O2.
- **Goal:** `GET /openapi.json` returns the document. `GET /docs` returns a small HTML page that loads
  Swagger UI from a CDN, pointed at `/openapi.json`, like Go's `openapi/ui`.
- **Design:** `pub fn docs_router(ctx) -> axum::Router`, to be merged with H2's router.
- **Tests:** both endpoints return 200 with the right content type, and the HTML references
  `/openapi.json`.

---

## J — Nested polymorphic json

Today polymorphism (`@type`/`$type` discriminators, `@values` arrays) is handled only for the top-level
value, for array elements, and for the slots inside the api surrogates (message payloads, batch
requests, `ScheduledResult` values, errors). A field of a user struct can't hold "any registered type"
the way a Go `any` field can: a nested discriminator reaches serde unchanged and is ignored, or is
rejected by `deny_unknown_fields`. These tasks add field types that encode and decode through the
`json::Feature` type registry.

**The shared idea.** A serde `Serialize`/`Deserialize` impl gets no context, so it can't reach the
registry, which is provided through the composer. Serde's traversal is synchronous, though: nothing
awaits between the start and end of a `serde_json::to_value`/`from_value` call. So the codec puts the
registry (and the options it needs) in a **thread-local** for exactly that span, with a drop guard that
restores the previous value, so nested and panicking calls are safe. The new field types read it.
This is safe under multi-threaded runtimes for the same reason the batch guard in
`miruken/src/batch.rs` (`Configuring`) is: the value is set and cleared within one synchronous stretch.

**Limitation to document:** per-type `#[maps(key = "application/json")]` and `type:info` overrides are
async handler calls and can't run inside serde's traversal, so nested values use the registry's serde
encoding and the default `@type`/`@values` field names. The top-level value keeps its overrides.

### J1. Nested polymorphic json: `json::Any` and `Poly<T>` fields

- **Goal:** field types that carry their own discriminator, so
  `struct Envelope { id: u32, body: json::Any, items: Vec<json::Any>, team: Poly<TeamData> }`
  round-trips as `{"id":1,"body":{"@type":"test.TeamData",..},"items":[..],"team":{"@type":..,..}}`.
- **Read first:**
  - `miruken/src/api/json.rs`: `TypeRegistry` and its `Entry` (`serialize`/`deserialize` closures),
    `add_serde`, `Codec` (`encode_poly`, `decode_poly`), `with_type_info`, `split_type_info`,
    `strip_types`, `Json::to_vec`, `Json::decode_slice`, `Json::decode_slice_any` and
    `Json::require_registry`/`registry`;
  - `miruken/tests/json.rs` (`TeamData`, the `poly_*` and `from_json_*` tests).
  - Go: `api/json/stdjson/mapper.go` (`typeContainer`), for how Go writes nested `any` values.
- **Steps:**
  1. Add a private thread-local `CURRENT: RefCell<Option<Arc<TypeRegistry>>>` and a guard type,
     `fn with_registry<R>(registry: &Arc<TypeRegistry>, f: impl FnOnce() -> R) -> R`, that sets it and
     restores the previous value on drop.
  2. Wrap every synchronous serde call that may meet these fields in `with_registry`: the
     `serde_json::to_value`/`from_value` calls in `Json::to_vec`, `Json::decode_slice`, `Codec` and
     `add_serde`'s closures. `Json::to_vec` and `decode_slice` currently fetch the registry only in
     polymorphic mode; fetch it with `self.registry()` (an `Option`) in every mode and install it
     when present.
  3. Add `pub struct Any(pub Instance)` in `api::json` (name it `AnyValue` if `Any` clashes too much
     with `std::any::Any` in the module), with `Debug`, `Clone`, `From<Instance>`, `Deref<Target =
     Instance>`:
     - `Serialize`: look up the entry by the instance's `TypeId` in the current registry, serialize
       through it, and add type info with `with_type_info`. `()` encodes as `null`. A missing registry
       or an unregistered type is a serde error (`serde::ser::Error::custom`) whose text names the
       type; the codec turns it into `Error::Json(..)`.
     - `Deserialize`: deserialize a `serde_json::Value` first, then reuse `Codec::decode_poly` (it
       already handles `@type`/`$type`, `@values`/`$values`, `null` and untyped values, which become an
       `Instance` of `serde_json::Value`). An unknown id is a serde error mentioning it.
  4. Add `pub struct Poly<T>(pub T)` for a concrete `T: Serialize + DeserializeOwned + Any + Send +
     Sync`, with `Deref`/`DerefMut`, `Debug` when `T: Debug`, and `Clone` when `T: Clone`:
     - `Serialize`: write `T` with its registered id (`TypeRegistry::id_of::<T>()`); an unregistered
       `T` is an error.
     - `Deserialize`: require a discriminator, and require that it names `T`'s registered id (this
       check is what plain typed decoding lacks today). A missing or different id is an error that
       names both. Then deserialize the remaining value as `T`.
  5. Make sure the encoded output keeps declaration order (`preserve_order` is on) and that
     `Json::camel_case()` does not rewrite the `@type`/`@values` keys inside nested values; check what
     `camel_case` does with keys starting with `@`/`$` and adjust if needed.
- **Tests** (in `miruken/tests/json.rs`):
  - a struct with a `json::Any` field holding a registered `TeamData` round-trips through
    `json::to_string` and `Json::new(&ctx).decode_slice::<Envelope>()`, and the JSON text matches
    exactly;
  - `Vec<json::Any>` holding a `TeamData`, a `String` and an `i32` (built-in ids `string`, `int`)
    round-trips, and the decoded elements have the right types;
  - decoding accepts `$type`/`$values` in nested values;
  - a nested unknown type id fails with an error that names the id;
  - a `json::Any` holding an unregistered type fails to encode with an error that names the type;
  - `Poly<TeamData>` rejects a nested value whose `@type` is another registered type;
  - a `json::Any` inside a message payload survives `encode_message`/`decode_message`;
  - plain `serde_json::to_string` (outside the codec) on a struct with a `json::Any` field fails
    with a clear "no type registry" error instead of panicking.
- **README:** add the field types to Guide → JSON, a row for nested `any` fields in Differences
  (registry-driven, no `#[maps]` overrides for nested values), the limitation in Known limitations, and
  update the Tests table. If C8 is not done yet, note in the log entry that `Vec<json::Any>` covers its
  use case; C8's text names `Json::from_slice_any`, which is now `Json::decode_slice_any`.

### J2. Nested polymorphic json: trait-object fields (`Poly<dyn Trait>`)

- **Depends on:** J1.
- **Goal:** fields typed by a trait, such as `shapes: Vec<Poly<dyn Shape>>`, whose concrete types are
  registered: `{"@type":"geo.Circle","r":1.0}` decodes to an `Arc<dyn Shape>` holding a `Circle`.
- **Background:** the registry deserializes an id into an `Instance` of the concrete type. Rust can't
  turn an `Arc<Circle>` into an `Arc<dyn Shape>` at runtime without being told how, so registration
  supplies the cast, the same way `#[handler(implements(dyn Trait))]` declares trait objects for
  handlers.
- **Read first:** J1's code; `miruken/src/instance.rs` (`Instance::of`, `get`, `type_id`);
  `miruken/src/api/json.rs` (`Feature::register`, `TypeRegistry::add`).
- **Steps:**
  1. Add a registration builder: `json::Feature::new().register::<Circle>("geo.Circle")
     .implements::<dyn Shape>(|c: Arc<Circle>| c as Arc<dyn Shape>)`. Keep `register` returning
     `Feature` for existing callers; a separate `register_with::<T>(id, |r| r.implements::<dyn
     Shape>(..))` is fine if chaining on `Feature` is awkward. Store the casts in the registry, keyed
     by `(TypeId of the concrete type, TypeId of the trait object)`, as type-erased closures
     `Fn(Instance) -> Option<Instance>` whose result holds an `Arc<dyn Trait>`.
  2. Add `pub struct Poly<T: ?Sized>(pub Arc<T>)`, generalizing J1's `Poly<T>`, or a separate
     `PolyDyn<T: ?Sized>` if that keeps J1's `Poly<T>` simpler; decide and document. For a trait
     object `T`:
     - `Deserialize`: decode with `decode_poly`, then apply the registered cast for
       `(concrete, dyn T)`. A type registered without the cast is an error naming the type and the
       trait.
     - `Serialize`: the concrete type is only reachable through the trait object, so the trait needs a
       way to name it. Require `T: AsAny` (a small helper trait in `api::json` with
       `fn as_any(&self) -> &(dyn std::any::Any + Send + Sync)`, with a blanket impl for sized types)
       as a supertrait, look up the entry by the concrete `TypeId`, and encode as in J1. Document
       that the user's trait must have `AsAny` as a supertrait.
  3. `Vec<Poly<dyn Shape>>` and `Option<Poly<dyn Shape>>` then work through serde's own impls.
- **Tests:** two shapes behind `dyn Shape` in a `Vec<Poly<dyn Shape>>` round-trip and call a trait
  method after decoding; decoding a registered type without the `dyn Shape` cast fails with a clear
  error; an unregistered concrete type fails to encode.
- **README:** document trait-object fields in Guide → JSON, and update Differences (Go decodes into
  interfaces through reflection; Rust needs the `implements` cast at registration).

---

## I — Inference (Go `infer.go`)

Go's `setup` doesn't dispatch callbacks to handler types itself. It wraps every type registered with
`Specs(..)` in one `inferenceHandler` (`infer.go`), which:

- **indexes** the bindings of all those types by policy and key, keeping one link per handler type and
  key (the first invariant binding, each indexed key, and one `any` binding);
- on a match, **doesn't call the method**. `methodIntercept.Invoke` sends a `Resolves` callback
  (`resolves.go`) for the *handler type*, with the original callback attached and its `greedy` flag. The
  composer resolves that type through every provider (the constructor, a `provides` method returning
  the handler, an explicit instance, child contexts, lifestyles), and `Resolves.accept` dispatches the
  original callback to each resolved instance: all of them when greedy, else until one handles it;
- uses `inferenceGuard` so one dispatch infers each handler type **once**, however many of its bindings
  match;
- links constructor bindings directly (they create the receiver, so resolving the handler type itself
  doesn't recurse), and Go's free-function bindings too;
- lets a callback opt out with `CanInfer() == false`, and `setup.WithoutInference()` turns it off.

The Rust port does the same job inline. `Registry::handle` (`miruken/src/setup.rs`) walks every entry and
`HandlerDescriptor::dispatch` (`miruken/src/binding.rs`) every binding; for a type entry each matching
binding is invoked with `Source::Resolve`, and the generated code gets its receiver with
`Invocation::handler`, which calls `composer.resolve::<T>()`. The observable differences:

| | Go | Rust today |
|---|---|---|
| finding bindings | indexed by policy and key | linear scan over every entry and binding |
| greedy calls (`command_all`, `publish`, `resolve_all`) | every resolved instance of the handler type | the first provider's instance only |
| several matching bindings on one handler | the handler is resolved once per dispatch | resolved once per matching binding (a transient is constructed each time) |
| opting out | `CanInfer()`, `WithoutInference()` | neither |

Two things need no port. Go's `Explicit` constraint stops `Provides` from accepting a handler just
because it is assignable to the requested type ("implied resolution"); Rust never does that (a handler
answers for its own type only through its constructor binding, which `Setup::instance` turns into "return
this instance"), so Rust's provides already behave as `Explicit`. `CanInfer` exists for Go's semantic and
option callbacks (`CallWith(Broadcast)`, ..), which the port doesn't have; note it in README → Differences
rather than adding an unused hook.

**Shared design for I1–I3.** Keep `Entry::Instance` and `Entry::Raw` dispatch as they are (Go's
explicit `Handlers(..)` aren't inferred either). Inference applies to `Entry::Type` only, and to every
binding except `BindingKind::Constructor`. Every other generated binding already resolves the handler:
method bodies call `__inv.handler::<Self>()` even without `&self` (see `MethodInfo::has_receiver` in
`miruken-macros/src/lib.rs`), `implements` bindings do too, and a free function is a `Default` handler
type like any other. So no new binding metadata is needed; constructors are the only bindings that must
stay direct.

### I1. Inference: index the registry's bindings by policy and key

- **Goal:** `Registry` finds the bindings that can match a callback without scanning every entry, with
  exactly the dispatch order it has today. Behaviour is unchanged; this prepares I3 and speeds up
  `Setup::discover()` with many handlers.
- **Read first:** `miruken/src/setup.rs` (`Entry`, `Registry::handle`); `miruken/src/binding.rs`
  (`Binding::matches`, `HandlerDescriptor::dispatch` and `invoke`); `miruken/src/key.rs` (`Key::accepts`,
  `Hash`); `miruken/src/policy.rs` (`PolicyRef`). Go: `infer.go` (`NewInferenceHandler`), `policy.go`
  (`policyInfo`: `index`, `invariant`, `variant`).
- **Steps:**
  1. In `Setup::build`, build an index: for each `(PolicyRef, Key)` a `Vec<(entry, binding)>` of
     positions in registration order, plus a per-policy "wild" list for bindings whose key is `Key::Any`
     or a `Key::Pair` with an `Any` part (they can't be looked up by equality). `Entry::Raw` handlers
     aren't indexed: they see every callback, in their registration position.
  2. Split `HandlerDescriptor::dispatch` so the registry can invoke a given subset of bindings (for
     example `dispatch_bindings(&self, indices, ..)`, `pub(crate)`), keeping `matches` (groups, `named`)
     as the final check.
  3. In `Registry::handle`, merge the exact and wild lists and the raw entries by position, group them by
     entry, and dispatch in that order with today's stop rules (`is_failed`, handled and not greedy).
- **Tests** (new `miruken/tests/inference.rs`): dispatch order is unchanged when exact and `any` bindings
  are mixed across several handlers, greedy and not; a raw handler registered between two typed ones
  keeps its place; group and `named` constraints still apply; `maps` pairs with an `Any` part still
  match. Everything in the existing suite still passes.
- **README:** Internals → How a callback is handled (the index), the Tests table, and a log entry.

### I2. Inference: dispatch through resolved handler instances

- **Depends on:** I1.
- **Goal:** Go's inference semantics for `Entry::Type`: a matching receiver binding resolves *all*
  instances of the handler type and dispatches the callback to each, once per handler type per dispatch.
- **Read first:** Go: `infer.go`, `resolves.go` (`Resolves.accept`), `provides.go` (`Provides.Dispatch`
  and `Explicit`). Rust: I1's index, `BindingKind`, `Composer::provide` and `handle`
  (`miruken/src/composer.rs`), `Composer::dispatch_instances`, `Source`.
- **Steps:**
  1. In `Registry::handle`, for a type entry, invoke matching constructor bindings as today. If any other
     binding matches, do the following **once** for that entry and skip its other bindings (Go's
     `inferenceGuard`).
  2. Resolve the handler type with `composer.provide(Key::Type { id, name } of the descriptor, None,
     true)`. Go resolves greedily even for non-greedy callbacks (`ctx.Handle(resolves, true, nil)`) and
     stops *dispatching*, not resolving, after the first success, so construct them all, as Go does.
     A failed resolution fails the callback; no instances means not handled.
  3. Dispatch the original callback to each instance with
     `descriptor.dispatch(&Source::Instance(i), cb, greedy, composer, filters)`, stopping after the first
     handled result unless greedy. Filters then run on that inner dispatch, as with Go's
     `methodIntercept` (`SkipFilters`).
  4. Constructor bindings create the handler, so they must stay direct (step 1), or resolving the
     handler type recurses into itself. Check that the cycle detection in `HandlerDescriptor::invoke`
     still reports real cycles, and that open providers (`#[provides(any)]`) still refuse their own
     handler type.
  5. `Source::Resolve` then only serves constructors, which never call `Invocation::handler`; remove
     what becomes dead.
  6. A hand-written `HandlerDescriptor` (README → Hand-written handlers and discovery) registered by type
     now has its type resolved before its bindings run, even if an invoker never calls
     `Invocation::handler`. Say so in that README section.
- **Tests** (in `miruken/tests/inference.rs`): a transient handler with two bindings matching one
  greedy callback (e.g. a `#[handles]` method for `Foo` and one for any key) is constructed once per
  dispatch, and both methods run on that instance;
  a handler type available from two providers (its constructor plus a `#[provides]` method returning it,
  or `Setup::instance` plus `Setup::handler`) handles a `command_all` on both and a `command` on the
  first only; a `scoped` handler resolves to the context's instance; a handler whose constructor fails
  with a missing dependency fails the command; a free-function handler and an `implements(dyn Trait)`
  binding still work, and `resolve_all::<dyn Trait>()` returns every instance of the implementing type.
- **README:** Guide → Handlers and policies (what registering a type means), Differences, Known
  limitations (remove the gap), Internals, the Tests table and a log entry.

### I3. Inference: port Go's inference tests and `Setup::without_inference`

- **Depends on:** I2.
- **Goal:** the Go tests that count results through inference pass with Go's numbers, and inference can
  be turned off.
- **Read first:** Go: `test/handles_test.go` (the `All` / `Invariant` case counting results from
  explicit instances and inference), `test/provides_test.go` (`Infer`: `Invariant`, `Open`, `Disable`;
  `ResolveAll`: `Invariant`, `Covariant`), `setup/builder.go` (`WithoutInference`, `build`).
- **Steps:**
  1. Add `Setup::without_inference()`: type entries then contribute only their constructor bindings, so
     the types can still be resolved and injected, but their methods aren't dispatched unless an
     instance is registered (`Setup::instance`, `Context::add_handler`). Document it.
  2. Port the Go cases above into `miruken/tests/inference.rs`. Where Go relies on covariance (a
     `[]*Foo` provider answering `Counter`), use the Rust equivalent (`implements(dyn Counter)` or
     several providers of one key) and say so in a comment. Keep Go's expected counts and explain each
     in a comment as Go does.
- **Tests:** the ported cases, plus `without_inference` leaving a type's commands unhandled while
  `resolve::<T>()` still constructs it.
- **README:** Guide (`without_inference`), Differences (Go's `WithoutInference`; `CanInfer` not ported),
  the Tests table and a log entry.

---

## Decisions needed (not tasks)

These came up but need a decision from the project owner before anyone works on them. Don't pick them
up autonomously.

- **Panicking constructors vs `Result`:** `Routed::new` (empty route), `Routes::schemes` (no schemes) and
  validation paths like `Players[]` panic on programming errors, as Go does. Should they also get
  fallible `try_*` variants?
- **`effect.Async` / `effect.Group`:** effects already run in order and are awaited. `Async`
  (fire-and-forget) would need an executor, which the core deliberately doesn't depend on.
- **`SetValidationOutcome` on the source:** Go writes the outcome back onto the message. In Rust, messages
  are shared references, so the outcome is returned instead.
- **Cross-task `single` deadlock:** two concurrent tasks building `single`s that depend on each other can
  deadlock (README → Known limitations). Fixing it needs a design, for example a global in-flight graph or
  timeouts.
- **Return-shape detection through type aliases:** the macro recognizes `Option`/`Result`/`Effects` by how
  they're written. A trait-based approach needs specialization, which stable Rust lacks; autoref tricks
  might cover some cases. This is research, not a 30-minute task.
- **`Lazy<T>` and the captive check:** `Lazy` is detached from the resolution chain, so a `single`
  holding a `Lazy` of a scoped type isn't rejected.
- **`#![warn(missing_docs)]`:** desirable for a published crate, but it means documenting every public
  item, which is more than 30 minutes. It could be split per module if wanted.
