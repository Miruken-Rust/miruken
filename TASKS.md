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
  `Context`, which derefs to a `Composer`. See `miruken/src/setup.rs`. `Feature` (`feature.rs`) is the trait
  for reusable setup bundles; they install at build, after the setup's own registrations.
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
| [x] R1 | `HandleResult` with Go's handled/stop/error and combinators | — |
| [x] R2 | Stop through handler methods, filters and every dispatch loop | R1 |
| [x] B1 | Composer layers: `with`, `with_handler`, `with_handlers` | — |
| [x] B2 | Call semantics: `best_effort`, `broadcast`, `notify` | B1 |
| [x] B3 | Options: `Options` trait, `#[derive(Options)]`, `with_options`, `FromOptions` | B1 |
| [x] B4 | Move the stand-ins onto options | B3 |
| [x] B5 | Per-call filters, filter options and `Reentrant` | B1, B3 |
| [x] B6 | Mutable handler lists | B1 |
| [x] D1 | A `HandleContext` parameter | — |
| [x] D2 | Public callbacks and results | — |
| [x] D3 | Binding metadata | — |
| [x] K1 | The `Constraint` trait, metadata constraints and qualifiers | B1 |
| [x] K2 | Contextual providers: `provides.For` and `ForGraph` | K1 |
| [x] K3 | Constraints on authorization | K1 |
| [x] A1 | Declared assignability (contravariance, covariance) | — |
| [x] A2 | Implied resolution for declared traits | A1 |
| [x] Q1 | Greedy requests: `request_all`, `map_all` | — |
| [x] Q2 | Map formats: direction, params and rules | — |
| [x] Q3 | Map into an existing target | — |
| [x] Q4 | Port the remaining `maps` tests | Q1, Q2, Q3 |
| [x] Q5 | `creates` by string key and Go's type-name polymorphism | — |
| [x] X1 | Context state, end reasons, unwind, children and root | — |
| [x] X2 | Context observers | X1 |
| [x] X3 | Graph traversal | — |
| [x] X4 | Dispatch along an axis | X3, B1 |
| [x] X5 | Contextual objects | X2 |
| [x] X6 | Deterministic disposal | X1 |
| [x] Y1 | Captive checks Go has and the port lacks | — |
| [x] Y2 | Custom lifestyles | — |
| [x] F1 | Filter stages, filtered scopes and `Next` helpers | — |
| [x] E1 | `effect::Async`, `effect::Group`, `effect::ensure` | — |
| [x] E2 | Batch completion results and `RouteReply` | — |
| [x] U1 | Fallible features, feature closures and feature sets | — |
| [x] U2 | Feature dependencies, install-once and overrides | U1 |
| [x] U3 | After-install hooks and bootstrap | U1 |
| [x] U4 | Excluding specs and observing bindings | — |
| [x] N1 | Stash entries keyed by name | — |
| [x] N2 | `Timespan` | — |
| [x] N3 | Port the remaining `api` and json tests | E2, N1, Q5 |
| [x] L3 | `logs`: per-handler logger and verbosity | D3 |
| [x] S10 | `security`: principal parsing and principal metadata | D3 |
| [x] V3 | Validation: outcome on the source, self-validating types | A1 |
| [x] W1 | HTTP: `serve(ctx, config)` | — |
| [x] W2 | HTTP handlers and middleware resolved through miruken | — |
| [x] W3 | HTTP content negotiation, `api::Content` and multipart | Q2 |
| [x] W4 | OpenAPI from bindings, servers, OAuth, bundled UI | U4 |
| [x] T1 | Port the remaining core tests | R2, B6, D3, K2, A2, Q4, X6, Y2, F1, E2, U4 |
| [x] T2 | Port the remaining package tests | N3, L3, S10, V3, W2, W3, W4, U2, U3 |
| [x] T3 | Reconcile the feature map | T1, T2 |
| [x] M1 | A cascaded publish that nothing handles succeeds | — |
| [x] M2 | `Cascade::with_constraint` | M1 |
| [x] M3 | Effects and cascaded messages overlap | M1 |
| [x] M4 | Cycle detection across overlapping resolutions | — |
| [x] M5 | Dependencies of a method overlap | M3, M4 |
| [x] M6 | Greedy dispatch: results apart from the callback | — |
| [x] M7 | Greedy calls and `map_all` overlap | M3, M4, M6 |
| [x] M8 | `effect::Async` is waited for, as in Go | M3 |
| [x] M9 | Validation groups exclude validators without a group | — |
| [x] M10 | Best-effort requests without an answer | — |
| [x] M11 | Translated validation messages | — |
| [x] M12 | Reconcile the feature map again | M1 to M11 |
| [x] M13 | The most specific binding answers first | — |
| [x] M14 | Instances before types, and the root's own order | M13 |
| [ ] M15 | Json from Go: `null`, nil payloads and html escaping | — |
| [ ] M16 | Typed elements of a `[]any` message | — |
| [ ] M17 | Call a function with resolved arguments | — |
| [ ] M18 | Reconcile the feature map a third time | M13 to M17 |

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

## Toward a 100% port

The goal is a **complete port of miruken-go**: every feature, concept and behaviour, unless Rust can't
express it. `GO_FEATURE_MAP.md` lists every Go package against the port. The groups below close each ⚠️ and
❌ row there. When a task is done, update its rows in `GO_FEATURE_MAP.md` as well as the README.

**Idiomatic Rust first.** Port the *behaviour*, not the Go shapes:
- methods on `Composer`/`Context`/`Setup` instead of free functions that take a handler;
- `async fn` instead of promises, `Result` instead of `(value, error)`;
- builders returning `Self` (`#[must_use]`);
- traits plus `#[handler]`/derive macros instead of reflection and struct tags;
- `Option<T>` instead of nil;
- RAII guards instead of `Dispose` callbacks where the lifetime is lexical.

When the Go API and idiomatic Rust differ, keep the Rust shape and record the mapping in README →
Differences and in the feature map's Rust column.

**Out of scope** (Rust can't or doesn't need it; record each in the feature map as ➖):
- runtime reflection helpers (`runtime_test.go`, `internal/*`);
- `promise` and `either` (native `async` and `Result`);
- Go's nil-slice-vs-empty-slice json distinction (use `Option<Vec<T>>`);
- `BindingParser` / `HandlerInfoFactory` (the macro parses bindings at compile time; U4 ports the observer
  part);
- `Trampoline` and `Composition` (plumbing whose behaviour B1–B6 cover).

---

## R — Handle results: stop (Go `result.go`)

Go's `HandleResult` is `{handled, stop, err}`. Every dispatch loop stops when
`result.stop || (result.handled && !greedy)`, and `WithError` always sets `stop`. So a handler can:
- **stop** a greedy dispatch after itself (`HandledAndStop`);
- **veto** a call without handling it (`NotHandledAndStop`).

The port's `HandleResult` (`miruken/src/error.rs`) is an enum `Handled | NotHandled | Failed(Error)`. It
has no stop flag, and a failure loses whether anything was handled.

### R1. `HandleResult` with Go's handled/stop/error and combinators

- **Goal:** `HandleResult` carries handled, stop and an optional error, and combines exactly like Go's.
- **Read first:**
  - Go: `result.go`, `test/result_test.go`.
  - Rust: `miruken/src/error.rs` (`HandleResult`), every `HandleResult::` use (`grep -rn HandleResult miruken
    miruken-http`).
- **Design:**
  - A struct with private fields and `const`s: `HandleResult::HANDLED`, `HANDLED_AND_STOP`, `NOT_HANDLED`,
    `NOT_HANDLED_AND_STOP`.
  - Accessors: `is_handled()`, `is_stop()`, `error() -> Option<&Error>`.
  - Builders: `with_error(e)` (sets stop, as Go does) and `without_error()`.
  - Combinators: `or`, `and`, `then(|| ..)`, `then_if`, `otherwise(|| ..)`, `otherwise_if`,
    `otherwise_handled_if` (closures for Go's `HandleResultBlock`).
  - Several errors combine like Go's `combineErrors`. Add an `Error::Multiple(Vec<Error>)` variant if
    there is none.
  - Keep `into_outcome` for handler methods returning `HandleResult` (R2 extends it).
  - Update every call site and the raw `Handler` docs. `HandleResult::Failed(e)` becomes
    `NOT_HANDLED.with_error(e)`.
- **Tests:** port `result_test.go` (every `Or`/`And` table, `TestHandleResultErrors`) into a new
  `miruken/tests/results.rs`.
- **README:** Guide → Hand-written handlers (the new result API), Differences (drop the `HandleResult`
  row if it now matches), Internals → Values, keys and outcomes, the Tests table, and a log entry.

### R2. Stop through handler methods, filters and every dispatch loop

- **Depends on:** R1.
- **Goal:** a handler method returning `HandleResult::HANDLED_AND_STOP` or `NOT_HANDLED_AND_STOP` stops
  dispatch everywhere Go's does, including through filters.
- **Read first:**
  - Go: `describe.go` (`Dispatch`: `result.stop || (result.handled && !greedy)`), `provides.go`,
    `build.go`, `context/context.go` (`Handle`), `callback.go` (`AddResult`, `res.stop`), `batch.go`
    (`Handle`), `validates/go/validator.go` and `validates/play/validator.go` (`HandledAndStop`).
  - Rust: `HandleResult::into_outcome`, `Outcome` (`miruken/src/callback.rs`), `Callback::receive`,
    `HandlerDescriptor::dispatch_bindings` (`binding.rs`), `Registry::dispatch_type`/`infer`/`handle`
    (`setup.rs`), `Composer::handle`/`dispatch_instances` (`composer.rs`), `Scope::provide_stored`
    (`context.rs`), and the validator adapters.
- **Steps:**
  1. Let an `Outcome` carry stop: add `Outcome::Stop(Box<Outcome>)`. Filters pass it through untouched.
     `Callback::receive` unwraps it, and `dispatch_bindings` turns it into a stopping result.
  2. Change every loop's `is_failed()` check to `is_stop()`. Keep Go's order: stop is checked before
     handled.
  3. Make the `validator` and `garde` adapters return `HANDLED_AND_STOP`, as Go's adapters do.
- **Tests:**
  - A greedy `command_all` whose first handler returns `HANDLED_AND_STOP`: later handlers don't run.
  - `NOT_HANDLED_AND_STOP` vetoes a non-greedy `command`: `NotHandled`, and the next handler isn't
    tried.
  - The same results through a filter, through inference (a type entry), through a context-added
    handler and through a batcher handler.
  - Port `handles_test.go` "NotHandled With Error", and `filter_test.go` `SingletonErrorHandler` "Error"
    and "Panic" (the result is `NOT_HANDLED_AND_STOP` plus the error).
- **README:** Guide → Handlers and policies (returning `HandleResult`), Internals → How a callback is
  handled (the stop rule), the Tests table, and a log entry.

---

## B — Builders, options and call semantics (Go `build.go`, `provider.go`, `options.go`, `semantics.go`)

Go decorates a handler per call: `miruken.BuildUp(h, builders...)` wraps it with values (`With`), extra
handlers (`AddHandlers`), options (`Options`), semantics (`BestEffort`, `Broadcast`, `Notify`), filters
(`UseFilters`, `DisableFilters`), constraints and an axis.

The port has none of this. Stored context values and the stash stand in.

**Shared design for B1–B6.** `Composer` is cheap to clone and already carries a stash chain and global
filters. Add a persistent linked list of **layers** (`Arc<Layer>`), consulted before the context in
`Composer::handle`. Each builder method returns a new `Composer` with one more layer:

```rust
ctx.with(value).best_effort().with_options(HttpOptions { .. }).command(&cmd).await
```

The context and its scopes stay untouched. A layer lives only as long as the returned composer.

### B1. Composer layers: `with`, `with_handler`, `with_handlers`

- **Goal:** Go's `BuildUp`, `With(values...)`/`NewProvider` and `AddHandlers` as composer layers.
- **Read first:**
  - Go: `build.go` (`BuildUp`, `withHandler`, `withHandlers`, `ComposeBuilders`, `PipeBuilders`),
    `provider.go`.
  - Rust: `miruken/src/composer.rs` (`Composer` fields, `handle`, `StashFrame` as a model for a chain),
    `miruken/src/api/stash.rs`.
- **Steps:**
  1. Add a `Layer` enum (values, handler instances) and a `layers` chain on `Composer`.
     - `with(value)` provides a value for its type, like a stored context value but only for this
       composer.
     - `with_handler(h)` / `with_handlers(..)` dispatch to `#[handler]` instances first.
  2. In `handle`, offer the callback to the layers (innermost first) before the stash, batch and
     context. Use the same stop rules, and R2's once it lands.
  3. Layers must survive into nested calls made by handlers. The composer passed to a handler is a
     clone of the caller's.
- **Tests** (new `miruken/tests/builders.rs`):
  - `with` overrides a stored value and doesn't leak to the context;
  - `with_handler` answers before registered handlers, and a later `with_handler` comes before an
    earlier one;
  - a nested call made by a handler still sees the layer;
  - a `single` resolved through a layer value is rejected as captive, as a stored value would be.
- **README:** Guide (new "Per-call builders" section), Differences (replace the `BuildUp` rows),
  Internals → Composer state, the Tests table, and a log entry.

### B2. Call semantics: `best_effort`, `broadcast`, `notify`

- **Depends on:** B1.
- **Goal:** Go's `CallWith(SemanticBroadcast | SemanticBestEffort)` and the `Broadcast`, `BestEffort`
  and `Notify` builders.
- **Read first:** Go: `semantics.go`, and the uses of `BestEffort`/`Broadcast`/`Notify` in the Go tests
  and in `api` (`grep -rn "BestEffort\|Broadcast\|Notify" --include=*.go`).
- **Steps:**
  - `Composer::broadcast()` makes every call greedy.
  - `best_effort()` turns `NotHandled` into `Ok`, for commands only, as in Go.
  - `notify()` is both.
  - Semantics merge like Go's `MergeInto`: an inner layer's explicit setting wins.
  - `publish` in `api` should use `notify()` rather than its own logic.
- **Tests:** each semantic on `command`; `request` still fails when nothing answers under
  `best_effort` (Go's behaviour); merging two layers; publish unchanged.
- **README:** Guide, Differences (the `CanInfer` row: semantics now exist, so decide and document whether
  inference skips them as Go's `CanInfer` does), the Tests table, and a log entry.

### B3. Options: the `Options` trait, `#[derive(Options)]`, `with_options`, `FromOptions`

- **Depends on:** B1.
- **Goal:** Go's options system. These are struct values merged from inner to outer layers, then read by
  handlers and injected with `FromOptions`.
- **Read first:**
  - Go: `options.go` (`Option[T]`, `Options`, `GetOptions`, `MergeOptions`, `FromOptions`,
    `optionMerger`), `test/options_test.go`.
  - Rust: `miruken/src/dependency.rs` (`Resolver`, `Dependency`), `miruken-macros/src/lib.rs`.
- **Design:**
  - `trait Options: Clone + Default + Send + Sync + 'static { fn merge(&mut self, from: &Self); }`.
  - `#[derive(Options)]` (in `miruken-macros`) implements `merge` field by field: an `Option<T>` field is
    filled if unset, and a `Vec` field appends (Go's "AppendsSlice"). Go's `Option[T]` becomes plain
    `Option<T>`.
  - `Composer::with_options(o)` adds a layer.
  - `Composer::options::<T>() -> Option<T>` merges every layer's `T`, innermost first.
  - A parameter type `FromOptions<T>` (derefs to `T`, `Option<FromOptions<T>>` when optional) injects
    the merged options.
- **Tests:** port `options_test.go` (Inline, InlineWithOptionsPtr, Creates, MergesInline, MergesCreate,
  Combines, AppendsSlice, NoMatch, NoMatchCreate, FromOptions, Errors, Nil Options, Not Struct Options).
  Map the reflection-only cases to their compile-time equivalents, or say in a comment why they don't
  apply.
- **README:** Guide (Options), Differences (remove the "no `BuildUp(Options)`" rows), the Tests table, and
  a log entry.

### B4. Move the stand-ins onto options

- **Depends on:** B3.
- **Goal:** the places that worked around the missing options system use it, as Go does.
- **Read first:** README → Differences rows mentioning `BuildUp(Options)`: `HttpOptions`
  (`miruken-http/src/client.rs`), `AuthorizeOptions` (`miruken/src/security/authorizes.rs`), login
  `ModuleOptions` (`miruken/src/security/login.rs`).
- **Steps:**
  1. Make each an `Options` type, read through `options::<T>()`, and keep reading a stored context value
     as a fallback for one release (document it).
  2. Pass login module options with `with_options` rather than the stash.
  3. Add `Setup::with(value)` and `Setup::with_options(o)`, applied as root layers (Go's builder
     `With`/`Options`/`Builders`).
- **Tests:** the existing http, authorize and login tests pass both ways; new cases set the options per
  call.
- **README:** Differences, Guide (http, security), and a log entry.

### B5. Per-call filters, filter options and `Reentrant`

- **Depends on:** B1, B3.
- **Goal:**
  - Go's `UseFilters`/`ProvideFilters` add filters for one call.
  - `DisableFilters`/`EnableFilters` (`FilterOptions.SkipFilters`) turn filters off for one call.
  - `Reentrant(FilterFunc)` and `FilterFunc` wrap a call in a closure.
- **Read first:**
  - Go: `filter.go` (`FilterOptions`, `UseFilters`, `ProvideFilters`, `DisableFilters`, `EnableFilters`),
    `build.go` (`FilterFunc`, `Reentrant`, `filterHandler`).
  - Rust: `miruken/src/filter.rs`, `Composer::with_filters`.
- **Steps:**
  - `Composer::use_filters([spec, ..])` adds filters to every binding for calls through it.
  - `skip_filters()` / `enable_filters()` override `required`, as Go's options do.
  - `Composer::intercept(|cb, composer, proceed| async { .. })` is Go's `FilterFunc`. `Reentrant` lets
    nested calls through the interceptor again.
- **Tests:** a per-call filter runs once per binding; `skip_filters` skips non-required filters only if
  Go does (check `filter_test.go` "SkipFilters"); `intercept` sees every callback and can short-circuit.
- **README:** Guide → Filters, the Tests table, and a log entry.

### B6. Mutable handler lists

- **Depends on:** B1.
- **Goal:** Go's `MutableHandlers` (`ResetHandlers`, `AppendHandlers`, `InsertHandlers`,
  `RemoveHandlers`) and handlers removed from a context.
- **Read first:**
  - Go: `build.go` (`MutableHandlers`, `SuppressDispatch`), `context/context.go` (`AddHandlers`).
  - Rust: `Context::add_handler`, `Scope::handlers` (`context.rs`).
- **Steps:**
  - A `HandlerList` type (`Clone`, shared, interior mutability) with `append`, `insert(index, ..)`,
    `remove::<T>()`, `reset`. It is usable as a layer (`Composer::with_handler_list(list)`) and as a
    context's own list: `Context::insert_handler`, `remove_handler::<T>()`.
  - `SuppressDispatch` (a handler that isn't dispatched to as a plain instance) needs no port if layers
    never self-dispatch. Say so in the feature map.
- **Tests:** append, insert at the front, remove and reset, each visible on the next call; removing a
  context handler hides it from child contexts too.
- **README:** Guide → Lifestyles and contexts, the Tests table, and a log entry.

---

## D — What a handler can see (Go `HandleContext`, `CallbackArg`, binding metadata)

### D1. A `HandleContext` parameter

- **Goal:** Go handler methods may take `ctx miruken.HandleContext` (callback, binding, greedy,
  composer). Give Rust handlers the same.
- **Read first:**
  - Go: `handler.go` (`HandleContext`), `arg.go` (`CallbackArg`), uses in `api/route.go` and
    `api/poly.go`.
  - Rust: `miruken-macros/src/lib.rs` (parameter classification: `Composer`, `Context`, `&Key`, `&T`
    attachment), `Invocation` (`binding.rs`).
- **Design:** a parameter `ctx: &HandleContext` exposing:
  - `key()`, `policy()`, `greedy()`;
  - `binding()` (key, kind, metadata);
  - `composer()`;
  - `callback()`, a read-only view of the callback (input, many, named, groups).

  Recognize it in the macro like `Composer`.
- **Steps:** add the type, recognize it in the macro, and replace the http router's private greedy
  filter with it (README → Differences "handler methods can't see `greedy`").
- **Tests:** a handler reading `greedy()` under `command` and `command_all`; a provider reading the
  requested key; an open provider reading `binding()`.
- **README:** Guide → Dependency injection, Differences, the Tests table, and a log entry.

### D2. Public callbacks and results

- **Goal:** Go lets you build and send any callback and read its results (`Callback.Result`,
  `ReceiveResult`, many vs single, async results).
- **Read first:**
  - Go: `callback.go`, `test/callback_test.go`.
  - Rust: `miruken/src/callback.rs`, `Composer::handle`.
- **Steps:**
  1. Make a builder public: `Callback::builder(PolicyRef::of::<P>(), key).input(&v).many().named(..)`.
  2. Add `results()` / `result::<T>()` accessors.
  3. Document `Composer::handle(&mut cb, greedy)` as the low-level entry point.
- **Tests:** port `callback_test.go` (#Result single and multiple, async, #ReceiveResult).
- **README:** Guide → Hand-written handlers, the Tests table, and a log entry.

### D3. Binding metadata

- **Goal:** Go bindings carry metadata from struct tags. For example, `authorizes.Required` reads the
  required principals from the binding. Port it as `#[meta(expr)]` on methods.
- **Read first:**
  - Go: `bind.go` (`Metadata`), `security/authorizes/` (`Required` reading binding metadata),
    `security/principal` (`InitWithTag`).
  - Rust: `#[meta]` on parameters (`miruken-macros`), `Binding`, `Required` (`authorizes.rs`).
- **Steps:**
  1. `#[meta(expr)]` on a method or on `#[handler(meta(..))]` stores values on the `Binding`.
     `Binding::metadata::<M>() -> Option<&M>` reads them, and filters get the binding through `Next` or
     D1's `HandleContext`.
  2. `Required` reads principals from the binding's metadata when the filter instance has none
     (`#[meta(Requires::roles(["admin"]))]`).
- **Tests:** metadata on a method and on the handler; `Required` driven by metadata.
- **README:** Guide (Filters, Security), Differences (`authorizes.Required` row), and a log entry.

---

## K — Constraints (Go `constraint.go`, `constraint/`, `provides/for.go`)

The port has two hard-coded constraints: `named` (required by the callback) and `group` (required by the
binding).

### K1. The `Constraint` trait, metadata constraints and qualifiers

- **Depends on:** B1.
- **Goal:** Go's general constraints: `Named`, `Metadata` (key/values), `Qualifier[T]`, custom
  constraints. They apply to bindings and to callbacks, are required or implied, and decide
  `Satisfies`.
- **Read first:**
  - Go: `constraint.go`, `constraint/helper.go`, `test/constraint_test.go`.
  - Rust: `Callback::name_constraint`/`groups`, `Binding::matches`, the macro options `named` and
    `group`.
- **Design:**
  - `trait Constraint: Debug + Send + Sync + 'static { fn required(&self) -> bool; fn implied(&self) ->
    bool; fn satisfies(&self, required: Option<&dyn Constraint>, ctx: &HandleContext) -> bool; }`.
  - Built-ins: `Named`, `Metadata` (a `BTreeMap<String, String>`), and `Qualifier<Q>` (a zero-sized
    marker type: `#[provides(qualifier = Fast)]`).
  - Bindings declare them with `#[provides(named = "..", meta(k = "v"), qualifier = Q)]`.
  - Callbacks require them with `Composer::with_constraint(c)` (a layer, B1) or a parameter attribute
    `#[constraint(..)]`.
  - Reimplement `named` and `group` on top.
- **Tests:** port `constraint_test.go` (No Constraints, Named Resolve/ResolveAll/Inject, Metadata
  Resolve/ResolveAll/Inject, Qualifier).
- **README:** Guide, Differences (remove "Constraints in general"), the Tests table, and a log entry.

### K2. Contextual providers: `provides.For` and `ForGraph`

- **Depends on:** K1.
- **Goal:** a provider that applies only when the dependency is requested for a given parent type
  (`For[T]`), or anywhere above it in the resolution chain (`ForGraph[T]`).
- **Read first:**
  - Go: `provides/for.go`, `provides/test/for_test.go`.
  - Rust: the composer's frame stack (`Composer::push`, `Frame`), `provides_guard`.
- **Steps:**
  - `#[provides(for_type = Parent)]` and `#[provides(for_graph = Parent)]` become constraints that check
    the frames: the immediate dependent, or any ancestor.
  - Rust has no assignability, so "parent type" means the frame's key, or a trait the parent declares
    with `implements`.
- **Tests:** port `for_test.go` (Default, Constructor, Method, Interface, Hierarchy).
- **README:** Guide → Dependency injection, the Tests table, and a log entry.

### K3. Constraints on authorization

- **Depends on:** K1.
- **Goal:** Go's `authorizes.Access(h, action, constraints...)`.
- **Read first:**
  - Go: `security/authorizes/` (`Access`), `security/authorizes/test/authorizes_test.go`.
  - Rust: `Composer::authorize`/`authorize_with`.
- **Steps:** `ctx.with_constraint(..).authorize(&action)`, plus `#[policy(Authorizes, named = "fast")]`
  bindings.
- **Tests:** the Go constraint cases in `authorizes_test.go`.
- **README:** Differences (remove the row), and a log entry.

---

## A — Variance (Go `covar.go`, `contravar.go`, `bivar.go`)

Go matches keys by assignability. A handler for an interface receives every message that implements it
(contravariance), a request for an interface finds every provider of an implementing type (covariance),
and an instance answers for its interfaces (implied resolution). The port matches keys exactly.

Rust can't test "does type X implement trait Y" at runtime. It **can** when the relationship is
declared once.

### A1. Declared assignability

- **Goal:** contravariant and covariant matching for declared relationships.
- **Read first:**
  - Go: `covar.go`, `contravar.go`, `bivar.go` (`MatchesKey`), the Contravariant and Covariant cases in
    `test/handles_test.go`, `test/provides_test.go` and `context/test/context_test.go` (Infer Handles
    Contravariant, Build Covariant).
  - Rust: `Key::accepts` (`key.rs`), `implements(dyn Trait)` (`binding.rs`, macro), `Poly<dyn Trait>`
    registration (`api/json.rs`, `Feature::implements`).
- **Design:**
  - A registry of upcasts, `Setup::assignable::<Concrete, dyn Trait>(|c| c as Arc<dyn Trait>)`. Also add
    a shorter `#[handler(implements(dyn Trait))]`, which already exists for providers. Reuse it for
    messages with a derive: `#[derive(Message)] #[message(implements(dyn Event))]`.
  - `Key::accepts` consults the registry:
    - a `#[handles] fn f(e: &dyn Event)` binding accepts a `Created` command whose type declares
      `dyn Event`, and the generated code upcasts the input;
    - a `resolve::<dyn Event>()` request finds providers of declared implementors, which already works
      through `implements`.
- **Tests:** a trait-object handler receiving two concrete message types; `command_all` reaching both a
  concrete and a trait handler in registration order; the Go contravariant cases rewritten with declared
  traits.
- **README:** Guide, Differences (the implicit-interfaces row now says "declare once"), the Tests table,
  and a log entry.

### A2. Implied resolution for declared traits

- **Depends on:** A1.
- **Goal:** an instance registered with `Setup::instance`, stored in a context or put in a layer answers
  `resolve::<dyn Trait>()` for its declared traits, as Go's implied resolution does. `Explicit` (already
  internal) still suppresses it.
- **Read first:**
  - Go: `provides.go` (`Explicit`, implied).
  - Rust: `BindingKind::Constructor` handling in `invoke`, `Scope::provide_stored`.
- **Tests:** stored values and instances resolved through a declared trait; inference still uses
  `explicit`.
- **README:** Differences (the `provides.Explicit` row), and a log entry.

---

## Q — Policy gaps: `handles`, `maps`, `creates`

### Q1. Greedy requests: `request_all`, `map_all`

- **Goal:** Go's `handles.RequestAll[T]` / `ExecuteAll` and `maps.All[T]`: a greedy call that collects
  every handler's result.
- **Read first:**
  - Go: `handles/it.go`, `handles.go` (`ExecuteAll`), `maps/it.go` (`All`).
  - Rust: `Composer::request`, `PolicyCall::request` (`composer.rs`), `Callback::many`.
- **Steps:** `Composer::request_all::<R>(&req) -> Result<Vec<R>, Error>`, `PolicyCall::request_all`, and
  `Composer::map_all::<R>(&v)`.
- **Tests:** two handlers answering one request; none (an empty `Vec`, as in Go); the maps "All" case
  from `maps/test/maps_test.go`.
- **README:** Guide, the cheat sheet, the Tests table, and a log entry.

### Q2. Map formats: direction, params and rules

- **Goal:** Go's `maps.Format`: To and From directions, params, and match rules (Equals, StartsWith,
  EndsWith, Pattern, All).
- **Read first:**
  - Go: `maps/format.go`, `maps/test/maps_test.go` ("Format": StartsWith, EndsWith, Pattern).
  - Rust: `Maps` (`policy.rs`), `Composer::map_to`, `#[maps(key = "..")]`.
- **Design:**
  - A `Format` type (name, direction, rule, params). Bindings declare `#[maps(to = "application/*")]`
    and `#[maps(from = "application/json")]`; `*` gives StartsWith/EndsWith, `/re/` a pattern, and `*`
    alone All.
  - `Composer::map_to(&v, Format::to("x").param("k", "v"))` and `map_from::<R>(&bytes, "x")`.
  - `Key` gains a format part, or `Format` becomes a constraint (K1). Decide which, and record why.
- **Tests:** the Go Format cases.
- **README:** Guide → Custom policies, `Maps`, `Creates`; the Tests table; a log entry.

### Q3. Map into an existing target

- **Goal:** Go's `maps.Into[T](h, source, &target)`.
- **Read first:** Go: `maps/it.go` (`Into`), `maps/test/maps_test.go` (Into, IntoPtr).
- **Design:**
  - `Composer::map_into(&src, &mut target)`. The callback carries the target as a one-shot
    `&mut dyn Any` (behind a `Mutex<Option<..>>` in the callback, taken by the first binding).
  - A binding declares it with a `&mut T` parameter: `#[maps] fn f(src: &A, into: &mut B)`.
  - Document that only one binding can fill the target.
- **Tests:** the Go Into cases.
- **README:** Guide, the Tests table, and a log entry.

### Q4. Port the remaining `maps` tests

- **Depends on:** Q1, Q2, Q3.
- **Goal:** every case in `maps/test/maps_test.go` and `maps/test/feature_test.go` passes (It, Out, Open,
  ToMap, FromMap, Invalid).
- **README:** the Tests table, and a log entry.

### Q5. `creates` by string key, and Go's type-name polymorphism

- **Goal:** Go creates instances from string keys (`creates.Key[T](h, "id")`, `#[creates]` methods with
  several keys). `api.GoPolymorphism` uses this to decode `@type` names, and `Scheduler.New` uses it for
  the api batch types.
- **Read first:**
  - Go: `creates/it.go`, `api/poly.go` (`Static`, `Dynamic`, `staticTypeMap`), `api/schedule.go`
    (`New`), `test/creates_test.go`.
  - Rust: `Creates` (`policy.rs`), `Composer::create`, the json registry (`api/json.rs`,
    `json::Feature::register`).
- **Steps:**
  1. `#[creates(key = "a", key = "b")]` on one method, and `Composer::create_key::<T>("id")`.
  2. When the json registry has no type for an `@type`, fall back to `create_key`, so handlers can supply
     types as in Go.
  3. Register Go's static names (`int`, `[]string`, ..) for Go wire compatibility.
  4. Add `Scheduler`'s `#[creates]` method for `api.ConcurrentBatch` and the other api types.
- **Tests:** port `creates_test.go`; decode a payload whose `@type` comes only from a `#[creates]`
  method; Go's primitive names round-trip.
- **README:** Guide → JSON, the cheat sheet (remove "lookup by name: TASKS.md S5"), Differences
  (`Scheduler.New`, type ids), the Tests table, and a log entry.

---

## X — Context (Go `context/context.go`, `graph.go`, `axis.go`, `context/lifestyle.go`)

### X1. State, end reasons, unwind, children and root

- **Goal:** Go's `State` (Active, Ending, Ended), `End(reason)`, `Unwind`, `UnwindToRoot`, `Children`,
  `HasChildren` and `Root`.
- **Read first:**
  - Go: `context/context.go`, and `context/test/context_test.go` (InitiallyActive, GetSelf,
    RootNoParent, GetRootContext, GetParentContext, NoChildrenByDefault, ChildrenAvailable, Handlers,
    End, EndChild, EndWhenDisposed, Unwind, UnwindRoot, Store).
  - Rust: `miruken/src/context.rs` (`Scope`: weak children, `root()`, `end`).
- **Steps:**
  - `Context::state() -> ContextState` (`#[non_exhaustive]` enum), `end_with(reason)`, and keep `end()`
    as `end_with(EndReason::Ended)`.
  - `EndReason` is an enum (`AlreadyEnded`, `Unwound`, `Disposed`, `Custom(Arc<dyn Any + Send + Sync>)`).
  - `unwind()` ends every child and returns self; `unwind_to_root()` does the same from the root.
  - `children()`, `has_children()`, `root()`.
- **Tests:** port the cases listed.
- **README:** Guide → Lifestyles and contexts, the Tests table, and a log entry.

### X2. Context observers

- **Depends on:** X1.
- **Goal:** Go's `Observe` with Ending, Ended, ChildEnding and ChildEnded observers.
- **Read first:** Go: `context/context.go` (`Observe`, the observer interfaces), context_test (Observe,
  StateEnding, StateEnded, ChildContextEnding, ChildContextEnded).
- **Design:**
  - `Context::observe(observer) -> Subscription`, where `Subscription` is a RAII guard that unsubscribes
    on drop (Go returns a `Disposable`).
  - `observer` implements `ContextObserver`, with default-empty `ending`, `ended`, `child_ending` and
    `child_ended` methods (`&self, ctx: &Context, reason: &EndReason`). Closures work too
    (`on_ending(|ctx, r| ..)`).
- **Tests:** port the cases listed.
- **README:** Guide, the Tests table, and a log entry.

### X3. Graph traversal

- **Goal:** Go's `Traversing` interface, `TraversingAxis`, pre-order, post-order, level-order and
  reverse-level-order traversal, the visitor that can stop early, and `TraversalCircularityError`.
- **Read first:** Go: `graph.go`, `test/graph_test.go`.
- **Design:**
  - `trait Traversing { fn parent(&self) -> Option<Self>; fn children(&self) -> Vec<Self>; }` with
    provided `traverse(axis, visitor)`.
  - `#[non_exhaustive] enum TraversingAxis` with all 13 Go axes.
  - The visitor is `FnMut(&T) -> ControlFlow<()>`.
  - `Error::TraversalCycle`.
  - Implement it for `Context`.
- **Tests:** port every `graph_test.go` test on a small test tree type.
- **README:** Guide, the Tests table, and a log entry.

### X4. Dispatch along an axis

- **Depends on:** X3, B1.
- **Goal:** Go's `Context.HandleAxis` and the `Axis(..)` builder: send a callback to the handlers and
  stored values of the contexts on an axis, not just self → ancestors.
- **Read first:**
  - Go: `axis.go`, `context/context.go` (`HandleAxis`), context_test (Traverse, AncestorsByDefault,
    Self, Root, Children, Siblings, ChildrenOrSelf, SiblingsOrSelf, Ancestors, AncestorsOrSelf,
    Descendants, DescendantsReverse, DescendantsOrSelf, DescendantsOrSelfReverse,
    AncestorsSiblingsOrSelf).
  - Rust: `Composer::handle`, `Scope::handlers`/`provide_stored`.
- **Steps:**
  1. Split scope dispatch so it can dispatch to *one* scope's own handlers and values.
  2. `Composer::axis(TraversingAxis)` (a layer) and `Context::handle_axis(axis, cb, greedy)` walk the
     axis, dispatching to each scope's own handlers. SelfOrAncestor stays the default.
  3. The root registry is consulted once at the end, as today.
- **Tests:** port the cases listed (Go counts handled results per axis).
- **README:** Guide, Differences, the feature map, the Tests table, and a log entry.

### X5. Contextual objects

- **Depends on:** X2.
- **Goal:** Go's `Contextual`/`ContextualBase`: an object bound to a context, notified when it changes,
  added to and removed from the context, and ended with it.
- **Read first:** Go: `context/context.go` (`ContextualBase`, `ChangeContext`, `EndContext`, the changing
  and changed observers), `context/lifestyle.go` (`Scoped` with `Contextual`), context_test
  `TestContextual`.
- **Design:** a `Contextual` struct to embed (interior mutability) with `context()`,
  `set_context(Option<Context>)` and `observe(..)`. A scoped binding that implements `Contextual` (via
  `implements(dyn Contextual)` or a macro option) is assigned its context on creation, as in Go.
- **Tests:** port `TestContextual` (every case listed there).
- **README:** Guide, the Tests table, and a log entry.

### X6. Deterministic disposal

- **Depends on:** X1.
- **Goal:** Go disposes scoped and rooted instances that implement `Disposable` when their context ends,
  and the context itself on `Dispose`. In the port, instances drop only when the last `Arc` goes, which
  is late or never when something holds them.
- **Read first:**
  - Go: `dispose.go`, `context/lifestyle.go` (disposal on end), context_test (EndWhenDisposed,
    DisposedWhenContextEnds).
  - Rust: the scoped cache in `context.rs`, README → Known limitations (the scoped-holds-context cycle).
- **Design:**
  - `trait Disposable: Send + Sync { fn dispose(&self); }`, declared with `#[handler(scoped,
    disposable)]`, which generates `implements(dyn Disposable)`.
  - On end, the context disposes its cached instances in reverse creation order, then clears the cache,
    which also breaks the self-reference cycle.
  - `Context` gets a `Drop`-free `dispose()` equal to `end_with(Disposed)`.
- **Tests:** disposal order; disposal on child end; a scoped instance holding its context is freed after
  `end`.
- **README:** Guide, Known limitations (remove the cycle note if fixed), the Tests table, and a log
  entry.

---

## Y — Lifestyles (Go `lifestyle.go`, `context/lifestyle.go`)

### Y1. Captive checks Go has and the port lacks

- **Goal:**
  - Go refuses a `rooted` instance that depends on a child's `scoped` instance.
  - `Lazy<T>` should not bypass the single/scoped captive check.

  Both are listed under README → Known limitations.
- **Read first:**
  - Go: `context/lifestyle.go` (`Rooted`, the captive error), context_test
    (RejectScopedDependencyInSingleton).
  - Rust: `Composer::single_ancestor`, `Error::Captive`, `Lazy` (`dependency.rs`).
- **Steps:** track the outermost lifestyle in the frame stack, so rooted counts as a captive holder of
  scoped values, and carry it into `Lazy` when created.
- **Tests:** a rooted holding a child's scoped instance fails; a single holding `Lazy<Scoped>` fails when
  forced.
- **README:** Known limitations (remove both), the Tests table, and a log entry.

### Y2. Custom lifestyles

- **Goal:** Go lifestyles are pluggable (`LifestyleProvider`, `LifestyleInit`): a lifestyle is a filter
  around the provider binding that decides whether to reuse an instance.
- **Read first:**
  - Go: `lifestyle.go`, `context/lifestyle.go` (`Scoped` as an example, `ErrScopeInactiveContext`).
  - Rust: `Lifestyle` (`binding.rs`), the instance caches in `composer.rs` and `context.rs`.
- **Design:**
  - `trait LifestyleProvider: Send + Sync + 'static { async fn get(&self, binding: &Binding, ctx:
    &HandleContext, create: ..) -> Result<Instance, Error>; }`, selected with
    `#[handler(lifestyle = MyLifestyle)]`.
  - Reimplement `single`, `scoped` and `rooted` on it if that stays simple. Otherwise keep the enum and
    add `Lifestyle::Custom`.
  - Add `Error::ScopeInactive` for a scoped resolution in an ended context.
- **Tests:** a per-thread or per-key custom lifestyle; scoped in an ended context fails with the new
  error.
- **README:** Guide → Lifestyles, the Tests table, and a log entry.

---

## F — Filters (Go `filter.go`)

### F1. Filter stages, filtered scopes and `Next` helpers

- **Goal:**
  - Go's stage constants (`FilterStage` 0, `Logging` 10, `Authorization` 30, `Validation` 50), used by
    the built-in filters.
  - `FilteredScope`: add and remove filters on a handler at runtime.
  - `Next.PipeComposer`: continue with another composer.
  - `Abort` and `Fail`.
- **Read first:**
  - Go: `filter.go`, `test/filter_test.go`.
  - Rust: `miruken/src/filter.rs`; the `order` values used by the logs, authorizes and validates
    filters.
- **Steps:**
  - `filter::stage::{LOGGING, AUTHORIZATION, VALIDATION}` constants, used by the built-in filters.
  - `Next::pipe_with(composer)`, `Next::abort()` (not handled), `Next::fail(e)`.
  - A handler holding a `FilterSet` (shared, mutable) that it exposes with `#[handler(filters_from =
    field)]`, so it can add and remove its filters at runtime.
- **Tests:** port the remaining `filter_test.go` cases (check which already exist in
  `miruken/tests/filters.rs`).
- **README:** Guide → Filters, the Tests table, and a log entry.

---

## E — Effects and batching (Go `effect/`, `batch.go`, `api/route.go`)

### E1. `effect::Async`, `effect::Group`, `effect::ensure`

- **Goal:** Go's effect helpers.
  - `Async` runs an effect without awaiting it.
  - `Group` bundles effects into one.
  - `Ensure` turns a value into an effect, or reports why it can't.
- **Read first:**
  - Go: `effect/async.go`, `effect/group.go`, `test/effect_test.go`.
  - Rust: `miruken/src/effect.rs`, `miruken/src/rt.rs` (the core is runtime-agnostic).
- **Design:**
  - `Async` needs a spawner. Resolve a `Spawn` handler from the composer (`trait Spawn { fn
    spawn(&self, fut: BoxFuture<'static, ()>); }`), with a tokio implementation behind the `tokio`
    feature (`Setup::install(rt::TokioSpawn)`).
  - Without one, `Async` fails with a clear error.
  - `Group` is `Effects::group([..])`.
- **Tests:** port `effect_test.go` (Single, Multiple, Error, ErrorAsync), and an `Async` effect observed
  after a yield.
- **README:** Differences (remove the `effect.Async`/`Group` row), Guide → Effects, the Tests table, and a
  log entry. Remove the item from "Decisions needed".

### E2. Batch completion results and `RouteReply`

- **Goal:**
  - Go's `Batch` returns each batcher's completion results.
  - The router's completion is a list of `RouteReply { uri, responses }`.
- **Read first:**
  - Go: `batch.go` (`Batch`, `BatchAsync`), `api/route.go` (`RouteReply`), `test/batch_test.go`,
    `api/test/route_test.go`.
  - Rust: `Composer::batch` (`batch.rs`), the `Batcher` trait, `api/route.rs`.
- **Steps:**
  - `Composer::batch_with_results(..) -> Result<(R, Vec<Instance>), Error>`, keeping `batch` as is.
  - `Batcher::complete` returns its results.
  - The router's batcher returns `Vec<RouteReply>`.
- **Tests:** the Go batch and route cases that assert on results.
- **README:** Differences (remove the batch-results rows), the Tests table, and a log entry.

---

## U — Setup and features (Go `setup/`)

### U1. Fallible features, feature closures and feature sets

- **Goal:** Go's `Feature.Install` returns an error (joined across features), `FeatureFunc` makes a
  function a feature, and `FeatureSet` groups features.
- **Read first:**
  - Go: `setup/feature.go`, `setup/builder.go` (`build`, `installGraph`), `setup/test/setup_test.go`
    ("Errors").
  - Rust: `Setup`, `Feature` (`setup.rs`), every `impl Feature for` (`grep -rn "Feature for"`).
- **Design:**
  - Keep `install(self, Setup) -> Setup` for chaining. Add `Setup::fail(err)`, which records an error.
  - `Setup::try_build() -> Result<Context, Error>` joins the errors (`Error::Multiple`). `build()` panics
    on them, documented under `# Panics`.
  - `impl<F: FnOnce(Setup) -> Setup> Feature for F` replaces `FeatureFunc`.
  - `Feature` for tuples and `Vec<Box<dyn DynFeature>>` replaces `FeatureSet`.
- **Tests:** an erroring feature; two errors joined; a closure feature; a tuple feature set.
- **README:** Guide, the Tests table, and a log entry.

### U2. Feature dependencies, install-once and overrides

- **Depends on:** U1.
- **Goal:** Go's `DependsOn` with level-order installation (so overrides can be applied in any order),
  and `Tag` (install once).
- **Read first:** Go: `setup/builder.go` (`installGraph`, `Tag`), `setup/test/setup_test.go` ("Installs
  once", "Installs Dependencies", "Overrides Dependencies").
- **Design:**
  - `Feature::depends_on(&self) -> Vec<Box<dyn DynFeature>>` (default empty).
  - `Setup::install` queues features, and `build` installs them breadth-first.
  - A feature is installed once per `Feature::tag()` (default: its `TypeId`), and the first one queued
    wins, as in Go.
  - Convert `miruken-http::Feature` (which installs json) and `jwt` (which falls back to a shared JWKS
    cache) to `depends_on`.
- **Tests:** the Go cases listed.
- **README:** Guide, the README log note on `jwt`/`DependsOn`, the Tests table, and a log entry.

### U3. After-install hooks and bootstrap

- **Depends on:** U1.
- **Goal:** Go's `AfterInstall(builder, handler)`, plus `Bootstrap`: `Startup` runs concurrently with a
  timeout, `Shutdown` runs in reverse order with a timeout when the root is disposed, and
  `ContextAsync()` waits for startup.
- **Read first:** Go: `setup/builder.go`, `setup/bootstrap.go`, `setup/test/setup_test.go` (Bootstrap,
  Startup Timeout, Shutdown Timeout).
- **Design:**
  - `Feature::after_install(&self, ctx: &Context) -> Result<(), Error>` (default no-op).
  - `trait Bootstrap: Send + Sync { async fn startup(&self, ctx: &Context) -> Result<(), Error>; async
    fn shutdown(&self) -> Result<(), Error>; }`, provided like any dependency.
  - `Setup::start().await -> Result<Context, Error>` resolves every `Bootstrap` and runs `startup` under
    `BootstrapOptions { startup_timeout, shutdown_timeout }`.
  - Shutdown runs on `Context::shutdown().await`, and on root end once X6 exists.
- **Tests:** the Go cases listed (use tokio's `time::pause` in the tests).
- **README:** Guide, the Tests table, and a log entry.

### U4. Excluding specs and observing bindings

- **Goal:** Go's `ExcludeSpecs(predicate)` (with `CombinePredicates`), and the `HandlerInfoObserver` /
  `BindingCreated` hooks that features such as openapi use to see every binding.
- **Read first:**
  - Go: `setup/builder.go`, `predicate.go`, `describe.go` (observers), `setup/test/setup_test.go`
    (Specs, ExcludeSpecs).
  - Rust: `Setup::discover`, `HandlerDescriptor`, `Binding`.
- **Steps:**
  - `Setup::exclude(|d: &HandlerDescriptor| ..)` (several combine with "or").
  - `Setup::observe(|d: &HandlerDescriptor| ..)`, run at `build` for every registered descriptor.
  - Make enough of `HandlerDescriptor`/`Binding` public and read-only (type name, bindings: policy, key,
    kind, metadata) to be useful.
- **Tests:** the Go cases listed; an observer counting bindings.
- **README:** Guide → Hand-written handlers and discovery, the Tests table, and a log entry.

---

## N — `api`, json and small types

### N1. Stash entries keyed by name

- **Goal:** Go's `StashPutKey`, `StashGetKey`, `StashGetOrPutKey`, `StashGetOrPutKeyFunc` and
  `StashDropKey`.
- **Read first:** Go: `api/stash.go`, `api/test/stash_test.go`. Rust: `miruken/src/api/stash.rs` (the
  private `get_key`/`put_key` already take a `Key`).
- **Steps:** add `put_key`, `get_key`, `get_or_put_key(_with)` and `remove_key` to `Stash`, taking `impl
  Into<Key>`.
- **Tests:** port the keyed cases of `stash_test.go`.
- **README:** Guide → api, the Tests table, and a log entry.

### N2. `Timespan`

- **Goal:** Go's `Timespan` (a duration formatted the .NET way), used on the wire by miruken services.
- **Read first:** Go: `timespan.go` and its uses.
- **Steps:** `Timespan(Duration)` with `Display`/`FromStr` in Go's format and serde as a string, behind
  the `json` feature if only json needs it.
- **Tests:** round-trip Go's formats.
- **README:** Guide → JSON, and a log entry.

### N3. Port the remaining `api` and json tests

- **Depends on:** E2, N1, Q5.
- **Goal:** every case in these files has a Rust equivalent, or a comment saying why it doesn't apply:
  - `api/test/*` (feature, message, route, schedule, stash);
  - `api/json/stdjson/test/*` (feature, mapper);
  - `cascade/test/cascade_test.go`.
- **README:** the Tests table, and a log entry.

---

## Package gaps: logs, security, validation

### L3. `logs`: a per-handler logger and verbosity

- **Goal:** Go's `logs` provides a logger per handler, named after its type, with a verbosity (`V(n)`)
  that the filter honours (`verbosity=N` in binding metadata).
- **Read first:**
  - Go: `logs/feature.go`, `logs/factory.go`, `logs/filter.go`, `logs/test/log_test.go`.
  - Rust: `miruken/src/logs.rs`.
- **Design:**
  - A `logs::Logger` dependency (a `tracing::Span` plus target named after the requesting handler, via
    the frame stack or D1) that handlers can take as a parameter.
  - Verbosity maps to `tracing` levels, set per binding with `#[meta(logs::Verbosity(2))]` (D3).
  - Keep the span filter.
- **Depends on:** D3.
- **Tests:** port the remaining `log_test.go` cases.
- **README:** Guide → Logging, Differences (the logs row), the Tests table, and a log entry.

### S10. `security`: principal parsing and principal metadata

- **Goal:** Go's `principal.Parse("role:admin")` and principals declared in tags (`InitWithTag`).
- **Read first:** Go: `security/principal/helper.go`, `security/principal/standard.go`,
  `security/test/subject_test.go`. Rust: `miruken/src/security.rs`.
- **Steps:**
  - `Principal` parsing: `"kind:name"` gives `Role`, `Group`, `User` and the other standard kinds;
    `parse_principals("a:b, c:d")`.
  - Use it in D3's `Required` metadata (`#[meta(Requires::parse("role:admin"))]`).
- **Depends on:** D3.
- **Tests:** the Go parse cases.
- **README:** Differences (remove the row), and a log entry.

### V3. Validation: outcome on the source, and self-validating types

- **Goal:**
  - Go writes the validation outcome back onto a message that accepts it (`SetValidationOutcome`).
  - `OpenValidator` validates any type implementing `ValidateMe`.
- **Read first:**
  - Go: `validates/` (`Outcome`, `SetValidationOutcome`, the open validator), `validates/test/validates_test.go`.
  - Rust: `miruken/src/validates.rs`.
- **Design:**
  - `trait ValidationAware { fn set_validation_outcome(&self, outcome: Outcome); }` (interior
    mutability). The validation filter calls it when the message declares `implements(dyn
    ValidationAware)` (A1's declaration).
  - `trait ValidateMe { fn validate(&self, v: &Validation); }` plus `Setup::validate_me::<T>()`, which
    registers the one-line validator the README describes today.
- **Depends on:** A1.
- **Tests:** the Go cases for both, and the remaining `validates_test.go` cases.
- **README:** Differences (remove both rows), "Decisions needed" (remove the item), the Tests table, and
  a log entry.

---

## W — HTTP (Go `api/http/httpsrv`, `auth`, `openapi`)

### W1. `serve(ctx, config)`

- **Goal:** Go's `httpsrv.ListenAndServe` and `Config` (address, timeouts, TLS if Go has it).
- **Read first:** Go: `api/http/httpsrv/config.go`. Rust: `miruken-http/src/lib.rs`, `server.rs`.
- **Steps:** `miruken_http::serve(ctx, ServerConfig { addr, .. }).await` builds the router, the request
  scope and auth from the installed features.
- **Tests:** serve on `127.0.0.1:0` and round-trip `/process`.
- **README:** Guide → HTTP, Differences, and a log entry.

### W2. HTTP handlers and middleware resolved through miruken

- **Goal:** Go's `httpsrv.H[T]`, `M[T]`, `Handler`, `Middleware`, `Use(..)` and `Pipe`: http handlers and
  middleware are resolved from the request's context, so they get injection and lifestyles.
- **Read first:**
  - Go: `api/http/httpsrv/handler.go`, `pipeline.go`, and `test/handler_test.go` and
    `test/pipeline_test.go`.
  - Rust: `miruken-http/src/scope.rs` (`RequestContext`).
- **Design:**
  - `trait HttpHandler: Send + Sync { async fn serve(&self, req: Request, ctx: &Context) ->
    Response; }` and `trait HttpMiddleware { async fn call(&self, req, ctx, next) -> Response; }`.
  - `miruken_http::handler::<T>()` gives an axum handler that resolves `T` per request.
  - `miruken_http::middleware::<M>()` gives a tower layer.
  - `use_(ctx, handler, [middleware..])` is Go's `Use`.
- **Tests:** port `handler_test.go` and `pipeline_test.go`.
- **README:** Guide → HTTP, Differences (the `H`/`M` row), the Tests table, and a log entry.

### W3. Content negotiation, `api::Content` and multipart over http

- **Depends on:** Q2.
- **Goal:** Go negotiates the response format from `Accept` and the request format from
  `Content-Type` through the maps formats. It accepts `api.Content` payloads and multipart bodies.
- **Read first:**
  - Go: `api/http/httpsrv/poly.go`, `api/http/router.go`, `api/multipart.go` (`MultipartMapper`),
    `test/poly_test.go`.
  - Rust: `miruken-http/src/server.rs` and `client.rs`, `api/content/multipart.rs`.
- **Steps:**
  1. Make `write_multipart`/`read_multipart` `#[maps]` bindings for the `multipart/*` formats (Q2).
  2. The server picks the decoder and encoder by format through `map_from`/`map_to`.
  3. The client sends multipart when the message is `Content`.
- **Tests:** the remaining `poly_test.go` cases (multipart, non-json `Accept`).
- **README:** Differences (the json-only row), the Tests table, and a log entry.

### W4. OpenAPI from bindings, servers, OAuth and a bundled UI

- **Depends on:** U4.
- **Goal:** Go builds the document from every handler binding (`BindingCreated`), with one operation per
  message at `/process/<name>`, `servers` from the request, `openapi.Config` (OAuth settings for Swagger
  UI, `ScopeMap`, `ExtraComponents`) and a bundled UI.
- **Read first:**
  - Go: `api/http/httpsrv/openapi/*.go`, `openapi/ui`, and `test/openapi_test.go` and
    `test/feature_test.go`.
  - Rust: `miruken-http/src/openapi.rs` (`ApiSchema`).
- **Design:**
  - Under the `openapi` feature, the macro records a schema function per binding whose input implements
    `schemars::JsonSchema`. Use autoref specialization so types without it are skipped, not rejected.
    `ApiSchema` collects them through `Setup::observe`.
  - `register` stays for types the macro can't see.
  - Add `servers` from the request's host and scheme, a `Config` with OAuth fields, and an optional
    `swagger-ui` feature that embeds the assets.
- **Tests:** port the Go openapi tests.
- **README:** Differences (the openapi rows), Known limitations (the "only registered messages" note),
  the Tests table, and a log entry.

---

## T — Test parity

### T1. Port the remaining core tests

- **Depends on:** R2, B6, D3, K2, A2, Q4, X6, Y2, F1, E2, U4.
- **Goal:** every case in `test/*_test.go` and `context/test/context_test.go` has a Rust equivalent, or a
  comment in the nearest Rust test file explaining why it can't apply.
  - The files: `handles_test.go`, `provides_test.go`, `creates_test.go`, `batch_test.go`,
    `filter_test.go`, `callback_test.go`, `constraint_test.go`, `graph_test.go`, `options_test.go`,
    `result_test.go`, `feature_test.go`.
  - `runtime_test.go` is reflection only and out of scope.
- **Steps:** list the Go cases (`grep -oE 'suite.Run\("[^"]+"'`), match them to Rust tests, and port the
  gaps.
- **README:** the Tests table, and a log entry listing every case marked not applicable, with its reason.

### T2. Port the remaining package tests

- **Depends on:** N3, L3, S10, V3, W2, W3, W4, U2, U3.
- **Goal:** the same for:
  - `config/koanf`, `logs`, `security/*`, `validates/*`;
  - `api/http/httpsrv/*` (auth, openapi, feature, handler, pipeline, poly);
  - `setup/test/*`, `provides/test/for_test.go`, `maps/test/*`.
- **README:** the Tests table, and a log entry.

### T3. Reconcile the feature map

- **Depends on:** T1, T2.
- **Goal:** every row of `GO_FEATURE_MAP.md` is ✅, or ➖ with the reason Rust can't or needn't port it.
  Update the summary, the README **Status** and **Differences** to match, and remove the "Decisions
  needed" items the tasks resolved.

---

## M — Matching Go's behaviour

An audit after T3 ran the same small program against both libraries and compared Go's exported functions with
the port. It found behaviour the tests ported from Go don't cover. Each async step below takes 100 ms. The port's
results for M8 and M9 come from its code and tests, not from that program:

| Scenario | Go | Port | Task |
|---|---|---|---|
| a handler returns `cascade.Publish(x)`, and nothing handles `x` | succeeds | `Failed(NotHandled)` | M1 |
| two async commands in one cascade | 106 ms | 208 ms | M3 |
| a handler with two async dependencies | 101 ms | 209 ms | M5 |
| `command_all` reaching two async handlers | 101 ms | 209 ms | M7 |
| `effect.Async` around an effect that fails | the call waits, then fails | the call succeeds | M8 |
| `validates.Groups("G")` or `("*")`, with validators in `G` and in no group | only `G`'s run | both run | M9 |

**How Go overlaps async work.** Go calls each handler, dependency or effect in order. A synchronous one finishes
there and then, and can stop the loop. An asynchronous one returns a promise, and the loop goes on to the next.
The promises are awaited together at the end (`promise.All`). The same rule in Rust is: **poll each future once,
in order; go on to the next if it is pending; then await the pending ones together**. M3 adds one helper for it,
and M5 to M7 use it. Nothing is spawned: the futures share the current task, as `rt::join_all` and
`effect::Group` do, so the core stays independent of a runtime.

Do these before optimizing: M3 to M7 change how dispatch waits, and benchmarks taken before them measure
something else.

### M1. A cascaded publish that nothing handles succeeds

- **Goal:** `Effects::publish` behaves like `ctx.publish`: it reaches every handler, and having none is fine.
- **Read first:**
  - Go: `cascade/intents.go` (`Publish` sends through `api.Publish`), `api/message.go` (`Publish` ignores a
    `NotHandledError`).
  - Rust: `miruken/src/effect.rs` (`Effects::publish`, `Cascade`, `Cascaded`, `apply`), `miruken/src/api.rs`
    (`Composer::publish`).
- **Problem:** `Effects::publish` builds `Cascade::new().greedy().command(event)`. A greedy command with no handler
  is `NotHandled`, which `apply` turns into `Error::Failed`.
- **Design:**
  - Add `Cascade::publish(event)`, sent with `Composer::publish`. `Effects::publish` uses it.
  - Delivery is chosen per message, so one `Cascade` can hold commands and events.
  - Leave `Cascade::greedy()` as it is: it ports Go's `Cascade.Greedy` (`CommandAll`), which does fail when
    nothing handles the command.
- **Tests:** in `miruken/tests/effects.rs`:
  - a published event with no handler succeeds;
  - a handler of the event that fails still fails the call;
  - a command and `greedy()` with no handler still fail;
  - `publish` with `with_handler` goes through that composer.
- **README:** Guide → Effects and cascades (only a *command* that nothing handles is a hard error), the Tests
  table, and a log entry.

### M2. `Cascade::with_constraint`

- **Goal:** Go's `Cascade.WithConstraints`: the cascaded messages are sent with constraints.
- **Read first:**
  - Go: `effect.go` (`Cascade.WithConstraints`, `Apply`).
  - Rust: `miruken/src/effect.rs` (`Cascade`), `Composer::with_constraint` (`miruken/src/composer.rs`),
    `miruken/src/constraint.rs`.
- **Depends on:** M1.
- **Design:** `Cascade::with_constraint(impl Constraint)`, which can be called several times. `apply` adds each one to
  the composer it sends through, the one from `with_handler` included.
- **Tests:** in `miruken/tests/effects.rs`: a constrained cascade reaches only the matching handler; two constraints
  combine; it works with `with_handler`; the constraints don't reach the handlers' own nested calls.
- **README:** Guide → Effects and cascades, the Tests table, and a log entry.

### M3. Effects and cascaded messages overlap

- **Goal:** the effects of one result, and the messages of one `Cascade`, overlap as Go's do.
- **Read first:**
  - Go: `describe.go` (`processEffects`), `effect.go` (`Cascade.Apply`), `cascade/intents.go` (`Messages.Apply`).
  - Rust: `miruken/src/effect.rs` (`apply`, `Cascade::apply`, `Group`), `miruken/src/rt.rs`.
- **Depends on:** M1.
- **Design:**
  - Add a `pub(crate)` helper to `rt.rs` for the rule above. It takes futures in order and a test for "stop
    here", doesn't start the futures after one that is ready and stops, and returns the results in order.
    M5 to M7 reuse it.
  - A ready failure stops later effects from starting. Those already started are finished, not dropped, and then
    the first failure in order is returned, as `Group` does.
  - Keep turning soft errors into `Error::Failed`.
- **Tests:**
  - Unit tests of the helper in `rt.rs`: order of results, a ready stop, a stop after pending futures.
  - In `miruken/tests/tokio.rs`: two effects, and two cascaded commands, that each wait on one
    `tokio::sync::Barrier` of 2, inside a `tokio::time::timeout`. They finish only if they overlap. Don't
    assert on elapsed time.
  - In `miruken/tests/effects.rs`: synchronous effects still run in order, and a failing one stops the next.
- **README:** Guide → Effects and cascades ("Effects run in order" becomes the rule above; say what `Group` still
  adds), Internals, the Tests table, and a log entry.

### M4. Cycle detection across overlapping resolutions

- **Goal:** two overlapping resolutions that each build a cached instance the other needs fail with `Error::Cycle`
  instead of waiting forever.
- **Why first:** today, cycles are found on one resolution chain (`Frame`). When a handler's dependencies resolve one
  after the other, a cycle `A → B → A` is always on one chain. Once they overlap (M5), `A` can hold its cell while
  it waits for `B`'s, and `B` the reverse, on two chains. That would turn an error into a deadlock.
  This also fixes the cross-task `single` deadlock listed under "Decisions needed".
- **Read first:**
  - Rust: `miruken/src/binding.rs` (`invoke`: the cell lock of `single`, `scoped` and `rooted`), `miruken/src/rt.rs`
    (the cell), `Frame` and the cycle check in `miruken/src/composer.rs`, README → Known limitations.
- **Design:**
  - Keep a graph of waits shared by a root context and its children. A node is a cell being built. There is an
    edge from `x` to `y` while the construction of `x` waits for `y`'s lock.
  - `x` is the nearest enclosing frame that holds a cell, so `Frame` must carry its cell's identity. A resolution with
    no such frame can wait without adding an edge.
  - Before waiting on a contended lock, add the edge. If it closes a loop, return `Error::Cycle` and don't wait. An
    uncontended lock adds nothing, so a cached instance costs no more than today.
  - Remove the edge with a guard, so that a cancelled wait removes it too.
  - Never hold the graph's mutex across an `.await`.
- **Tests:** in `miruken/tests/tokio.rs`, each inside a timeout:
  - two tasks that build `A → B` and `B → A` at the same time: neither hangs, and at least one gets `Error::Cycle`;
  - the same for `scoped`;
  - a diamond (`A → C`, `B → C`, overlapping) builds `C` once and succeeds;
  - a cancelled wait leaves no edge: the next resolution succeeds.
- **README:** Known limitations (remove the deadlock), Guide → Async (singles under concurrency), Internals, the Tests
  table, and a log entry. Remove the item from "Decisions needed" below.

### M5. Dependencies of a method overlap

- **Goal:** the dependencies of a handler method, constructor or `#[init]` resolve together, as Go's do.
- **Read first:**
  - Go: `funcbind.go` (`resolveArgs`).
  - Rust: `miruken-macros/src/lib.rs` (the code pushed to `args.resolve`, and its three uses: methods, `#[init]`,
    constructors), `miruken/src/dependency.rs`.
- **Depends on:** M3, M4.
- **Design:**
  - The macro now emits one `let arg = <T as Dependency>::resolve(..).await?;` per parameter. Emit the futures
    instead, and await them together through a hidden `__private` function or macro built on M3's rule.
  - The dependencies have different types, so M3's helper can't take them as they are. Either box each future to
    `()`, storing into a slot, or add a small tuple version.
  - When several fail, report the first in parameter order.
  - Keep today's code for no or one dependency: it has nothing to overlap. `&HandleContext`, attachments, keys
    and the `&mut` target don't await, and stay as they are.
  - The generated futures must stay `Send`, and errors must keep pointing at the parameter (`quote_spanned!`).
- **Tests:**
  - In `miruken/tests/tokio.rs`: two async providers that wait on one `Barrier` of 2, for a method, a
    constructor and an `#[init]`.
  - The first failure in parameter order; a dependency with `#[resolver]` next to an ordinary one.
  - The cycle tests in `miruken/tests/provides.rs` still pass, and one more: a handler that needs both `A` and
    `B`, where `A → B → A`, fails with `Error::Cycle` and doesn't hang.
  - `miruken/tests/ui` output is unchanged, or updated on purpose.
- **README:** Guide → Dependency injection and Async, Internals → How `#[handler]` generates code, the Tests table,
  and a log entry.

### M6. Greedy dispatch: results apart from the callback

- **Goal:** a refactor with no change in behaviour. Each handler of a greedy call gets its own place for results, so
  that M7 can run them together. Today every handler gets the same `&mut Callback`, which allows one at a time.
- **Read first:**
  - Go: `callback.go` (`AddResult` reserves a position for a promise's result).
  - Rust: `miruken/src/callback.rs` (`Callback`, `receive`, `into_results`), and every loop that stops on
    `is_stop() || (is_handled() && !greedy)`: `composer.rs` (`dispatch_instances` and the scope and ancestor
    loops), `setup.rs` (`Registry::handle`, `Registry::infer` and the loop over bindings), `binding.rs`
    (`dispatch_bindings`).
- **Design:**
  - `Callback::fork()` gives a callback with the same policy, key, input, constraints, groups, attachment and
    target, and no results. `merge(fork)` appends a fork's results. Forks are merged in dispatch order, so
    `request_all` and `resolve_all` keep their order.
  - The `map_into` target is still handed out once: forks share it.
  - Use forks for greedy calls only. A non-greedy call keeps the one callback and allocates nothing more.
  - A raw `Handler` gets a fork too. Check that one reading `result_count()` still makes sense, and document it.
- **Tests:** the existing tests pass unchanged. Add unit tests for `fork` and `merge`, and a greedy call mixing raw,
  context and inferred handlers that checks the order of results.
- **README:** Internals → How a callback is handled, and a log entry.

### M7. Greedy calls and `map_all` overlap

- **Goal:** the async handlers of `command_all`, `request_all`, `resolve_all`, `broadcast`, `notify` and `publish`
  overlap, and so do the elements of `map_all`.
- **Read first:**
  - Go: `describe.go` (`Dispatch`), `callback.go` (`Result`), `maps/it.go` (`All`).
  - Rust: the loops listed in M6, and `Composer::map_all`.
- **Depends on:** M3, M4, M6.
- **Design:**
  - Use M3's helper in each greedy loop. A handler that is ready and stops (`HANDLED_AND_STOP`, a failure) keeps
    later ones from starting, as today. One that stops after being pending can't: later handlers have started.
    Go does the same: there, a second handler runs although the first one's promise is later rejected.
  - Handlers that have started are finished, and then the results are combined in order with `HandleResult::or`.
  - **Non-greedy calls stay one at a time.** Go counts a pending handler as handled and never tries the next one. The
    port can fall through once it knows the answer. Keep that, and record it in Differences.
  - In `map_all`, results keep the order of the sources. Go overlaps the elements too, but then panics (`index out of
    range`) when a mapper returns a promise: port the intent, and record the bug in Differences.
- **Tests:**
  - In `miruken/tests/tokio.rs`, with a `Barrier` of 2: two handlers of `command_all`, two providers of
    `resolve_all`, handlers in two contexts, two instances of one inferred type, two elements of `map_all`.
  - A synchronous stop keeps later handlers from starting; a stop after an await doesn't.
  - A failure after an await fails the call, after the other handlers finish.
  - The greedy tests in `results.rs`, `request_all.rs`, `batch.rs` and `axis.rs` still pass.
- **README:** Guide → Handlers and policies and Async, Differences, the Tests table, and a log entry. Say that handlers
  of one greedy call may now interleave at their `.await`s, since **this is a visible change**.

### M8. `effect::Async` is waited for, as in Go

- **Goal:** a call waits for its `Async` effects and fails when they do. Running an effect in the background stays
  available under a name of its own.
- **Read first:**
  - Go: `effect/async.go`, `describe.go` (`processEffects` awaits the effect's promise).
  - Rust: `miruken/src/effect.rs` (`Async`), `miruken/src/rt.rs` (`Spawn`).
- **Depends on:** M3.
- **Design:**
  - Rename today's `Async` to `effect::Detached`, with its `on_error`, its detached context and `Error::NoSpawner`
    unchanged.
  - The new `effect::Async` runs its effect on the `Spawn` service and awaits it, through a oneshot channel. Its
    failure fails the call, so it has no `on_error`. A spawned effect that panics, or is dropped by its
    runtime, is an error and not a hang.
  - Because of M3, other effects go on while it runs. What it adds over a plain effect is another thread for work that
    blocks, as Go's goroutine does. Say so in its docs.
- **Tests:** in `miruken/tests/effects.rs`: today's `async_effects_*` tests move to `Detached`; `Async` finishes before
  the call does, fails it, reports a panic, and needs a spawner. One on `TokioSpawn` in `tokio.rs`.
- **README:** Guide → Effects and cascades, Differences (the `effect.Async` row), the mentions of `effect::Async` under
  Known limitations, the Tests table, and a log entry. **This is a breaking change:** uses of `Async` become
  `Detached`.

### M9. Validation groups exclude validators without a group

- **Goal:** a validation that asks for groups runs only the validators in those groups, as in Go.
- **Read first:**
  - Go: `constraint.go` (`constraintFilter.Next`: a callback with constraints rejects a binding with none),
    `validates/it.go` (`Group.Satisfies`).
  - Rust: `constraint::Group` and the matching rules (`miruken/src/constraint.rs`), `Callback::group`,
    `miruken/src/validates.rs`, the two adapters in `miruken/src/validates/`.
- **Design:**
  - A callback with groups doesn't match a binding without a `Group`. `"*"` means every group, so it leaves out
    validators without one too: Go does, checked by running it.
  - The rule belongs to the groups of any callback, so it holds for custom policies (`#[policy(P, group = "..")]`).
  - The `validator` and `garde` adapters are raw handlers, which no binding rule reaches. They have no group, so they
    must skip callbacks that have any. Go's adapters don't run then either.
  - A type's own `ValidateMe` has no group, and is skipped as well.
  - A validation without groups is unchanged.
- **Tests:** in `miruken/tests/validates.rs`: validators in a group, in another and in none, validated without groups,
  with one and with `"*"`; a custom policy. One test per adapter. Update the tests that relied on the old rule, such as
  `validate_me_sees_the_groups`.
- **README:** Guide → Validation (the groups, and "it has no group, so it always runs" for the adapters), Differences
  (remove the `validates.Group` row), the Tests table, and a log entry. **This is a breaking change:** to run the
  ungrouped validators as well, validate twice.

### M10. Best-effort requests without an answer

- **Goal:** a request that may go unanswered, without an error to match on. Go's `BestEffort` request returns a zero
  value and no error. Rust has no zero value for every type, so the answer is an `Option`.
- **Read first:**
  - Go: `semantics.go` (`callSemantics.Handle`), `test/handles_test.go` (Execute/BestEffort).
  - Rust: `Composer::request` and `best_effort` (`miruken/src/composer.rs`), `send` (`miruken/src/api.rs`),
    `Error::is_soft`.
- **Design:**
  - `Composer::request_optional::<R>(&req) -> Result<Option<R>, Error>`, and `send_optional` next to `send`.
  - It is `None` when nothing handles the request, or when it is handled without a value. Other failures stay errors,
    as under `best_effort()`.
  - It needs no `best_effort()` layer. `request` and `send` are unchanged, and still fail with `Error::NoResponse`
    under one.
- **Tests:** in `miruken/tests/builders.rs` and `api.rs`: an answer, no handler, a handler without a value, a failure, an
  answer of the wrong type. Port Execute/BestEffort with it.
- **README:** Guide → Per-call builders, Differences (the `BestEffort` row), the Tests table, and a log entry.

### M11. Translated validation messages

- **Goal:** Go's `playvalidator.Installer.UseTranslator`: an application chooses the language or wording of the
  adapters' messages.
- **Read first:**
  - Go: `validates/play/feature.go` (`UseTranslator`), `validates/play/validator.go` (`translateErrors`).
  - Rust: `miruken/src/validates/validator.rs` (`add_errors`), `miruken/src/validates/garde.rs`.
- **Design:**
  - `validator`: a trait `Translator { fn translate(&self, field: &str, error: &ValidationError) -> Option<String>; }`.
    The error has the rule's `code` and `params`. `None` keeps the error's own message, or its code.
  - `garde`: its errors are finished text, so translation happens while validating. It has its own hook,
    `garde::i18n::with_i18n(impl I18n, || value.validate())`, so take an `I18n` rather than inventing a trait. Check how
    to share one between calls, since `with_i18n` takes it by value.
  - `register::<T>().translated_by(t)` sets it for a type. Also resolve a shared one from the composer, as Go does, so
    that a layer (`ctx.with_shared(..)`) can pick the language of one request. The type's own comes first.
  - No new dependency: which translation library to use is the application's choice.
- **Tests:** in `validates_validator.rs` and `validates_garde.rs`: a translated message, an untranslated rule, nested and
  list paths, a per-call translator, none installed.
- **README:** Guide → Validation, Differences (the adapters' row), the Tests table, and a log entry.

### M12. Reconcile the feature map again

- **Depends on:** M1 to M11.
- **Goal:** every row of `GO_FEATURE_MAP.md` is ✅ or ➖ again, and its claims were checked by running both libraries.
- **Steps:**
  - Run each scenario of the table at the top of this section against Go and the port, and put both results in the log
    entry. Keep the programs out of the repository.
  - Check that the README's Differences lists every ✅ row whose behaviour differs on purpose.
  - Send a message from a Go client to the port's server, and the reverse, with a result, a validation error and a
    `ConcurrentBatch`. So far the wire format was only compared by reading and with Rust on both ends. If Go can't
    be run, say so in the log entry.
- **README:** **Status**, **Differences** and Possible next steps, and a log entry.

### Found by M12

M12 ran about 60 more cases against both libraries, and sent messages between a Go and a Rust process over http. M1 to
M11 hold. These don't match yet. "Registered" lists handlers in the order they were given to `Setup`:

| Scenario | Go | Port | Task |
|---|---|---|---|
| `command(&Made)`; registered: an `any`, a trait and a concrete handler | concrete | `any` | M13 |
| the same with `command_all` | concrete, trait, `any` | `any`, trait, concrete | M13 |
| the same three as methods of one handler | concrete | `any` | M13 |
| `resolve::<Sq>()`; registered: an open provider, one of `dyn Shape`, one of `Sq` | the one of `Sq` | the open one | M13 |
| `resolve::<dyn Shape>()`; registered: an open provider, one of `Sq`, one of `dyn Shape` | the one of `dyn Shape` | the open one | M13 |
| `map::<String>(&Made)`; registered: a mapper of `any`, one of `Made` | the one of `Made` | the one of `any` | M13 |
| `command_all`; a type registered before an instance | instance, type | type, instance | M14 |
| `command_all` on the root; a registered type and an added handler | type, added | added, type | M14 |
| the same on a child, with a handler added to each | child's, type, root's | child's, root's, type | M14 |
| `resolve::<Sq>()` on the root; a stored `Sq` and a provider | the provider | the stored one | M14 |
| a Go client sends a struct with a nil slice (`"Players":null`) | decoded as empty | 400, `invalid type: null, expected a sequence` | M15 |
| the body of an answer without a value | `{"payload":null}` | `{}` | M15 |
| a client receives a `[]any` of registered types | typed elements | `Vec<serde_json::Value>` | M16 |

### M13. The most specific binding answers first

- **Goal:** among the registered handlers, the binding closest to the callback's key comes first, as in Go: the exact
  type, then traits, then `any`. Registration order only decides between equals.
- **Why it matters:** a catch-all (`&dyn Any`, `#[provides(any)]`, a mapper of `&dyn Any`) registered early, by a feature
  say, hides every specific handler of a call that isn't greedy. In Go the order of `Specs` can't cause that.
- **Read first:**
  - Go: `policy.go` (`policyInfo.insert`, `reduce`), `Less` in `contravar.go`, `covar.go` and `bivar.go`, `infer.go`
    (`NewInferenceHandler` merges the bindings of all the specs into one ordered list).
  - Rust: `Registry::candidates`, `dispatch_type` and `handle` (`miruken/src/setup.rs`), `dispatch_bindings`
    (`miruken/src/binding.rs`), `Upcasts::related` (`miruken/src/upcast.rs`), `Key::accepts` (`miruken/src/key.rs`).
- **Design:**
  - Rank a candidate by how it matched: 0 for the exact key, 1 for a declared upcast, 2 for `Key::Any`. For a
    `Key::Pair`, compare source and target: a pair with an `Any` part comes after one without. Sort type entries by
    `(rank, entry, binding)`. `candidates` already knows which list a slot came from.
  - Slots are now grouped by entry. A type with an exact and an `any` method can be split by another type's trait method,
    so group by runs. Inference must still happen once per type and dispatch (Go's `inferenceGuard`), where its first
    binding stands, and then offers the callback to all the matching methods of that type, in rank order.
  - `dispatch_bindings` follows the same order for one handler, so for instances and handlers added to a context too.
    Separate instances keep their order between them: Go doesn't sort `Handlers(..)`.
  - Declared upcasts aren't transitive, so two traits are equals here even when one extends the other. Go puts the
    sub-interface first. Either compare them through the declared upcasts or record it in Differences.
  - String keys: the exact name, then `any`. Raw handlers have no key: keep them at their registered position among
    the instances.
  - An exact match with nothing else to try must cost no more than today.
- **Tests:** in `miruken/tests/variance.rs`, `provides.rs`, `maps.rs` and `inference.rs`: the M13 rows above, each with the
  registration order reversed as well; equals keep registration order; a transient with two matching methods is still
  built once; a specific handler that returns `None` falls through to the trait one; filters, constraints and groups
  still apply. Change `command_all_reaches_concrete_and_trait_handlers_in_registration_order` and the index tests of
  `inference.rs`, which assert the old order.
- **README:** Guide → Handlers and policies, Variance and Open providers, Internals → How a callback is handled (steps 2 and
  3), the Tests table, and a log entry. **This is a visible change.** Check the http status codes: an application's
  `#[maps(to = "http:status-code")]` on `&Error` overrides the built-in one by registration order, which must still work.

### M14. Instances before types, and the root's own order

- **Goal:** two more parts of Go's order. Instances given to `Setup` come before its types, and a root context offers a
  callback to what `Setup` registered before the values stored in it and the handlers added to it.
- **Read first:**
  - Go: `setup/builder.go` (`build`: "Context overrides"), `context/context.go` (`New`, `Store`, `Handle`), `build.go`
    (`MutableHandlers.Handle`, `InsertHandlers`).
  - Rust: `Composer::handle_context`, `handle_contexts`, `handle_ancestors` and `handle_ancestors_checked`
    (`miruken/src/composer.rs`), `Registry::handle` (`miruken/src/setup.rs`), `HandlerList` and `insert_handler`.
- **Depends on:** M13.
- **Design:**
  - `Registry::handle` visits the entries of instances, then those of types.
  - In Go the registered handlers are the first of the root's own list. So for a child: its own stored values and
    handlers, its parent's, .., then at the root the registry, then the root's. The stash still comes first.
  - `insert_handler(0, h)` on the root puts `h` before the registry, and `insert_handler(1, h)` right after it, as in Go. It
    is the way to override a registered handler from a context that exists already; `ctx.with(..)`, `with_handler` and
    a child context do it for one call or scope. `ctx.handlers()` must stay consistent with these indexes.
  - Go keeps stored values and added handlers in one list, in the order they were added. The port offers a context's
    stored values before its added handlers. Do the same as Go, or record it in Differences.
  - The captive checks depend on who answered, not on the order: keep `Error::Captive` as it is. Along another axis
    the registry is still consulted once, after the contexts (Differences has the reason).
- **Tests:** in `miruken/tests/context.rs`, `scoped.rs` and `builders.rs`: the M14 rows above; `insert_handler` at 0 and 1; a
  child's stored value still overrides a provider; a root value that nothing provides is still found; `ctx.store` with a
  `single` that needs it. Expect to update tests that store a value over a provider on the root.
- **README:** Guide → Lifestyles and contexts, Internals → How a callback is handled, the Tests table, and a log entry.
  **This is a breaking change** for code that stores a value on the root to replace a registered provider: use
  `Setup::with`, `insert_handler(0, ..)` or a child context.

### M15. Json from Go: `null`, nil payloads and html escaping

- **Goal:** a Go client's messages decode without surprises, and the port can write what Go writes.
- **Read first:**
  - Go: `api/json/stdjson/message.go`, `mapper.go` (`Options.EscapeHTML`).
  - Rust: `miruken/src/api/json.rs` (`Json`, `Options`, the two places that write `{"payload": ..}`, `decode_poly`).
- **Design:**
  - Go writes a nil slice or map as `null`. `#[serde(default)]` covers a missing field but not `null`, so a `Vec` field
    fails. Add `json::null_default`, for `#[serde(default, deserialize_with = "json::null_default")]`, which turns `null`
    into `T::default()`. It must be opt-in per field: dropping every `null` would lose those of `Option<Option<T>>` and
    `json::Any`. Document it where the Guide covers talking to Go.
  - A message whose payload is `()` is written as `{"payload":null}`. It is `{}` today. Reading accepts both, as now.
  - `Json::escape_html(bool)`, off by default, writes `<`, `>`, `&`, U+2028 and U+2029 as `\u00xx` escapes, through a
    `serde_json::ser::Formatter`. Go escapes unless told not to. Both decode alike, so record the default in Differences.
- **Tests:** in `miruken/tests/json.rs`: the helper with `null`, a missing field and a value, for a `Vec`, a map and a
  `String`; escaping, with indentation and camel case. In `miruken-http/tests/server.rs`: a body copied from Go with
  `"Players":null`, and the body of a command's answer.
- **README:** Guide → JSON and HTTP, Differences, the Tests table, and a log entry.

### M16. Typed elements of a `[]any` message

- **Goal:** a message or answer that is a `[]any` gives its receiver typed elements, as in Go.
- **Read first:**
  - Go: `api/json/stdjson/poly.go` (`typeContainer.UnmarshalJSON`).
  - Rust: `miruken/src/api/json.rs`: the registry entries of `"[]interface {}"` ("the last one decodes it"), `Any`,
    `decode_many`, `Json::decode_slice_many_any`.
- **Problem:** a handler may answer with a `Vec<json::Any>`, and it is written as Go writes it. On the way back,
  `[]interface {}` decodes as a `Vec<serde_json::Value>`. `send_routed` then returns elements that only the caller can
  decode, by going back to json. The types are in the message, next to each element.
- **Design:** decode `[]interface {}` as a `Vec<json::Any>`. An element without a type stays an untyped `Value` inside its
  `Any`. Keep writing both types. Check what `decode_slice_any` should return for a plain, unwrapped array: the
  README says a `Value`, and that can stay.
- **Tests:** in `miruken/tests/json.rs` and `miruken-http/tests/poly.rs`: an answer with two registered types, a number and a
  `null`, through `send_routed`; the same inside a `ConcurrentBatch`; a message that is itself a `Vec<json::Any>`.
- **README:** Guide → JSON (nested polymorphism), Differences (the `[]any` row), the Tests table, and a log entry.
  **This is a breaking change** for callers that take the `Vec<Value>`.

### M17. Call a function with resolved arguments

- **Goal:** Go's `miruken.MakeCaller`: call any function, passing some arguments and resolving the others.
- **Read first:**
  - Go: `call.go`; its two uses are `api/http/httpsrv/handler.go` and `pipeline.go`.
  - Rust: `miruken/src/dependency.rs` (`Dependency`, `DepSpec`), `rt::both` (`miruken/src/rt.rs`), `Inject` in
    `miruken-http/src/handler.rs`, which covers http handlers only.
- **Design:** `ctx.call(|a: Arc<A>, b: Option<Arc<B>>| async move { .. }).await`, through a trait implemented by macro for
  `Fn`s of up to 8 `Dependency` arguments that return a future. A closure captures the arguments that Go passes first, so
  they need no parameter. Dependencies overlap by M3's rule, and a failure names the parameter's position. Attributes
  can't apply to closure parameters, so keyed and named dependencies stay with handlers.
- **Tests:** in a new `miruken/tests/call.rs`: none, one and several dependencies, an optional one, a missing one, a captured
  argument, layers (`ctx.with(v).call(..)`), and that the future is `Send`.
- **README:** Guide → Dependency injection, the Go → Rust cheat sheet, the Tests table, and a log entry.

### M18. Reconcile the feature map a third time

- **Depends on:** M13 to M17.
- **Goal:** every row of `GO_FEATURE_MAP.md` is ✅ or ➖.
- **Steps:**
  - Run the rows of the "Found by M12" table against both libraries again, and put the results in the log entry.
    Keep the programs out of the repository.
  - Repeat the http exchange of M12, with a Go client and server, a nil slice and a `[]any` included.
  - M12 did not run Go for authentication, OpenAPI, JWT and JWKS, configuration and logging. Those rows rest on ported
    tests. Try at least a bearer token and a basic login between the two over http.
- **README:** **Status**, **Differences** and Possible next steps, and a log entry.

---

## Decisions needed (not tasks)

These came up but need a decision from the project owner before anyone works on them. Don't pick them
up autonomously.

- **Panicking constructors vs `Result`:** `Routed::new` (empty route), `Routes::schemes` (no schemes) and
  validation paths like `Players[]` panic on programming errors, as Go does. Should they also get
  fallible `try_*` variants?
- **Return-shape detection through type aliases:** the macro recognizes `Option`/`Result`/`Effects` by how
  they're written. A trait-based approach needs specialization, which stable Rust lacks; autoref tricks
  might cover some cases. This is research, not a 30-minute task.
- **`#![warn(missing_docs)]`:** desirable for a published crate, but it means documenting every public
  item, which is more than 30 minutes. It could be split per module if wanted.
