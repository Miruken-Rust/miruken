# miruken-go → miruken-rs feature map

Every package of miruken-go is mapped below to its counterpart in this port.

**Legend:**
- ✅ ported: the behaviour is equivalent, though the API shape may differ.
- ⚠️ partly ported: something is missing or behaves differently. The notes name the task in `TASKS.md` that closes it.
- ➖ not applicable: Rust can't express it, or has no need for it because of something Go lacks, such as `Result` or native `async`. The notes say which.

Paths in the Rust column are relative to `miruken/src/` unless they name the `miruken-http` crate. The **Source** column links to the file and line that implement the row (relative to the repo root); rows without a Rust counterpart show —.

---

## 1. Core: handlers, policies, callbacks

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `Handler` interface, `ToHandler` | `Handler` trait (raw), `#[handler]` types (`Describe`) | ✅ | | [`composer.rs`](miruken/src/composer.rs#L60)<br>[`binding.rs`](miruken/src/binding.rs#L904) |
| `HandleContext` (a handler sees the callback, greedy, composer) | `&HandleContext<'_>` parameter (`callback()`, `key()`, `policy()`, `greedy()`, `binding()`, `handler()`, `composer()`), the same type filters get | ✅ | Accessor methods instead of public fields. The http router reads `greedy()` from it. | [`filter.rs`](miruken/src/filter.rs#L134)<br>[`binding.rs`](miruken/src/binding.rs#L377)<br>[`macros`](miruken-macros/src/lib.rs#L1102) |
| `NotHandledError`, `RejectedError`, `CanceledError` | `Error::NotHandled`, `Error::Unresolved`, `Error::ContextEnded`, .. (one `Error` enum) | ✅ | errors are values of one enum, not separate types | [`error.rs`](miruken/src/error.rs#L8) |
| `HandleResult` (`Handled`, `NotHandled`, `Stop`, `And`/`Or`/`Then`/`Otherwise` combinators) | `HandleResult` (`HANDLED`, `HANDLED_AND_STOP`, `NOT_HANDLED`, `NOT_HANDLED_AND_STOP`, `or`/`and`/`then`/`otherwise`..), `Outcome::Stop`, `Error::Multiple` | ✅ | Constants instead of package variables, closures for `HandleResultBlock`. Every dispatch loop stops on `is_stop() \|\| (is_handled() && !greedy)`. | [`error.rs`](miruken/src/error.rs#L308)<br>[`callback.rs`](miruken/src/callback.rs#L11) |
| `Policy`, `PolicyDispatch`, `DispatchPolicy` | `Policy` trait, `#[policy(..)]`, `PolicyRef` | ✅ | | [`policy.rs`](miruken/src/policy.rs#L53)<br>[`macros`](miruken-macros/src/lib.rs#L616) |
| `CovariantPolicy`, `ContravariantPolicy`, `BivariantPolicy` (`MatchesKey` by assignability) | `Variance::{Covariant, Contravariant, Bivariant}`; assignability through declared `Upcast`s (`#[derive(Implements)]`, `Setup::implements`, `Setup::assignable(upcast!(..))`) | ✅ | Rust can't test assignability at runtime, so each concrete type → trait object is declared once per `Setup`. `&dyn Trait` handlers receive declared messages; providers of declared types answer the trait. Not transitive; bivariant `maps` pairs match exactly. The most specific binding comes first (exact, trait, `any`), as in Go; two traits are equals. | [`upcast.rs`](miruken/src/upcast.rs)<br>[`binding.rs`](miruken/src/binding.rs) |
| `Callback`, `CallbackBase`, `CallbackBuilder`, results (`ReceiveResult`, `SetResult`, `AcceptResult`) | `Callback::builder(policy, key)` → `CallbackBuilder` (`input`, `many`, `named`, `group`, `attach`), `result::<T>()`, `results_of::<T>()`, `result_count()`, `respond`, `receive`; `Composer::handle(&mut cb, greedy)` | ✅ | One `Callback` type keyed by policy: custom policies stand in for custom callback types. Results are finished values, since async handlers are awaited during dispatch. | [`callback.rs`](miruken/src/callback.rs#L76)<br>[`callback.rs`](miruken/src/callback.rs#L492)<br>[`composer.rs`](miruken/src/composer.rs#L214) |
| `CallbackGuard` (reentry) | the composer's frame stack (cycle detection, `Error::Cycle`) | ✅ | Cycles across tasks, between cached instances waiting for each other, are found too. | [`composer.rs`](miruken/src/composer.rs#L125) |
| `Trampoline` | none | ➖ | internal Go plumbing | — |
| `Composition`, `CompositionScope` | none | ➖ | no composite handlers; the context chain replaces them | — |
| `Resolves` callback | `Registry::infer` | ✅ | internal (see inference) | [`setup.rs`](miruken/src/setup.rs#L564) |
| `Key` / `DiKey` | `Key` (`of::<T>()`, `name`, `Pair`, `Any`) | ✅ | | [`key.rs`](miruken/src/key.rs#L13) |
| `Timespan` (a duration formatted with a time layout) | `Timespan(Duration)`: `Display`, `FromStr`, serde as a string (`json` feature) | ✅ | Go's one use is the `logs` layout `15:04:05.000000`, the default here; `{:.N}` sets the fraction digits. Other layouts aren't supported. Days go in front (`1.02:00:00.000000`) where Go's clock wraps. | [`timespan.rs`](miruken/src/timespan.rs) |
| `Predicate`, `CombinePredicates` | closures given to `Setup::exclude(..)`, which combine with "or" | ✅ | Only `ExcludeSpecs` uses them. | [`setup.rs`](miruken/src/setup.rs#L208) |

## 2. Policies: `handles`, `provides`, `creates`, `maps`

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `handles.It`, `handles.Command/Request` | `#[handles]`, `composer.command(&c)`, `composer.request::<R>(&r)` | ✅ | | [`composer.rs`](miruken/src/composer.rs#L589)<br>[`macros`](miruken-macros/src/lib.rs#L726) |
| `handles.CommandAll` | `composer.command_all(&c)` | ✅ | Async handlers overlap, as in Go. | [`composer.rs`](miruken/src/composer.rs#L600) |
| `handles.RequestAll[T]` / `ExecuteAll` | `composer.request_all::<R>(&r)`, `policy::<P>().request_all::<R>(&v)` | ✅ | Like Go, nothing handling it is `NotHandled`; handlers answering without a value add nothing. Async handlers overlap. | [`composer.rs`](miruken/src/composer.rs#L655)<br>[`composer.rs`](miruken/src/composer.rs#L1283) |
| `provides.It`, `provides.Type/Key/All` | `#[provides]`, `resolve`, `require`, `resolve_key`, `resolve_all` | ✅ | Async providers of `resolve_all` overlap. | [`composer.rs`](miruken/src/composer.rs#L813)<br>[`composer.rs`](miruken/src/composer.rs#L865) |
| `provides.Single`, `context.Scoped`, `context.Rooted` | `#[handler(single \| scoped \| rooted)]`, `#[provides(single)]` | ✅ | | [`binding.rs`](miruken/src/binding.rs#L34) |
| `provides.Explicit` | `Callback::explicit` (internal) | ✅ | Only inference uses it, as in Go; stored and layered values still answer for their declared traits. | [`callback.rs`](miruken/src/callback.rs#L87) |
| Implied resolution (an instance answering for its own type and its interfaces) | registered instances through `implements`; stored (`Context::store`) and layered (`with`, `Setup::with`) values through declared upcasts | ✅ | Interfaces are declared (see variance). | [`context.rs`](miruken/src/context.rs)<br>[`layer.rs`](miruken/src/layer.rs) |
| `creates.It`, `creates.New/Key/All`, several `creates.It` keys on one method | `#[creates]`, `#[creates(key = "a", key = "b")]` (one binding per key; the method reads the key from a `&HandleContext`), `composer.create::<T>()`, `composer.create_key::<T>("id")`, `policy::<Creates>().resolve_all` | ✅ | A method returning `Instance` answers with any type (Go's `any`). | [`policy.rs`](miruken/src/policy.rs#L91)<br>[`composer.rs`](miruken/src/composer.rs#L801) |
| `maps.It`, `maps.Out[T]` | `#[maps]`, `composer.map::<R>(&v)` | ✅ | A mapper of the source type comes before one of `any`. | [`policy.rs`](miruken/src/policy.rs#L82)<br>[`composer.rs`](miruken/src/composer.rs#L675) |
| `maps.To(format, params)`, `maps.From(format)`, `maps.Format` (`Direction`, `FlipDirection`, rules Equals/StartsWith/EndsWith/Pattern/All) | `maps::Format` (a required `Constraint`), `#[maps(to = "..")]`/`#[maps(from = "..")]`, `composer.map_to::<R>(&v, "fmt")`/`map_from`, `Format::to("fmt").param(k, v)`, `Format::requested(ctx)` | ✅ | Pattern formats need the `regex` feature. Go records the binding's format on the callback (`Matched`) when a call uses a rule; the callback is read-only here. | [`maps.rs`](miruken/src/maps.rs#L98)<br>[`composer.rs`](miruken/src/composer.rs#L687) |
| `maps.Into[T]` (map into an existing target) | `composer.map_into(&src, &mut target)`; a `#[maps]` method with a `&mut T` parameter fills it in place, otherwise a returned value replaces it | ✅ | The callback carries the target once: only the first binding that takes it can fill it. | [`composer.rs`](miruken/src/composer.rs#L752) |
| `maps.All[T]` | `composer.map_all::<R, S>(&sources)` | ✅ | Results keep the order of the elements. Async mappings overlap; Go overlaps them too, but then panics. | [`composer.rs`](miruken/src/composer.rs#L775) |
| `maps.Key[T]` | `policy::<Maps>().request_to(&v, key)` | ✅ | | [`composer.rs`](miruken/src/composer.rs#L1302) |

## 3. Bindings, arguments, constructors

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| Method bindings discovered by reflection | `#[handler]` + role attributes, checked at compile time | ✅ | | [`macros`](miruken-macros/src/lib.rs#L23)<br>[`binding.rs`](miruken/src/binding.rs) |
| Function bindings (`FuncBinder`, `NewFuncBinding`) | role attributes on free functions (`#[handles] fn f(..)`) | ✅ | The function becomes a type, so it isn't callable directly; call it as `f::f(..)`. | [`macros`](miruken-macros/src/lib.rs#L447) |
| `Constructor(...)`, `NoConstructor()`, `Init(...)` | `#[constructor]`, `#[handler(no_constructor)]`, `#[init]` | ✅ | | [`macros`](miruken-macros/src/lib.rs#L749)<br>[`binding.rs`](miruken/src/binding.rs#L22) |
| Required dependency | `Arc<T>` | ✅ | Dependencies that wait overlap, as in Go. Those already started finish before a failure is returned. | [`dependency.rs`](miruken/src/dependency.rs#L14) |
| `args.Optional` | `Option<Arc<T>>` | ✅ | | [`dependency.rs`](miruken/src/dependency.rs) |
| Slice dependency | `Vec<Arc<T>>` | ✅ | Possibly empty. | [`dependency.rs`](miruken/src/dependency.rs) |
| `args.Strict` | `#[strict]` | ✅ | Unresolved when nothing provides the whole `Vec`; `Option<Vec<Arc<T>>>` makes it optional. | [`macros`](miruken-macros/src/lib.rs#L889) |
| `args.Key` | `#[key("..")]` | ✅ | | [`macros`](miruken-macros/src/lib.rs#L886) |
| Named constraint | `#[named("..")]`, `#[provides(named = "..")]`, `resolve_named` | ✅ | | [`constraint.rs`](miruken/src/constraint.rs#L159) |
| Constraints on a dependency (`_ *struct{ Doctor }, doctor Person`) | `#[constraint(expr)]` on a parameter | ✅ | | [`dependency.rs`](miruken/src/dependency.rs#L54) |
| `DependencyResolver` + struct-tag metadata | `#[resolver(R)]` + `#[meta(expr)]`, `DepSpec::metadata::<M>()` | ✅ | | [`dependency.rs`](miruken/src/dependency.rs#L256)<br>[`dependency.rs`](miruken/src/dependency.rs#L14) |
| `Binding.Metadata()` (struct tags on a binding) | `#[meta(expr)]` on a method, `#[handler(meta(expr))]`; `Binding::metadata::<M>()`, `metadata_all::<M>()` | ✅ | Handler metadata follows each binding's own. | [`binding.rs`](miruken/src/binding.rs#L241)<br>[`binding.rs`](miruken/src/binding.rs#L497) |
| `*promise.Promise[T]` dependency | `Lazy<T>` | ✅ | resolved on demand, not a promise | [`dependency.rs`](miruken/src/dependency.rs#L191) |
| `miruken.Handler` / `*context.Context` dependency | `Composer` / `Context` | ✅ | | [`composer.rs`](miruken/src/composer.rs#L144)<br>[`context.rs`](miruken/src/context.rs#L188) |
| `CallbackArg` (the callback as an argument) | `&HandleContext` (`callback()`), `&T` attachment, `key: &Key` | ✅ | | [`filter.rs`](miruken/src/filter.rs#L134) |
| `args.FromOptions` | `FromOptions<T>` parameter, `Option<FromOptions<T>>` when optional | ✅ | Unresolved (the binding doesn't apply) when no layer has a `T`. | [`options.rs`](miruken/src/options.rs#L100) |
| `UnresolvedArgError` | `Error::Unresolved { dependency, reason }` | ✅ | | [`error.rs`](miruken/src/error.rs#L13) |
| `MakeCaller`, `CallerFunc` (call any function with resolved arguments) | `ctx.call(\|a: Arc<A>, b: Option<Arc<B>>\| async move { .. })`; `Inject<D>` in axum handlers | ✅ | Up to 8 dependencies. The closure captures the arguments Go passes first. | [`call.rs`](miruken/src/call.rs#L62)<br>[`handler.rs`](miruken-http/src/handler.rs#L530) |
| `Async` binding flag | `async fn` | ➖ | | — |
| `BindingGroup`, `BindingReducer`, `BindingParser`, `HandlerInfoObserver`, `HandlerInfoFactory` | none (the macro builds descriptors) | ➖ | compile-time code generation replaces the runtime parsers | — |

## 4. Constraints

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `Constraint` (`Required`, `Implied`, `Satisfies`), custom constraints | `constraint::Constraint` trait (`required`, `implied`, `satisfies(Option<&dyn Constraint>, &HandleContext)`) | ✅ | | [`constraint.rs`](miruken/src/constraint.rs#L79) |
| `constraintFilter` (the matching rules) | checked when a binding is matched, before its filters | ✅ | Same rules; a binding that fails them is skipped rather than aborted in its pipeline. | [`constraint.rs`](miruken/src/constraint.rs#L116) |
| `Named` | `constraint::Named`; `named = ".."` on bindings, `#[named("..")]`, `resolve_named`, `Callback::named` | ✅ | | [`constraint.rs`](miruken/src/constraint.rs#L159) |
| `Metadata` | `constraint::Metadata` (string keys and values); `meta(k = "v")` on bindings | ✅ | Go's keys and values are `any`; struct tags only ever give strings. | [`constraint.rs`](miruken/src/constraint.rs#L189) |
| `Qualifier[T]` | `constraint::Qualifier<T>`; `qualifier = T` on bindings | ✅ | | [`constraint.rs`](miruken/src/constraint.rs#L240) |
| Group constraint (validation groups) | `constraint::Group` (`group = ".."`) | ✅ | Implied, where Go's is not: it reads the callback's groups, which are a plain list. The matching is the same. | [`constraint.rs`](miruken/src/constraint.rs#L279) |
| `ConstraintSource`, `CallbackBuilder.WithConstraints`, constraints passed to `Resolve`/`Command` | `Composer::with_constraint(c)` (a layer), `Callback::constrain`, `CallbackBuilder::constraint` | ✅ | A layer's constraints apply to the calls made through the composer, not to the nested calls of their handlers. | [`composer.rs`](miruken/src/composer.rs#L531) |
| `ConstraintProvider`, binding constraints from struct tags, `Merge` | `Binding::constraint`, `named`/`meta`/`qualifier`/`for_type`/`for_graph`/`constraint = expr` on binding attributes | ✅ | `#[constructor(..)]` constraints also go on the `implements` bindings. | [`binding.rs`](miruken/src/binding.rs#L213)<br>[`macros`](miruken-macros/src/lib.rs#L307) |
| `constraint.First` | `constraint::first::<C>(..)`, `Binding::find_constraint::<C>()` | ✅ | | [`constraint.rs`](miruken/src/constraint.rs#L110) |
| `provides.For[T]`, `provides.ForGraph[T]` | `constraint::For<T>`, `ForGraph<T>`; `#[provides(for_type = T)]`, `#[provides(for_graph = T)]` | ✅ | `T` matches a frame's requested key, the type a provider method returns, the handler a constructor builds, or a trait it declares with `implements`. | [`constraint.rs`](miruken/src/constraint.rs#L325)<br>[`constraint.rs`](miruken/src/constraint.rs#L363) |
| `authorizes.Access(h, action, "fast")` (constraints on authorization) | `ctx.with_constraint(Named::new("fast")).authorize(&action)`, `#[policy(Authorizes, named = "fast")]` | ✅ | | [`security/authorizes.rs`](miruken/src/security/authorizes.rs#L52) |

## 5. Filters

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `Filter`, `FilterProvider`, `Next` | `Filter`, `FilterSpec`, `Next::pipe` | ✅ | | [`filter.rs`](miruken/src/filter.rs#L64)<br>[`filter.rs`](miruken/src/filter.rs#L314)<br>[`filter.rs`](miruken/src/filter.rs#L200) |
| Handler, method and global filters; `Order`; `Required` | `#[handler(filters(..))]`, method `filters(..)`, `Setup::filter`, ordering, `required` | ✅ | | [`filter.rs`](miruken/src/filter.rs)<br>[`setup.rs`](miruken/src/setup.rs#L143) |
| `SkipFilters` | `skip_filters` | ✅ | | [`filter.rs`](miruken/src/filter.rs) |
| `ProvideFilters` / `UseFilters` applied per call through `BuildUp` | `ctx.use_filters([spec, ..])` | ✅ | Added to every binding a call reaches, except `Provides`, which never runs filters. | [`filter.rs`](miruken/src/filter.rs#L535) |
| `FilterStage`, `FilterStageLogging`, `FilterStageAuthorization`, `FilterStageValidation` | `filter::stage::{FILTER, LOGGING, AUTHORIZATION, VALIDATION}` | ✅ | Same values, used by the built-in filters. | [`filter.rs`](miruken/src/filter.rs#L17) |
| `FilteredScope`: `AddFilters` / `RemoveFilters` / `RemoveAllFilters` | `FilterSet` (`add`, `remove`, `clear`) in a handler field, `#[handler(filters_from = field)]` | ✅ | Per handler instance rather than per binding: bindings are immutable. | [`filter.rs`](miruken/src/filter.rs#L435) |
| `Next.Pipe(values..)`, `PipeAwait`, `PipeComposer` | `next.pipe()`, `next.pipe_with(composer)` | ✅ | Values are passed with `ctx.composer().with(v)`; `Next.Handle` is a call on the composer. | [`filter.rs`](miruken/src/filter.rs#L260) |
| `Abort`, `Fail` helpers | `next.abort()`, `next.fail(error)` | ✅ | `abort` means not handled rather than a `RejectedError`. | [`filter.rs`](miruken/src/filter.rs#L281) |
| `FilterOptions`, `DisableFilters`, `EnableFilters` | `FilterOptions` (an `Options` type), `ctx.skip_filters()`, `ctx.enable_filters()` | ✅ | An explicit setting overrides the binding's `skip_filters`, as in Go's `orderFilters`. | [`filter.rs`](miruken/src/filter.rs#L503)<br>[`binding.rs`](miruken/src/binding.rs#L182) |

## 6. Builders, options, semantics (`build.go`, `options.go`, `semantics.go`, `provider.go`)

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `Builder`, `BuilderFunc`, `BuildUp(h, builders...)`, `ComposeBuilders`, `PipeBuilders` | builder methods on `Composer` that each return a composer with one more layer: `ctx.with(v).best_effort().with_options(o)` | ✅ | Chaining is composing; a layer lives as long as its composer and the composers handed to handlers from it. | [`layer.rs`](miruken/src/layer.rs#L485)<br>[`composer.rs`](miruken/src/composer.rs#L174) |
| `With(values...)` / `NewProvider` | `ctx.with(v)`, `with_shared(arc)` | ✅ | Matched by type (a trait object through `with_shared`), captive for a `single` like a stored value. | [`composer.rs`](miruken/src/composer.rs#L471) |
| `Options`, `Option[T]`, `GetOptions`, `GetOptionsInto`, `MergeOptions` | `Options` trait with `#[derive(Options)]` (`Option<T>` fills, `Vec` appends, zero values fill), `ctx.with_options(o)`, `options::<T>()`, `options_into(&mut t)` | ✅ | Go's reflection errors (nil or non-struct options) are compile errors. `HttpOptions` and `AuthorizeOptions` are options; login module options are a `with` value, as in Go. | [`options.rs`](miruken/src/options.rs#L46)<br>[`macros`](miruken-macros/src/lib.rs#L1661) |
| `CallbackSemantics`: `BestEffort`, `Broadcast`, `Notify`, `CallWith`, `GetSemantics` | `ctx.best_effort()`, `broadcast()`, `notify()`, `call_with(Semantics)`, `semantics()` | ✅ | They apply to the whole call wherever the layer is, and not to nested calls. A best-effort request that may have no answer is `request_optional` or `send_optional`, which return `None` (Go returns a zero value); `request` fails with `NoResponse`. `publish` uses `notify`. | [`layer.rs`](miruken/src/layer.rs#L323)<br>[`composer.rs`](miruken/src/composer.rs#L539) |
| `AddHandlers` / `AppendHandlers` / `InsertHandlers` / `RemoveHandlers` / `ResetHandlers` / `MutableHandlers` | `ctx.with_handler(h)`, `with_handlers([..])`, `HandlerList` (`append`, `insert`, `remove::<T>`, `reset`, `clear`) as a layer (`with_handler_list`) or a context's own (`ctx.handlers()`, `insert_handler`, `remove_handler::<T>`) | ✅ | Removal matches the handler's type, not an instance. `HandlerInstance::raw` takes a hand-written `Handler`. | [`layer.rs`](miruken/src/layer.rs#L196)<br>[`context.rs`](miruken/src/context.rs#L795) |
| `FilterFunc`, `ProceedFunc`, `Reentrant` | `Interceptor` trait, `Proceed`, `ctx.intercept(i)` / `ctx.reentrant(i)` | ✅ | A trait rather than a closure (a closure can't return a future borrowing its arguments). Nested calls skip a non-reentrant interceptor, as Go's `Composition` does. | [`layer.rs`](miruken/src/layer.rs#L418) |
| `SuppressDispatch` | none | ➖ | Layers never dispatch to themselves as plain instances, so there is nothing to suppress. | — |
| `CanInfer`, `CanBatch`, `CanFilter`, `CanDispatch` callback opt-outs | none (internal checks) | ➖ | Semantics and options are composer state, not callbacks, so inference, batching and filters never see them. | — |

## 7. Setup and features (`setup` package)

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `setup.New(..)`, `Builder` | `Setup::new()` | ✅ | | [`setup.rs`](miruken/src/setup.rs#L58) |
| `Specs(..)` | `.handler::<T>()` | ✅ | | [`setup.rs`](miruken/src/setup.rs#L64) |
| `go:generate miruken` (`cmd/miruken`) | `.discover()` (`discover` feature, link-time `inventory`) | ✅ | | [`setup.rs`](miruken/src/setup.rs#L254) |
| `Handlers(..)` | `.instance(h)`, `.shared(arc)`, `.raw(h)` | ✅ | Offered a callback before the types, whatever the order they were registered in. | [`setup.rs`](miruken/src/setup.rs#L103) |
| `Filters(..)` | `.filter::<F>()`, `.filter_spec(..)` | ✅ | | [`setup.rs`](miruken/src/setup.rs#L143) |
| `WithoutInference()` | `.without_inference()` | ✅ | | [`setup.rs`](miruken/src/setup.rs#L275) |
| `Context()` | `.try_build()`, `.build()` (panics on errors), `.start()` (runs bootstraps) | ✅ | | [`setup.rs`](miruken/src/setup.rs#L330)<br>[`bootstrap.rs`](miruken/src/bootstrap.rs#L274) |
| `Feature`, `Install(*Builder) error` | `Feature` trait: `install(self, Setup) -> Setup`; `Setup::fail(error)` | ✅ | Errors are joined in `Error::Multiple`. | [`feature.rs`](miruken/src/feature.rs#L56)<br>[`setup.rs`](miruken/src/setup.rs#L169) |
| `FeatureFunc` | any `FnOnce(Setup) -> Setup` | ✅ | | [`feature.rs`](miruken/src/feature.rs#L119) |
| `DependsOn()` + level-order `installGraph` | `Feature::depends_on()`; features install at build, breadth first | ✅ | | [`feature.rs`](miruken/src/feature.rs#L44)<br>[`setup.rs`](miruken/src/setup.rs#L358) |
| `FeatureSet(..)` | tuples, `Vec<F>`, `Vec<Box<dyn DynFeature>>` | ✅ | | [`feature.rs`](miruken/src/feature.rs#L141) |
| `Tag(tag)` (install once) | `Feature::tag()`, by default the type | ✅ | A duplicate is dropped with its dependencies. | [`feature.rs`](miruken/src/feature.rs#L71) |
| `AfterInstall(*Builder, Handler)` | `Setup::after_install(\|ctx\| ..)`, called in `install` | ✅ | A dependency's hook runs too. | [`setup.rs`](miruken/src/setup.rs#L178) |
| `Bootstrap` (`Startup`/`Shutdown`, `Options{StartupTimeout, ShutdownTimeout}`), `ContextAsync()` | `Bootstrap`, `BootstrapOptions`, `Setup::bootstrap`, `Setup::start().await`, `Context::shutdown().await` | ✅ | `end()` on the root also shuts down, without returning failures. After a failed startup, the started ones are shut down. | [`bootstrap.rs`](miruken/src/bootstrap.rs#L59)<br>[`bootstrap.rs`](miruken/src/bootstrap.rs#L307) |
| `ExcludeSpecs(..)`, `CombinePredicates` | `Setup::exclude(..)`; several combine with "or" | ✅ | | [`setup.rs`](miruken/src/setup.rs#L208) |
| `Observers` (`HandlerInfoObserver`, `BindingCreated`) | `Setup::observe(..)` | ✅ | Called once per handler, with its bindings. | [`setup.rs`](miruken/src/setup.rs#L246) |
| `Parsers`, `Factory` | none | ➖ | The macro builds descriptors. | [`macros`](miruken-macros/src/lib.rs#L23) |
| `With(..)`, `Options(..)`, `Builders(..)` on the builder | `Setup::with(v)`, `with_shared(arc)`, `with_options(o)` | ✅ | Root layers of the built context, seen by its children. `Builders(..)` has no separate form: chain the composer's builder methods. | [`setup.rs`](miruken/src/setup.rs#L282) |

## 8. Inference (`infer.go`)

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `inferenceHandler`: resolve the handler type (greedy, explicit) and dispatch to each instance | `Registry::infer`, bindings indexed by policy and key, sorted by specificity | ✅ | The types come after the instances. | [`setup.rs`](miruken/src/setup.rs#L487)<br>[`setup.rs`](miruken/src/setup.rs#L564) |
| Once per handler type per dispatch (`inferenceGuard`) | first matching binding infers; the rest are skipped | ✅ | | [`setup.rs`](miruken/src/setup.rs#L496) |
| Constructors linked directly | `Source::Construct` | ✅ | | [`binding.rs`](miruken/src/binding.rs#L336) |

## 9. Context (`context` package, `graph.go`, `axis.go`)

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `context.New`, `NewChild`, `Parent` | `Setup::build()`, `ctx.child()`, `ctx.parent()` | ✅ | | [`context.rs`](miruken/src/context.rs#L188)<br>[`context.rs`](miruken/src/context.rs#L198) |
| `Store` | `ctx.store(v)`, `store_shared(arc)` | ✅ | On the root, registered providers come first. A context's values come before its added handlers; in Go they share one list. | [`context.rs`](miruken/src/context.rs#L734) |
| `AddHandlers` on a context | `add_handler`, `add_shared_handler`, `insert_handler`, `remove_handler::<T>`, `handlers()` | ✅ | Visible to the context and its descendants. On the root, the registered handlers come before added ones, except those inserted at 0. | [`context.rs`](miruken/src/context.rs#L755) |
| `End(reason)`, `Dispose`, `State` | `ctx.end()`, `end_with(EndReason)`, `dispose()`, `state()` (`ContextState`), `is_ended()` | ✅ | A reason is an enum with a `Custom` case. Ending cascades to children. | [`context.rs`](miruken/src/context.rs#L838)<br>[`context.rs`](miruken/src/context.rs#L989)<br>[`context.rs`](miruken/src/context.rs#L54) |
| `Children`, `HasChildren`, `Root` | `ctx.children()`, `has_children()`, `root()` | ✅ | Children are held weakly: a dropped child leaves the list. | [`context.rs`](miruken/src/context.rs#L694)<br>[`context.rs`](miruken/src/context.rs#L688) |
| `Unwind`, `UnwindToRoot` | `ctx.unwind()`, `unwind_to_root()` | ✅ | The reason is always `EndReason::Unwound`. | [`context.rs`](miruken/src/context.rs#L977)<br>[`context.rs`](miruken/src/context.rs#L984) |
| `Observe` + `Ending`/`Ended`/`ChildEnding`/`ChildEnded`/`Changing`/`Changed` observers | `ctx.observe(impl ContextObserver)` → `Subscription`, `on_ending(..)` and the like for closures; `ContextualObserver` for `Changing`/`Changed` | ✅ | One trait with default methods. An observer of an ended context is told `AlreadyEnded` at once. | [`context.rs`](miruken/src/context.rs#L121)<br>[`context.rs`](miruken/src/context.rs#L909)<br>[`contextual.rs`](miruken/src/contextual.rs#L22) |
| `Contextual`, `ContextualBase`, `ChangeContext` | trait `Contextual`, `ContextualBase` (`change_context`, `observe`, `end_context`), `ContextualObserver`, `#[handler(scoped, contextual)]` | ✅ | Scoped instances get their context on creation and lose it on end. | [`contextual.rs`](miruken/src/contextual.rs) |
| `TraversingAxis` (Self, Root, Child, Sibling, Ancestor, Descendant, DescendantReverse, SelfOrChild, SelfOrSibling, SelfOrAncestor, SelfOrDescendant, SelfOrDescendantReverse, SelfSiblingOrAncestor) | `TraversingAxis` (`Itself`, `Root`, .. `SelfSiblingOrAncestor`) | ✅ | All 13 axes. | [`graph.rs`](miruken/src/graph.rs#L16) |
| `HandleAxis`, `Axis(..)` builder, `HandlerAxis` | `ctx.handle_axis(axis, cb, greedy)`, `ctx.axis(axis)` | ✅ | One builder takes the axis. The registered handlers are consulted once, after the contexts on the axis. | [`context.rs`](miruken/src/context.rs#L718)<br>[`composer.rs`](miruken/src/composer.rs#L522) |
| `Traversing`, `Traverse`, `TraversePreOrder` / `PostOrder` / `LevelOrder` / `ReverseLevelOrder`, `TraversalVisitor`, `TraversalCircularityError` | `Traversing` trait: `traverse(axis, ..)`, `traverse_pre_order` / `post_order` / `level_order` / `reverse_level_order`; visitors return `ControlFlow`; `Error::TraversalCycle` | ✅ | `Break` ends the whole walk. | [`graph.rs`](miruken/src/graph.rs#L55)<br>[`graph.rs`](miruken/src/graph.rs#L63)<br>[`error.rs`](miruken/src/error.rs#L29) |
| `Disposable` (disposed when the context ends) | `Disposable` with `#[handler(scoped, disposable)]`; `ctx.dispose()` | ✅ | Disposed in reverse creation order when the context ends (or is dropped), then the cache is cleared. | [`context.rs`](miruken/src/context.rs) |

## 10. Lifestyles (`lifestyle.go`)

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| Transient, `Single`, `Scoped`, `Rooted` | `Lifestyle::{Transient, Single, Scoped, Rooted}` | ✅ | | [`binding.rs`](miruken/src/binding.rs#L34) |
| Captive checks | `Error::Captive` for a `single` or `rooted` holder of a `scoped` instance, `Lazy<T>` included | ✅ | An error naming both types, where Go finds nothing. Also for stored and per-call values. | [`composer.rs`](miruken/src/composer.rs#L274)<br>[`binding.rs`](miruken/src/binding.rs#L677) |
| Custom lifestyles (`LifestyleProvider`, `LifestyleInit`) | `LifestyleProvider` trait, `lifestyle = L` on a handler, constructor or provider | ✅ | Inactive contexts are `Error::ScopeInactive`. | [`lifestyle.rs`](miruken/src/lifestyle.rs#L64) |

## 11. Effects and cascades (`effect.go`, `effect`, `cascade`)

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| Multiple returns `(T, *cascade.Messages)`; `Effect`, `MakeEffect` | `Effects<T>` (`.command`, `.publish`, `.commands`, `.effect`) | ✅ | Effects that wait overlap, as in Go. Those already started finish before a failure is returned. An `Apply` method found by reflection, with dependencies as arguments, is `impl Effect`, which resolves them from `ctx.composer()`. | [`effect.rs`](miruken/src/effect.rs#L119)<br>[`effect.rs`](miruken/src/effect.rs#L53) |
| `cascade.Post/Publish`, `Messages`, `WithHandler`, `WithConstraints`, `Greedy` | `Cascade::new().command(..)`, `.publish(..)`, `.greedy()`, `.with_handler(..)`, `.with_constraint(..)` | ✅ | `with_constraint` adds one constraint per call, and covers events too. | [`effect.rs`](miruken/src/effect.rs#L257) |
| `effect.Async`, `effect.Group`, `effect.Ensure` | `effect::Async` on an `rt::Spawn` service (`rt::TokioSpawn`, `tokio` feature), `effect::Group` / `Effects::group`, `effect::ensure` | ✅ | The call waits for an `Async` effect and fails with it, as in Go. The effect's context has no input. `ensure` is checked at compile time. `effect::Detached`, which the call doesn't wait for, is an addition. | [`effect.rs`](miruken/src/effect.rs#L493)<br>[`effect.rs`](miruken/src/effect.rs#L547)<br>[`effect.rs`](miruken/src/effect.rs#L396)<br>[`rt.rs`](miruken/src/rt.rs#L142) |

## 12. Batching (`batch.go`)

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `Batch`, `BatchAsync`, `BatchTag`, `GetBatch`, `CompleteBatch`, `NoBatch`, `CanBatch` | `batch`, tags, batchers that are also handlers, `Deferred<T>` | ✅ | | [`batch.rs`](miruken/src/batch.rs#L240)<br>[`batch.rs`](miruken/src/batch.rs#L404) |
| `Batch` returning batcher completion results (`RouteReply` lists) | `batch_with_results`, `batch_tagged_with_results`; `Batcher::Output` | ✅ | One `Instance` per batcher, next to the closure's value. | [`batch.rs`](miruken/src/batch.rs#L303) |

## 13. Async (`promise`, `either`)

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `promise.Promise[T]` (`Then`, `Catch`, `All`, `Race`, `Delay`, `Defer`, ..) | `async fn` / `Future`; `Deferred<T>` for batching | ➖ | native async | [`rt.rs`](miruken/src/rt.rs)<br>[`batch.rs`](miruken/src/batch.rs#L404) |
| Transparent value-or-promise results | always `async` | ➖ | | — |
| `either.Monad`, `Left`/`Right`, `Fold`, .. | `Result<T, Error>` | ➖ | | [`api.rs`](miruken/src/api.rs#L63) |

## 14. Validation (`validates`, `validates/go`, `validates/play`)

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `validates.It`, `Outcome`, groups, `Required` filter, output validation | `#[validates]`, `Validation`, `Outcome`, `group = ".."`, `filter()`, `filter_output()` | ✅ | | [`validates.rs`](miruken/src/validates.rs#L65)<br>[`validates.rs`](miruken/src/validates.rs#L132)<br>[`validates.rs`](miruken/src/validates.rs#L483) |
| `SetValidationOutcome` on the source | `ValidationAware::set_validation_outcome`, for types declaring `#[implements(dyn ValidationAware)]` | ✅ | Takes `&self`, since sources are shared references: store the outcome behind a `Mutex`. | [`validates.rs`](miruken/src/validates.rs#L349) |
| `OpenValidator` finding `ValidateMe` by reflection | the `ValidateMe` trait with `Setup::validate_me::<T>()`, or a `#[validates]` method on `&dyn ValidateMe` for every type declaring it | ✅ | Registered or declared per type, since traits can't be detected at runtime. | [`validates.rs`](miruken/src/validates.rs#L381)<br>[`setup.rs`](miruken/src/setup.rs#L134) |
| `validates/go` (govalidator) | `validates::validator` (the `validator` crate) | ✅ | registered per type | [`validates/validator.rs`](miruken/src/validates/validator.rs#L96) |
| `validates/play` (play-validator, `WithRules`, `Validate1..9`) | `validates::garde` (the `garde` crate) | ✅ | `UseTranslator` is `translated_by(t)` for a type, or a shared `Translator` the composer resolves, for both adapters. | [`validates/garde.rs`](miruken/src/validates/garde.rs#L58)<br>[`validates/garde.rs`](miruken/src/validates/garde.rs#L46)<br>[`validates/validator.rs`](miruken/src/validates/validator.rs#L77) |

## 15. `api`: messaging, stash, scheduling, routing, polymorphism, content

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `api.Post/Send/Publish(h, m)` | `ctx.post/send/publish(&m)`, `*_message` variants | ✅ | Methods instead of free functions. | [`api.rs`](miruken/src/api.rs#L164) |
| `Message`, `Published`, `Late` | `Message`, `Published`, `json` `Late` | ✅ | | [`api.rs`](miruken/src/api.rs#L68)<br>[`api/schedule.rs`](miruken/src/api/schedule.rs#L20)<br>[`api/json.rs`](miruken/src/api/json.rs#L24) |
| Stash: `StashPut/Get/Drop/GetOrPut[Func]`, keyed variants | `ctx.stash().put/get/hide/remove/get_or_put/get_or_put_with`, and `put_key/get_key/hide_key/remove_key/get_or_put_key/get_or_put_key_with` | ✅ | Keys are `Key`s: names or types, not any Go value. | [`api/stash.rs`](miruken/src/api/stash.rs#L129) |
| `Scheduler`, `ConcurrentBatch`, `SequentialBatch`, `ScheduledResult` | `Scheduler`, concurrent/sequential scheduling, `ScheduledResult` | ✅ | | [`api/schedule.rs`](miruken/src/api/schedule.rs#L31)<br>[`api/schedule.rs`](miruken/src/api/schedule.rs#L24) |
| `Scheduler.New` | `Scheduler`'s `#[creates(key = "api.ConcurrentBatch", ..)]`: `create_key::<ConcurrentBatch>("api.ConcurrentBatch")` | ✅ | Fresh, empty values of the four api types. | [`api/schedule.rs`](miruken/src/api/schedule.rs#L73) |
| `Routed`, `RouteTo`, `Routes` filter, `PassThroughRouter` | `Routed::new`, `send_routed`, `Routes::scheme(s)`, `PassThroughRouter` | ✅ | | [`api/route.rs`](miruken/src/api/route.rs#L29)<br>[`api/route.rs`](miruken/src/api/route.rs#L70)<br>[`api/route.rs`](miruken/src/api/route.rs#L128) |
| `RouteReply`, `RouteBatch` replies | `api::RouteReply { uri, responses }`, a `Vec` of them as the router's batch result | ✅ | Responses are `Result`s. | [`api/route.rs`](miruken/src/api/route.rs#L150) |
| `Surrogate`, `GoPolymorphism` (`Static`/`Dynamic` type info), `TypeFieldInfo`, `UnknownTypeIdError` | json registry ids (`json::Feature::register`, Go's static names built in), `std::any::type_name` fallback, `@type`; ids the registry lacks come from `#[creates(key = "id")]` methods returning a `json::JsonType` (`[]id` and `*id` ask for `id`) | ✅ | There's no reflection, so a handler supplies a `JsonType` (how to decode) where Go supplies a prototype value. | [`api/json.rs`](miruken/src/api/json.rs#L456)<br>[`api/json.rs`](miruken/src/api/json.rs#L1648) |
| `Content`, `Part`, `PartContainer`, part builders, `ParseMediaType`/`FormatMediaType` | `Content` trait, `Part`/`PartContainer` structs, builders returning `Result` | ✅ | `content` feature | [`api/content.rs`](miruken/src/api/content.rs#L54)<br>[`api/content.rs`](miruken/src/api/content.rs#L261)<br>[`api/content.rs`](miruken/src/api/content.rs#L77) |
| `MultipartMapper` | `MultipartMapper` (`#[maps]` between messages and `Vec<u8>`), over `write_multipart` / `read_multipart` | ✅ | Bodies of parts are mapped by their media type, as in Go; without a mapper a main part stays as bytes. | [`api/content/multipart.rs`](miruken/src/api/content/multipart.rs#L66)<br>[`api/content/multipart.rs`](miruken/src/api/content/multipart.rs#L236) |
| Multipart from an `io.Reader` and to an `io.Writer` | none: a `Vec<u8>` | ➖ | Not needed: Go's mapper also reads each part into memory, and `miruken-http` limits and collects the body before mapping it. | — |

## 16. JSON (`api/json`, `api/json/stdjson`)

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `stdjson` mapper, `Options`, `CamelCase` | `Json::new(&h)`, `.polymorphic()`, `.camel_case()`, `.escape_html(true)` | ✅ | `json` feature. Html isn't escaped unless asked; Go escapes it unless told not to. | [`api/json.rs`](miruken/src/api/json.rs#L1155)<br>[`api/json.rs`](miruken/src/api/json.rs#L746) |
| `maps.Out[[]byte](h, v, api.ToJson)` / options via `BuildUp` | `json::to_vec(&h, &v)` / per-call `Json` options | ✅ | | [`api/json.rs`](miruken/src/api/json.rs#L1585) |
| Polymorphic `any` fields, interface-typed fields | `json::Any`, `Poly<T>`, `Poly<dyn Trait>` with `Feature::implements(cast)` | ✅ | They work through `Json` and the api codec. | [`api/json.rs`](miruken/src/api/json.rs#L904)<br>[`api/json.rs`](miruken/src/api/json.rs#L991)<br>[`api/json.rs`](miruken/src/api/json.rs#L1678) |
| `maps` overrides for values nested in those fields | none: nested values use the registry's serde encoding | ➖ | serde gives an impl no context, and an async handler can't be called inside it. Overrides apply to the top-level value. | — |
| Surrogates (`SurrogateMapper`, `MessageSurrogate`, `Either`, error/outcome/concurrent/sequential/scheduled replacements) | surrogates in `api::json` | ✅ | Go-compatible wire format. | [`api/json.rs`](miruken/src/api/json.rs#L1388) |
| nil slices as `null` | none: empty `Vec`s are `[]` | ➖ | Rust has no nil `Vec`; `Option<Vec<T>>` writes `null`. `json::null_default` decodes them, field by field. | [`api/json.rs`](miruken/src/api/json.rs#L801) |
| decoding `[]any` into typed elements | `Vec<json::Any>` for a `[]interface {}` message, answer or field; `Json::decode_slice_many_any` → `Vec<Instance>` | ✅ | An element without a type is a `serde_json::Value`, and `null` is `()`; Go panics on a `null` element. | [`api/json.rs`](miruken/src/api/json.rs#L1362) |

## 17. Logging (`logs`)

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `logs.Feature(logr.Logger)`, a logger per handler named after its type, `Verbosity`, `SetVerbosity` | `logs::Feature`: a `tracing` span per handled callback, `.level(..)`, `.verbosity(n)`; `logs::Logger` dependency; `#[meta(logs::Verbosity(n))]` | ✅ | The handler's type name is the target of the logger's events. Failures are logged whatever the verbosity. | [`logs.rs`](miruken/src/logs.rs#L323)<br>[`logs.rs`](miruken/src/logs.rs#L118) |
| `NewContextLogger`, `Factory` | `Logger::of::<T>()`, `Logger::named(name)` | ✅ | No factory or root logger: the `tracing` subscriber is global. | [`logs.rs`](miruken/src/logs.rs#L128) |

## 18. Configuration (`config`, `config/koanf`)

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `config.Load` with `path` / `flat` tags | `Load<T>` + `#[meta(config::Path(..))]` / `#[meta(config::Flat)]` | ✅ | `config` feature | [`config.rs`](miruken/src/config.rs#L264) |
| `Provider.Unmarshal` | `Provider::get(path, flat)` → `serde_json::Value` | ✅ | | [`config.rs`](miruken/src/config.rs#L73) |
| `Validate() error` by reflection | `Settings::validate`, implemented per type | ✅ | Traits can't be detected at runtime, so every configuration type implements `Settings`. | [`config.rs`](miruken/src/config.rs#L187) |
| A missing path unmarshals to a zero value | none: `Error::Config`, or `None` for an `Option<T>` | ➖ | serde has no zero values. | [`config.rs`](miruken/src/config.rs#L363) |
| `config/koanf` | `config::ConfigRsProvider` (`config-rs` feature) | ✅ | `Merge`/`MergeStrict` have no counterpart: the `config` crate merges its sources itself. Values aren't converted between strings and numbers, as koanf does. | [`config/config_rs.rs`](miruken/src/config/config_rs.rs#L47) |

## 19. Security (`security`, `principal`, `authorizes`, `login`, `password`, `jwt`, `jwks`)

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `Subject`, `NewSubject(WithPrincipals/WithCredentials)`, add/remove | `Subject::new().with_principal(..)`, `&self` mutators | ✅ | `security` feature | [`security.rs`](miruken/src/security.rs#L226) |
| `principal.All/Any/First/Find` | `has_all`, `has_any`, `first::<T>()`, `find` | ✅ | | [`security.rs`](miruken/src/security.rs#L415) |
| `principal.Parse`, `InitWithTag` | `parse_principal("role:admin")`, `parse_principals("a:b, c:d")`, `Requires::parse` (and `FromStr`) in `#[meta(..)]` | ✅ | The text names the kind; Go takes it from the type parameter or the tagged field. A bad literal in metadata panics when the handler is registered. | [`security.rs`](miruken/src/security.rs#L158)<br>[`security/authorizes.rs`](miruken/src/security/authorizes.rs#L246) |
| `authorizes.It`, `Access`, `Required` filter, `AccessDeniedError` | `#[policy(Authorizes)]`, `ctx.authorize(&action)`, `Required::principals([..])`, `Error::AccessDenied` | ✅ | | [`security/authorizes.rs`](miruken/src/security/authorizes.rs#L18)<br>[`security/authorizes.rs`](miruken/src/security/authorizes.rs#L44) |
| `authorizes.Required` reading principals from binding metadata | `Requires` metadata (`#[meta(Requires::roles([..]))]`) checked with the filter's own principals | ✅ | Metadata is type-erased, so principals travel in a `Requires` value rather than one value per principal. | [`security/authorizes.rs`](miruken/src/security/authorizes.rs#L206) |
| Authorization constraints | `with_constraint(..).authorize(..)`, constrained `#[policy(Authorizes, ..)]` | ✅ | See §4. | [`security/authorizes.rs`](miruken/src/security/authorizes.rs#L52) |
| `login.Context`, `NewFlow`, `Module`, `ModuleEntry`, `Login`/`Logout` | `login::Context::new(flow)` (returns `Result`), `Module` trait, `async login/logout` | ✅ | | [`security/login.rs`](miruken/src/security/login.rs#L311)<br>[`security/login.rs`](miruken/src/security/login.rs#L76) |
| `login/callback` `Name`/`Password` handlers | `NameCallback`/`PasswordCallback` commands, `NameHandler`/`PasswordHandler` | ✅ | | [`security/login.rs`](miruken/src/security/login.rs#L461)<br>[`security/login.rs`](miruken/src/security/login.rs#L564) |
| `security/password` | `password` module, constant-time `Credentials` | ✅ | | [`security/password.rs`](miruken/src/security/password.rs#L54) |
| `security/jwt` | `jwt` module (`jwt` feature); `sub` becomes an `Id`, groups parsed as `Group`; `scp` or `scope` | ✅ | `iss` and `aud`, when configured, and `nbf` are checked as in Go. Differences are listed in the README. | [`security/jwt.rs`](miruken/src/security/jwt.rs#L464) |
| `security/jwt/jwks` (keyfunc) | `jwks::JwksCache` (`jwks` feature, `reqwest`) | ✅ | Needs a tokio runtime. | [`security/jwt/jwks.rs`](miruken/src/security/jwt/jwks.rs#L32) |

## 20. HTTP (`api/http`, `httpsrv`, `auth`, `openapi`) → `miruken-http` crate

| Go | Rust | Status | Notes | Source |
|---|---|---|---|---|
| `http.Router`, `Policy`, `PolicyFunc`, `Pipeline`, `Client`, `BasicAuth`, `Format` | client router for `http(s)` routes, `HttpPolicy`, `WithClient` | ✅ | | [`client.rs`](miruken-http/src/client.rs#L177)<br>[`client.rs`](miruken-http/src/client.rs#L337)<br>[`client.rs`](miruken-http/src/client.rs#L302) |
| `http.Options` via `BuildUp` | `HttpOptions` as `Options`: `ctx.with_options(..)`, `Setup::with_options(..)` | ✅ | Options stored in the context are still read, after the layers', for one release. | [`client.rs`](miruken-http/src/client.rs#L108) |
| `httpsrv.PolyHandler` (`/process`, `/publish`) | `miruken_http::router(ctx)` (axum) | ✅ | `/publish` really publishes; Go treats it as process, which looks like a bug. | [`server.rs`](miruken-http/src/server.rs#L112) |
| `StatusCodeMapper` per error type | one `#[maps(to = "http:status-code")]` on `&Error` | ✅ | | [`server.rs`](miruken-http/src/server.rs#L502) |
| `httpsrv.H[..]`, `M[..]`, `Handler`, `Middleware`, `Use(..)`, `Pipe(..)` (resolve http handlers and middleware through miruken) | `HttpHandler`, `HttpMiddleware`, `handler::<T>()`, `middleware::<M>()`, `use_(..)`, `Pipeline`; `Inject<D>` in axum handlers; `request_scope(ctx)` layer + `RequestContext` extractor | ✅ | A method with any arguments, found by reflection, is an axum handler with `Inject` here. | [`handler.rs`](miruken-http/src/handler.rs#L101)<br>[`handler.rs`](miruken-http/src/handler.rs#L132)<br>[`handler.rs`](miruken-http/src/handler.rs#L599)<br>[`scope.rs`](miruken-http/src/scope.rs#L48) |
| `ListenAndServe`, `Config`, `Api(..)` | `serve(ctx, ServerConfig)`, `Server`, `app(&ctx)` | ✅ | Go's `ListenAndServe` ignores its config, which looks like a bug. | [`serve.rs`](miruken-http/src/serve.rs#L155)<br>[`serve.rs`](miruken-http/src/serve.rs#L62) |
| Response format negotiated from `Accept`; `api.Content` and multipart bodies | `#[maps]` between `Message` and `Vec<u8>` by `Content-Type` and `Accept`; `PartContainer` and `Part` messages and responses; `HttpOptions::format` | ✅ | | [`server.rs`](miruken-http/src/server.rs#L253)<br>[`server.rs`](miruken-http/src/server.rs#L392)<br>[`client.rs`](miruken-http/src/client.rs#L462) |
| `auth.Authentication`, `Basic`/`Bearer` (+`InRealm`), `WithFlow`, `WithFlowAlias`, `Required`, `auth.Feature` | `auth` module with realms and flows, 401/403; a layer, an `HttpMiddleware` and a feature; `with_flow_alias` | ✅ | A challenge is sent per configured scheme. | [`auth.rs`](miruken-http/src/auth.rs#L219) |
| `openapi.Feature`: documents from every handler binding, one per Go module, `/process/<name>` operations | `ApiSchema` as a feature: the messages of every `#[handles]` method, from `MessageSchema` binding metadata; one OpenAPI 3.1 document with `/process/<name>` operations | ✅ | Messages need `JsonSchema` and a json id; `register` adds others. One document instead of one per module. | [`openapi.rs`](miruken-http/src/openapi.rs#L89)<br>[`api/schema.rs`](miruken/src/api/schema.rs#L94) |
| `openapi.Config` (OAuth for Swagger UI), `ScopeMap`, `ExtraComponents`, `servers` from the request, `ui.Handler` | `Config`, `scope_map()`, `component::<T>()`, `base(..)`; `docs_router(ctx)`: `/openapi.json` with `servers`, `/docs` from the binary (`swagger-ui` feature) or a CDN | ✅ | `Config` also becomes the document's security schemes. `Surrogates` has no counterpart: implement `JsonSchema`. | [`openapi.rs`](miruken-http/src/openapi.rs#L147)<br>[`openapi.rs`](miruken-http/src/openapi.rs#L1070) |

---

## Summary

Tasks M12 and M18 checked the rows by running both libraries and exchanging messages between them over http. M13 to M17
closed what M12 found: the most specific binding first, the order of instances, types and contexts, the `null`s Go
writes, typed elements of `[]any` messages, and calling functions with resolved arguments. M18 ran those again, and
authentication, JWT and JWKS, configuration, logging and OpenAPI for the first time. No row is ⚠️.

Every case of miruken-go's tests has a Rust test, or a comment in the nearest Rust test file saying why it can't apply;
the README's Tests section lists those.

Not ported, because Rust can't express it or makes it moot (➖):
- promises and `either` (native `async` and `Result`)
- runtime reflection helpers (`runtime_test.go`, `internal/*`), `BindingParser`/`HandlerInfoFactory` (the macro parses bindings at compile time; `Setup::observe` ports the observers)
- `Trampoline`, `Composition`, `SuppressDispatch` and the `Can..` opt-outs (plumbing; the composer's layers give the behaviour)
- nil slices encoded as `null` (Rust has no nil `Vec`; use `Option<Vec<T>>`)
- zero values for a missing configuration path (serde has none; use `Option<T>`)
- `maps` overrides inside nested polymorphic json fields (serde gives them no context)
- multipart over readers and writers (bodies are in memory on both sides)
