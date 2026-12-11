# miruken-go → miruken-rs feature map

Every package of miruken-go is mapped below to its counterpart in this port.

**Legend:**
- ✅ ported: the behaviour is equivalent, though the API shape may differ.
- ⚠️ partial: part of the feature is ported, or it is replaced by something that covers fewer cases.
- ❌ missing: not ported.
- ➖ not applicable: the feature exists only because Go lacks something Rust has, such as reflection, promises or `Result`.

For each partial or missing item, the notes say what is missing and why.

Paths in the Rust column are relative to `miruken/src/` unless they name the `miruken-http` crate.

---

## 1. Core: handlers, policies, callbacks

| Go | Rust | Status | Notes |
|---|---|---|---|
| `Handler` interface, `ToHandler` | `Handler` trait (raw), `#[handler]` types (`Describe`) | ✅ | |
| `HandleContext` (a handler sees the callback, greedy, composer) | `Composer` parameter; a `&T` attachment; `key: &Key` for open providers | ⚠️ | Handler methods can't see `greedy` or the callback object itself. A private filter is used where this is needed (the http router). |
| `NotHandledError`, `RejectedError`, `CanceledError` | `Error::NotHandled`, `Error::Unresolved`, `Error::ContextEnded`, .. (one `Error` enum) | ✅ | errors are values of one enum, not separate types |
| `HandleResult` (`Handled`, `NotHandled`, `Stop`, `And`/`Or`/`Then`/`Otherwise` combinators) | `Outcome` + `HandleResult` (internal) | ⚠️ | Used internally. The fluent combinators aren't public API, because ordinary Rust control flow replaces them. |
| `Policy`, `PolicyDispatch`, `DispatchPolicy` | `Policy` trait, `#[policy(..)]`, `PolicyRef` | ✅ | |
| `CovariantPolicy`, `ContravariantPolicy`, `BivariantPolicy` | `Variance::{Covariant, Contravariant, Bivariant}` | ⚠️ | Variance only chooses which part of the key to match. Matching is exact (TypeId or name). Go's assignability, interface contravariance and covariance, and implied resolution aren't ported, because Rust can't test assignability at runtime. Workarounds: `implements(dyn Trait)`, `Arc<dyn Trait>`, `&dyn Any`, open providers. |
| `Callback`, `CallbackBase`, `CallbackBuilder`, results (`ReceiveResult`, `SetResult`, `AcceptResult`) | `Callback` (crate-internal builder), `Composer::handle(cb)` | ⚠️ | You can't write your own callback types. Custom *policies* cover the use cases. |
| `CallbackGuard` (reentry) | the composer's frame stack (cycle detection, `Error::Cycle`) | ✅ | |
| `Trampoline` | none | ➖ | internal Go plumbing |
| `Composition`, `CompositionScope` | none | ➖ | no composite handlers; the context chain replaces them |
| `Resolves` callback | `Registry::infer` | ✅ | internal (see inference) |
| `Key` / `DiKey` | `Key` (`of::<T>()`, `name`, `Pair`, `Any`) | ✅ | |
| `Timespan` (.NET-style durations in json) | none | ❌ | Nothing in the port needed it. Use `std::time::Duration` with serde helpers. |
| `Predicate`, `CombinePredicates` | none | ❌ | It was only used by `ExcludeSpecs`, which isn't ported. |

## 2. Policies: `handles`, `provides`, `creates`, `maps`

| Go | Rust | Status | Notes |
|---|---|---|---|
| `handles.It`, `handles.Command/Request` | `#[handles]`, `composer.command(&c)`, `composer.request::<R>(&r)` | ✅ | |
| `handles.CommandAll` | `composer.command_all(&c)` | ✅ | |
| `handles.RequestAll[T]` | none | ❌ | A greedy request that collects every handler's result has no API. You can use `command_all` with effects, or a custom policy. |
| `provides.It`, `provides.Type/Key/All` | `#[provides]`, `resolve`, `require`, `resolve_key`, `resolve_all` | ✅ | |
| `provides.Single`, `context.Scoped`, `context.Rooted` | `#[handler(single \| scoped \| rooted)]`, `#[provides(single)]` | ✅ | |
| `provides.Explicit` | `Callback::explicit` (internal) | ⚠️ | Only inference uses it. |
| Implied resolution (an instance answering for its own type and its interfaces) | its own type only | ⚠️ | See variance. |
| `creates.It`, `creates.New/Key/All` | `#[creates]`, `composer.create::<T>()`, `policy::<Creates>().resolve_all/resolve_key` | ✅ | |
| `maps.It`, `maps.Out[T]` | `#[maps]`, `composer.map::<R>(&v)` | ✅ | |
| `maps.To(format, params)` | `composer.map_to::<R>(&v, "format")` | ⚠️ | No `params` map on a format. |
| `maps.From(format)` (the reverse direction), `maps.Format` with `Direction`/`FlipDirection` | none | ❌ | Formats are only a target key (`(source, "format")`). Decoding *from* a format is done by typed APIs instead (for example `Json::decode`). |
| `maps.Into[T]` (map into an existing target) | none | ❌ | Rust maps return new values. In-place mapping would need `&mut` through shared handlers. |
| `maps.All[T]` | none | ❌ | There is no greedy map that returns every result. |
| `maps.Key[T]` | `policy::<Maps>().request_to(&v, key)` | ✅ | |

## 3. Bindings, arguments, constructors

| Go | Rust | Status | Notes |
|---|---|---|---|
| Method bindings discovered by reflection | `#[handler]` + role attributes, checked at compile time | ✅ | |
| Function bindings (`FuncBinder`, `NewFuncBinding`) | role attributes on free functions (`#[handles] fn f(..)`) | ✅ | The function becomes a type, so it isn't callable directly; call it as `f::f(..)`. |
| `Constructor(...)`, `NoConstructor()`, `Init(...)` | `#[constructor]`, `#[handler(no_constructor)]`, `#[init]` | ✅ | |
| Required dependency | `Arc<T>` | ✅ | |
| `args.Optional` | `Option<Arc<T>>` | ✅ | |
| Slice dependency | `Vec<Arc<T>>` | ✅ | |
| `args.Strict` | `#[strict]` | ✅ | |
| `args.Key` | `#[key("..")]` | ✅ | |
| Named constraint | `#[named("..")]`, `#[provides(named = "..")]`, `resolve_named` | ✅ | |
| `DependencyResolver` + struct-tag metadata | `#[resolver(R)]` + `#[meta(expr)]`, `DepSpec::metadata::<M>()` | ✅ | |
| `*promise.Promise[T]` dependency | `Lazy<T>` | ✅ | resolved on demand, not a promise |
| `miruken.Handler` / `*context.Context` dependency | `Composer` / `Context` | ✅ | |
| `CallbackArg` (the callback as an argument) | `&T` attachment, `key: &Key` | ⚠️ | There's no general access to the callback object. |
| `args.FromOptions` | none | ❌ | The options system isn't ported (see §6). |
| `UnresolvedArgError` | `Error::Unresolved { dependency, reason }` | ✅ | |
| `Async` binding flag | `async fn` | ➖ | |
| `BindingGroup`, `BindingReducer`, `BindingParser`, `HandlerInfoObserver`, `HandlerInfoFactory` | none (the macro builds descriptors) | ➖ | compile-time code generation replaces the runtime parsers |

## 4. Constraints

| Go | Rust | Status | Notes |
|---|---|---|---|
| `Named` | `named` | ✅ | |
| Group constraint (validation groups) | `group` | ✅ | |
| `Constraint`, `ConstraintProvider`, `ConstraintSource`, `Metadata` constraints, custom constraints, `constraint.First` | none | ⚠️ | Only `named` (required by the callback) and `group` (required by the binding) exist. Add more when a use appears. |
| `authorizes.Access(h, action, "fast")` (constraints on authorization) | none | ❌ | same reason |

## 5. Filters

| Go | Rust | Status | Notes |
|---|---|---|---|
| `Filter`, `FilterProvider`, `Next` | `Filter`, `FilterSpec`, `Next::pipe` | ✅ | |
| Handler, method and global filters; `Order`; `Required` | `#[handler(filters(..))]`, method `filters(..)`, `Setup::filter`, ordering, `required` | ✅ | |
| `SkipFilters` | `skip_filters` | ✅ | |
| `ProvideFilters` / `AddFilters` / `UseFilters` / `RemoveFilters` / `RemoveAllFilters` applied per call through `BuildUp` | none | ❌ | Filters can't be added or removed per call, because there are no builders (see §6). |
| `Pipe`, `PipeAwait`, `PipeComposer` (run any function through a filter pipeline) | none | ❌ | Filters only run around handler bindings. |
| `Abort`, `Fail` helpers | return `Err(..)` / an `Outcome` from the filter | ✅ | |
| `FilterOptions` | none | ❌ | It's part of the options system. |

## 6. Builders, options, semantics (`build.go`, `options.go`, `semantics.go`, `provider.go`)

| Go | Rust | Status | Notes |
|---|---|---|---|
| `Builder`, `BuilderFunc`, `BuildUp(h, builders...)`, `ComposeBuilders`, `PipeBuilders` | none | ❌ | The port has no handler decoration. Values are stored in the context (`ctx.store`) or stashed instead. |
| `With(values...)` / `NewProvider` | `ctx.store(v)`, `ctx.stash().put(v)` | ⚠️ | These are per context or per stash, not per call. |
| `Options`, `GetOptions`, `MergeOptions`, `FromOptions` | none | ❌ | The modules that used options use stored values instead: `HttpOptions`, `AuthorizeOptions`, and `ModuleOptions` via the stash. |
| `CallbackSemantics`: `BestEffort`, `Broadcast`, `Notify` | `command_all` (greedy); publish is greedy and best-effort internally | ⚠️ | There's no general `BestEffort` or `Notify` call option. |
| `AddHandlers` / `AppendHandlers` / `InsertHandlers` / `RemoveHandlers` / `ResetHandlers` / `MutableHandlers` | `ctx.add_handler(h)` / `add_shared_handler(arc)` | ⚠️ | You can only add, one instance at a time, to a context. There's no removing, inserting before, or composite handler lists. |
| `Reentrant`, `SuppressDispatch` | none | ❌ | It's tied to builders. |
| `CanInfer`, `CanBatch`, `CanFilter`, `CanDispatch` callback opt-outs | none (internal checks) | ➖ | There are no semantic or option callbacks to opt out. |

## 7. Setup and features (`setup` package)

| Go | Rust | Status | Notes |
|---|---|---|---|
| `setup.New(..)`, `Builder` | `Setup::new()` | ✅ | |
| `Specs(..)` | `.handler::<T>()` | ✅ | |
| `go:generate miruken` (`cmd/miruken`) | `.discover()` (`discover` feature, link-time `inventory`) | ✅ | |
| `Handlers(..)` | `.instance(h)`, `.shared(arc)`, `.raw(h)` | ✅ | |
| `Filters(..)` | `.filter::<F>()`, `.filter_spec(..)` | ✅ | |
| `WithoutInference()` | `.without_inference()` | ✅ | |
| `Context()` | `.build()` | ✅ | It can't fail. |
| `Feature`, `Install(*Builder) error` | `Feature` trait: `install(self, Setup) -> Setup` | ⚠️ | There's no error return. |
| `FeatureFunc` | none | ❌ | You write a small struct instead. |
| `DependsOn()` + level-order `installGraph` | a feature calls `setup.install(dep)` itself | ⚠️ | Dependencies install in call order, so they can't be overridden afterwards. |
| `FeatureSet(..)` | none | ❌ | |
| `Tag(tag)` (install once) | none | ❌ | Only `handler::<T>()` skips duplicate types. A feature installed twice registers twice. |
| `AfterInstall(*Builder, Handler)` | none | ❌ | No hook runs after the context is built. |
| `Bootstrap` (`Startup`/`Shutdown`, `Options{StartupTimeout, ShutdownTimeout}`), `ContextAsync()` | none | ❌ | There are no startup or shutdown hooks. Run them yourself after `build()`. |
| `ExcludeSpecs(..)` | none | ❌ | Exclude a type by not registering it. |
| `Parsers`, `Observers`, `Factory` | none | ➖ | The macro builds descriptors. |
| `With(..)`, `Options(..)`, `Builders(..)` on the builder | none | ❌ | See §6. |

## 8. Inference (`infer.go`)

| Go | Rust | Status | Notes |
|---|---|---|---|
| `inferenceHandler`: resolve the handler type (greedy, explicit) and dispatch to each instance | `Registry::infer`, bindings indexed by policy and key | ✅ | |
| Once per handler type per dispatch (`inferenceGuard`) | first matching binding infers; the rest are skipped | ✅ | |
| Constructors linked directly | `Source::Construct` | ✅ | |

## 9. Context (`context` package, `graph.go`, `axis.go`)

| Go | Rust | Status | Notes |
|---|---|---|---|
| `context.New`, `NewChild`, `Parent` | `Setup::build()`, `ctx.child()`, `ctx.parent()` | ✅ | |
| `Store` | `ctx.store(v)`, `store_shared(arc)` | ✅ | |
| `AddHandlers` on a context | `add_handler`, `add_shared_handler` | ✅ | Visible to the context and its descendants. |
| `End(reason)`, `Dispose`, `State` | `ctx.end()`, `ctx.is_ended()` | ⚠️ | There's no end *reason* and no `State` enum. Ending cascades to children. |
| `Children`, `HasChildren`, `Root` | none (internally `Scope` keeps weak children and a crate-private `root()`) | ❌ | Not exposed. Nothing needed it. |
| `Unwind`, `UnwindToRoot` | none | ❌ | |
| `Observe` + `Ending`/`Ended`/`ChildEnding`/`ChildEnded`/`Changing`/`Changed` observers | none | ❌ | There are no context lifecycle events. `Drop` covers cleanup of scoped instances. |
| `Contextual`, `ContextualBase`, `ChangeContext` | none | ❌ | There are no objects bound to a swappable context. |
| `TraversingAxis` (Self, Root, Child, Sibling, Ancestor, Descendant, DescendantReverse, SelfOrChild, SelfOrSibling, SelfOrAncestor, SelfOrDescendant, SelfOrDescendantReverse, SelfSiblingOrAncestor) | fixed self → ancestors → root registry | ❌ | Dispatch always follows SelfOrAncestor. Porting the others would need public `children()`/`root()`, `Context::handle_axis(..)` that dispatches only to each scope's own handlers, and an axis option on composer calls. |
| `HandleAxis`, `Axis(..)` builder, `HandlerAxis` | none | ❌ | same |
| `Traversing`, `Traverse`, `TraversePreOrder` / `PostOrder` / `LevelOrder` / `ReverseLevelOrder`, `TraversalVisitor`, `TraversalCircularityError` | none | ❌ | same |
| `Disposable` (disposed when the context ends) | `Drop` when the last `Arc` is released | ⚠️ | Not deterministic if something else still holds the instance. A scoped instance that holds its own `Context` makes a cycle until `end()` is called. |

## 10. Lifestyles (`lifestyle.go`)

| Go | Rust | Status | Notes |
|---|---|---|---|
| Transient, `Single`, `Scoped`, `Rooted` | `Lifestyle::{Transient, Single, Scoped, Rooted}` | ✅ | |
| Captive checks | a `single` can't capture `scoped` (`Error::Captive`) | ⚠️ | A `rooted` instance capturing a child's `scoped` instance isn't rejected (Go rejects it). `Lazy<T>` skips the check. |
| Custom lifestyles (`LifestyleProvider`, `LifestyleInit`) | fixed enum | ❌ | There's no extension point. Nothing needed one. |

## 11. Effects and cascades (`effect.go`, `effect`, `cascade`)

| Go | Rust | Status | Notes |
|---|---|---|---|
| Multiple returns `(T, *cascade.Messages)`; `Effect`, `MakeEffect` | `Effects<T>` (`.command`, `.publish`, `.commands`, `.effect`) | ✅ | |
| `cascade.Post/Publish`, `Messages`, `WithHandler`, `Greedy` | `Cascade::new().command(..)`, `.greedy()`, `.with_handler(..)` | ✅ | |
| `effect.Async`, `effect.Group`, `effect.Ensure` | none | ❌ | Effects already run in order and are awaited. |

## 12. Batching (`batch.go`)

| Go | Rust | Status | Notes |
|---|---|---|---|
| `Batch`, `BatchAsync`, `BatchTag`, `GetBatch`, `CompleteBatch`, `NoBatch`, `CanBatch` | `batch`, tags, batchers that are also handlers, `Deferred<T>` | ✅ | |
| `Batch` returning batcher completion results (`RouteReply` lists) | `batch` returns the closure's value | ⚠️ | This is deliberately simpler and typed. |

## 13. Async (`promise`, `either`)

| Go | Rust | Status | Notes |
|---|---|---|---|
| `promise.Promise[T]` (`Then`, `Catch`, `All`, `Race`, `Delay`, `Defer`, ..) | `async fn` / `Future`; `Deferred<T>` for batching | ➖ | native async |
| Transparent value-or-promise results | always `async` | ➖ | |
| `either.Monad`, `Left`/`Right`, `Fold`, .. | `Result<T, Error>` | ➖ | |

## 14. Validation (`validates`, `validates/go`, `validates/play`)

| Go | Rust | Status | Notes |
|---|---|---|---|
| `validates.It`, `Outcome`, groups, `Required` filter, output validation | `#[validates]`, `Validation`, `Outcome`, `group = ".."`, `filter()`, `filter_output()` | ✅ | |
| `SetValidationOutcome` on the source | the outcome is returned or carried in `Error::Validation` | ⚠️ | Sources are shared references. |
| `OpenValidator` finding `ValidateMe` by reflection | a one-line validator per self-validating type | ⚠️ | Traits can't be detected at runtime. |
| `validates/go` (govalidator) | `validates::validator` (the `validator` crate) | ✅ | registered per type |
| `validates/play` (play-validator, `WithRules`, `Validate1..9`) | `validates::garde` (the `garde` crate) | ✅ | |

## 15. `api`: messaging, stash, scheduling, routing, polymorphism, content

| Go | Rust | Status | Notes |
|---|---|---|---|
| `api.Post/Send/Publish(h, m)` | `ctx.post/send/publish(&m)`, `*_message` variants | ✅ | Methods instead of free functions. |
| `Message`, `Published`, `Late` | `Message`, `Published`, `json` `Late` | ✅ | |
| Stash: `StashPut/Get/Drop/GetOrPut[Func]`, keyed variants | `ctx.stash().put/get/hide/remove/get_or_put/get_or_put_with` | ⚠️ | The `*Key` variants keyed by name (`StashPutKey`, `StashGetKey`, ..) aren't public; the stash is keyed by type. |
| `Scheduler`, `ConcurrentBatch`, `SequentialBatch`, `ScheduledResult` | `Scheduler`, concurrent/sequential scheduling, `ScheduledResult` | ✅ | |
| `Scheduler.New` | none | ❌ | It belongs with `http`. |
| `Routed`, `RouteTo`, `Routes` filter, `PassThroughRouter` | `Routed::new`, `send_routed`, `Routes::scheme(s)`, `PassThroughRouter` | ✅ | |
| `RouteReply`, `RouteBatch` replies | none | ⚠️ | Batches return the closure's value. |
| `Surrogate`, `GoPolymorphism` (`Static`/`Dynamic` type info), `TypeFieldInfo`, `UnknownTypeIdError` | json registry ids (`json::Feature::register`), `std::any::type_name` fallback, `@type` | ⚠️ | There's no reflection. Type ids must be registered. |
| `Content`, `Part`, `PartContainer`, part builders, `ParseMediaType`/`FormatMediaType` | `Content` trait, `Part`/`PartContainer` structs, builders returning `Result` | ✅ | `content` feature |
| `MultipartMapper` | `write_multipart` / `read_multipart` | ⚠️ | These are functions, not `#[maps]` to `io.Reader`/`io.Writer`. The whole body is read into memory. A non-json main part stays as bytes. |

## 16. JSON (`api/json`, `api/json/stdjson`)

| Go | Rust | Status | Notes |
|---|---|---|---|
| `stdjson` mapper, `Options`, `CamelCase` | `Json::new(&h)`, `.polymorphic()`, `.camel_case()` | ✅ | `json` feature |
| `maps.Out[[]byte](h, v, api.ToJson)` / options via `BuildUp` | `json::to_vec(&h, &v)` / per-call `Json` options | ✅ | |
| Polymorphic `any` fields, interface-typed fields | `json::Any`, `Poly<T>`, `Poly<dyn Trait>` with `Feature::implements(cast)` | ⚠️ | Nested values ignore `#[maps]` overrides (serde gets no context), and they only work through `Json` and the api codec. |
| Surrogates (`SurrogateMapper`, `MessageSurrogate`, `Either`, error/outcome/concurrent/sequential/scheduled replacements) | surrogates in `api::json` | ✅ | Go-compatible wire format. |
| nil slices as `null` | empty `Vec`s as `[]` | ⚠️ | |
| decoding `[]any` into typed elements | `Json::decode_slice_many_any` → `Vec<Instance>` | ✅ | |

## 17. Logging (`logs`)

| Go | Rust | Status | Notes |
|---|---|---|---|
| `logs.Feature(logr.Logger)`, a logger per handler named after its type, `Verbosity`, `SetVerbosity` | `logs::Feature`: a `tracing` span per handled callback, `.level(..)` | ⚠️ | No logger is injected. Handlers use the `tracing` macros, and their events nest in the span. That is the idiomatic Rust replacement. |
| `NewContextLogger`, `Factory` | none | ➖ | `tracing` carries the context |

## 18. Configuration (`config`, `config/koanf`)

| Go | Rust | Status | Notes |
|---|---|---|---|
| `config.Load` with `path` / `flat` tags | `Load<T>` + `#[meta(config::Path(..))]` / `#[meta(config::Flat)]` | ✅ | `config` feature |
| `Provider.Unmarshal` | `Provider::get(path, flat)` → `serde_json::Value` | ✅ | |
| `Validate() error` by reflection | `Settings::validate` per type | ⚠️ | |
| A missing path unmarshals to a zero value | `null` → `Error::Config` unless `Option<T>` | ⚠️ | serde has no zero values |
| `config/koanf` | `config::ConfigRsProvider` (`config-rs` feature) | ✅ | |

## 19. Security (`security`, `principal`, `authorizes`, `login`, `password`, `jwt`, `jwks`)

| Go | Rust | Status | Notes |
|---|---|---|---|
| `Subject`, `NewSubject(WithPrincipals/WithCredentials)`, add/remove | `Subject::new().with_principal(..)`, `&self` mutators | ✅ | `security` feature |
| `principal.All/Any/First/Find` | `has_all`, `has_any`, `first::<T>()`, `find` | ✅ | |
| `principal.Parse`, `InitWithTag` | none | ❌ | There are no struct tags. |
| `authorizes.It`, `Access`, `Required` filter, `AccessDeniedError` | `#[policy(Authorizes)]`, `ctx.authorize(&action)`, `Required::principals([..])`, `Error::AccessDenied` | ✅ | |
| `authorizes.Required` reading principals from binding metadata | principals on the filter instance | ⚠️ | There's no binding metadata. |
| Authorization constraints | none | ❌ | See §4. |
| `login.Context`, `NewFlow`, `Module`, `ModuleEntry`, `Login`/`Logout` | `login::Context::new(flow)` (returns `Result`), `Module` trait, `async login/logout` | ✅ | |
| `login/callback` `Name`/`Password` handlers | `NameCallback`/`PasswordCallback` commands, `NameHandler`/`PasswordHandler` | ✅ | |
| `security/password` | `password` module, constant-time `Credentials` | ✅ | |
| `security/jwt` | `jwt` module (`jwt` feature); groups parsed as `Group`; `scp` or `scope` | ✅ | Differences are listed in the README. |
| `security/jwt/jwks` (keyfunc) | `jwks::JwksCache` (`jwks` feature, `reqwest`) | ✅ | Needs a tokio runtime. |

## 20. HTTP (`api/http`, `httpsrv`, `auth`, `openapi`) → `miruken-http` crate

| Go | Rust | Status | Notes |
|---|---|---|---|
| `http.Router`, `Policy`, `PolicyFunc`, `Pipeline`, `Client`, `BasicAuth`, `Format` | client router for `http(s)` routes, `HttpPolicy`, `WithClient` | ✅ | |
| `http.Options` via `BuildUp` | `HttpOptions` stored in the context | ⚠️ | There's no options system. |
| `httpsrv.PolyHandler` (`/process`, `/publish`) | `miruken_http::router(ctx)` (axum) | ✅ | `/publish` really publishes; Go treats it as process, which looks like a bug. |
| `StatusCodeMapper` per error type | one `#[maps(key = "http:status-code")]` on `&Error` | ✅ | |
| `httpsrv.H[..]`, `M[..]`, `Handler`, `Middleware`, `Use(..)` (resolve http handlers and middleware through miruken) | `request_scope(ctx)` layer + `RequestContext` extractor | ⚠️ | axum handlers are plain functions. Middleware comes from tower and axum, not miruken. |
| `ListenAndServe`, `Config` | none | ❌ | Use axum or tokio directly. |
| Response format negotiated from `Accept`; `api.Content` and multipart bodies | json only | ⚠️ | Only json has a mapper so far. |
| `auth.Authentication`, `Basic`/`Bearer` (+`InRealm`), `WithFlow`, `WithFlowAlias`, `Required` | `auth` module with realms and flows, 401/403 | ✅ | A challenge is sent per configured scheme. |
| `openapi.Feature`: documents from every handler binding, one per Go module, `/process/<name>` operations | `ApiSchema::register::<Req, Res>(id)`, one OpenAPI 3.1 document, `oneOf` messages | ⚠️ | There's no reflection over bindings, so messages are listed explicitly and schemas come from `schemars`. A message that isn't registered isn't documented. |
| `openapi.Config` (OAuth for Swagger UI), `ScopeMap`, `ExtraComponents`, `servers` from the request | `docs_router(ctx)`: `/openapi.json`, `/docs` (Swagger UI from a CDN) | ⚠️ | There are no OAuth settings and no `servers`. The UI isn't bundled. |

---

## Summary of gaps

The gaps with real behaviour behind them, in rough order of impact:

1. **Context graph and axes.** These Go features aren't ported:
   - `TraversingAxis`, `HandleAxis`, the `Axis` builder
   - `Children`/`Root`, traversals
   - observers, `Unwind`, end reasons and `State`

   Dispatch is fixed to self → ancestors.
2. **Builders and options.** These aren't ported:
   - `BuildUp`, `With`, `Options`/`FromOptions`
   - per-call filters (`UseFilters`/`RemoveFilters`)
   - `Pipe`/`PipeAwait`
   - `BestEffort`/`Notify` semantics
   - `Reentrant`, `SuppressDispatch`

   Stored context values and stash entries are the workaround.
3. **Variance and implied resolution.** Matching is exact. Interface covariance and contravariance must be declared (`implements(dyn Trait)`).
4. **Setup lifecycle.** These aren't ported:
   - `Bootstrap` startup and shutdown hooks, and `ContextAsync`
   - `DependsOn` graph ordering, `FeatureSet`, `Tag` dedup
   - `AfterInstall`, `ExcludeSpecs`
5. **Maps directions.** `maps.From`, `maps.Into` (map into an existing target), `maps.All` and format params aren't ported.
6. **Smaller items:**
   - `RequestAll`
   - custom lifestyles
   - general constraints (metadata and qualifiers)
   - keyed stash entries
   - `Timespan`
   - `effect.Async`/`Group`
   - `ListenAndServe`
   - `Accept` negotiation and multipart bodies over http
   - OpenAPI OAuth and `servers`

These aren't needed in Rust (➖):
- promises and `either` (async and `Result`)
- reflection-based parsers and observers (the macros)
- `Trampoline`, `Composition`, `Resolves` (internal plumbing replaced by the registry)
- `cmd/miruken` code generation (`discover`)
