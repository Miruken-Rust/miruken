//! Effects: what a handler asks to be done after it succeeds (Go's `effect.go` and
//! `effect` package).
//!
//! Return them with [`Effects`]. [`Async`] runs one on another thread, [`Detached`] runs
//! one in the background, [`Group`] runs several at the same time, and [`ensure`] erases
//! an effect's type.

use std::any::Any;
use std::fmt;
use std::future::Future;
use std::sync::Arc;

use futures::channel::oneshot;

use crate::api::guarded;
use crate::batch::in_current_batches;
use crate::layer::Layer;
use crate::rt::{overlap, Spawn};
use crate::{Binding, BoxFuture, Callback, Composer, Constraint, Error, HandleContext};

/// An action performed after a handler method succeeds (Go's `miruken.Effect`):
/// usually I/O such as saving, sending or publishing. Return effects with
/// [`Effects`].
///
/// Effects run after the method returned a handled result, with the same
/// [`HandleContext`] filters see. They start in order, and one that waits lets the next
/// one start, so effects that wait overlap. A failing effect fails the callback. If it
/// fails without waiting, the effects after it don't start; those already started finish.
///
/// ```
/// use std::sync::{Mutex, PoisonError};
/// use miruken::{Effect, Error, HandleContext};
///
/// struct SendEmail { to: String }
///
/// #[derive(Default)]
/// struct Outbox(Mutex<Vec<String>>);
///
/// impl Effect for SendEmail {
///     async fn apply(&self, ctx: &HandleContext<'_>) -> Result<(), Error> {
///         let outbox = ctx.composer().require::<Outbox>().await?;
///         outbox.0.lock().unwrap_or_else(PoisonError::into_inner).push(self.to.clone());
///         Ok(())
///     }
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not an effect",
    label = "not an `Effect`",
    note = "implement `miruken::Effect` for it, or send it as a command with `Effects::command`"
)]
pub trait Effect: Send + Sync + 'static {
    fn apply(&self, ctx: &HandleContext<'_>) -> impl Future<Output = Result<(), Error>> + Send;
}

/// The object-safe form of [`Effect`] that [`Effects`] stores.
trait DynEffect: Send + Sync {
    fn dyn_apply<'a>(&'a self, ctx: &'a HandleContext<'a>) -> BoxFuture<'a, Result<(), Error>>;
}

impl<E: Effect> DynEffect for E {
    fn dyn_apply<'a>(&'a self, ctx: &'a HandleContext<'a>) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.apply(ctx))
    }
}

/// An effect whose type is erased, made by [`ensure`]. Clones share the effect.
#[derive(Clone)]
#[must_use = "effects only run when returned from a handler method"]
pub struct AnyEffect(Arc<dyn DynEffect>);

/// Erases the type of `effect`, so different effects fit in one collection, such as the
/// items of [`Effects::group`] (Go's `effect.Ensure`). Go checks at runtime whether a
/// value can be an effect; here a value that can't doesn't compile.
pub fn ensure(effect: impl Effect) -> AnyEffect {
    AnyEffect(Arc::new(effect))
}

impl Effect for AnyEffect {
    async fn apply(&self, ctx: &HandleContext<'_>) -> Result<(), Error> {
        self.0.dyn_apply(ctx).await
    }
}

impl fmt::Debug for AnyEffect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AnyEffect").finish_non_exhaustive()
    }
}

/// The effects returned with a handler result, applied by generated code.
pub struct EffectList(Vec<Box<dyn DynEffect>>);

impl fmt::Debug for EffectList {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "EffectList({} effects)", self.0.len())
    }
}

/// A handler result plus [`Effect`]s to apply once the handler succeeded (Go's
/// multiple return values such as `(Reservation, *cascade.Messages)`).
///
/// ```ignore
/// #[handles]
/// fn reserve(&self, cmd: &ReserveSeats) -> Effects<Reservation> {
///     let reservation = /* .. */;
///     Effects::new(reservation)
///         .command(SeatReserved { .. })      // cascade to the first handler
///         .publish(ReservationMade { .. })   // cascade to every handler
///         .effect(SendEmail { .. })          // any custom effect
/// }
/// ```
///
/// `Effects<T>` may be wrapped in `Option` / `Result` and works for any policy; effects
/// are skipped when the result is not handled or is an error. For commands without a
/// result use `Effects<()>` (or just `Effects`).
#[must_use = "effects only run when returned from a handler method"]
pub struct Effects<T = ()> {
    value: T,
    effects: Vec<Box<dyn DynEffect>>,
}

impl<T: fmt::Debug> fmt::Debug for Effects<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Effects")
            .field("value", &self.value)
            .field("effects", &self.effects.len())
            .finish()
    }
}

impl<T> Effects<T> {
    pub fn new(value: T) -> Self {
        Effects {
            value,
            effects: Vec::new(),
        }
    }

    /// Adds any effect.
    pub fn effect(mut self, effect: impl Effect) -> Self {
        self.effects.push(Box::new(effect));
        self
    }

    /// Cascades a command to the first handler that accepts it (Go's `cascade.Post`).
    pub fn command<C: Any + Send + Sync>(self, command: C) -> Self {
        self.effect(Cascade::new().command(command))
    }

    /// Cascades an event to every handler that accepts it; none is fine (Go's
    /// `cascade.Publish`).
    pub fn publish<C: Any + Send + Sync>(self, event: C) -> Self {
        self.effect(Cascade::new().publish(event))
    }

    /// Cascades several commands of one type. They start in order; those that wait overlap.
    pub fn commands<C: Any + Send + Sync>(self, commands: impl IntoIterator<Item = C>) -> Self {
        self.effect(Cascade::new().commands(commands))
    }

    /// Adds effects that all start, even if one fails, as one [`Group`]. [`ensure`]
    /// effects of different types.
    pub fn group<E: Effect>(self, effects: impl IntoIterator<Item = E>) -> Self {
        self.effect(effects.into_iter().fold(Group::new(), Group::effect))
    }

    pub fn len(&self) -> usize {
        self.effects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.effects.is_empty()
    }

    /// The result and the effects to apply (used by generated code).
    pub fn into_parts(self) -> (T, EffectList) {
        (self.value, EffectList(self.effects))
    }
}

impl Effects<()> {
    /// No result, only effects.
    pub fn none() -> Self {
        Effects::new(())
    }
}

impl Default for Effects<()> {
    fn default() -> Self {
        Effects::none()
    }
}

/// Applies `effects`, overlapping those that wait (see [`overlap`]), and fails with the
/// first failure in order. Failures become hard errors so a cascade that is not handled
/// fails the callback instead of making its handler look unmatched.
pub(crate) async fn apply(ctx: &HandleContext<'_>, effects: &EffectList) -> Result<(), Error> {
    let mut effects = effects.0.iter();
    let next = || effects.next().map(|effect| effect.dyn_apply(ctx));
    let results = overlap(next, Result::is_err).await;
    results.into_iter().collect::<Result<(), _>>().map_err(|e| {
        if e.is_soft() {
            Error::Failed(Arc::new(e))
        } else {
            e
        }
    })
}

trait Cascaded: Send + Sync {
    fn send<'a>(&'a self, composer: &'a Composer, greedy: bool)
        -> BoxFuture<'a, Result<(), Error>>;
}

struct Message<C>(C);

impl<C: Any + Send + Sync> Cascaded for Message<C> {
    fn send<'a>(
        &'a self,
        composer: &'a Composer,
        greedy: bool,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            if greedy {
                composer.command_all(&self.0).await
            } else {
                composer.command(&self.0).await
            }
        })
    }
}

/// A message for every handler, or none.
struct Event<C>(C);

impl<C: Any + Send + Sync> Cascaded for Event<C> {
    fn send<'a>(
        &'a self,
        composer: &'a Composer,
        _greedy: bool,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(composer.publish(&self.0))
    }
}

/// The standard [`Effect`] for sending follow-up commands and events (Go's
/// `miruken.Cascade` / `cascade.Handle`, and `cascade.Publish`), through the composer that
/// handled the original callback, or through the one given to
/// [`with_handler`](Self::with_handler).
///
/// Messages are sent in order. One whose handler waits lets the next be sent, so they
/// overlap as effects do; one that fails without waiting keeps the rest from being sent.
#[derive(Default)]
#[must_use]
pub struct Cascade {
    messages: Vec<Box<dyn Cascaded>>,
    greedy: bool,
    handler: Option<Composer>,
    constraints: Vec<Arc<dyn Constraint>>,
}

impl Cascade {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn command<C: Any + Send + Sync>(mut self, command: C) -> Self {
        self.messages.push(Box::new(Message(command)));
        self
    }

    pub fn commands<C: Any + Send + Sync>(mut self, commands: impl IntoIterator<Item = C>) -> Self {
        for command in commands {
            self.messages.push(Box::new(Message(command)));
        }
        self
    }

    /// Publishes `event` to every handler that accepts it, as [`Composer::publish`]
    /// does; none is fine (Go's `cascade.Publish`).
    pub fn publish<C: Any + Send + Sync>(mut self, event: C) -> Self {
        self.messages.push(Box::new(Event(event)));
        self
    }

    /// Send every command to every handler that accepts it. Unlike
    /// [`publish`](Self::publish), a command that nothing handles is still an error.
    pub fn greedy(mut self) -> Self {
        self.greedy = true;
        self
    }

    /// Send the commands through `composer` instead of the composer that handled the
    /// original callback (Go's `Cascade.WithHandler`).
    pub fn with_handler(mut self, composer: Composer) -> Self {
        self.handler = Some(composer);
        self
    }

    /// Send every message, commands and events alike, requiring `constraint`: only
    /// bindings declaring a constraint that satisfies it answer (Go's
    /// `Cascade.WithConstraints`). Call it again to require several.
    ///
    /// As with [`Composer::with_constraint`], it doesn't apply to the nested calls the
    /// handlers make.
    ///
    /// ```
    /// use miruken::constraint::Named;
    /// use miruken::{block_on, handles, Cascade, Effects, Error, Setup};
    ///
    /// struct Order;
    /// struct Ship;
    ///
    /// #[handles]
    /// fn order(_: &Order) -> Effects {
    ///     Effects::none().effect(
    ///         Cascade::new().command(Ship).with_constraint(Named::new("express")),
    ///     )
    /// }
    ///
    /// #[handles]
    /// fn standard(_: &Ship) -> Result<(), Error> {
    ///     Err(Error::Invalid("too slow".into()))
    /// }
    ///
    /// #[handles(named = "express")]
    /// fn express(_: &Ship) {}
    ///
    /// let ctx = Setup::new()
    ///     .handler::<order>()
    ///     .handler::<standard>()
    ///     .handler::<express>()
    ///     .build();
    /// block_on(ctx.command(&Order))?;
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn with_constraint(mut self, constraint: impl Constraint) -> Self {
        self.constraints.push(Arc::new(constraint));
        self
    }
}

impl Effect for Cascade {
    async fn apply(&self, ctx: &HandleContext<'_>) -> Result<(), Error> {
        let composer = self.handler.as_ref().unwrap_or(ctx.composer());
        let composer = self
            .constraints
            .iter()
            .fold(composer.clone(), |composer, constraint| {
                composer.with_layer(Layer::Constraint(constraint.clone()))
            });
        let mut messages = self.messages.iter();
        let next = || messages.next().map(|m| m.send(&composer, self.greedy));
        let results = overlap(next, Result::is_err).await;
        results.into_iter().collect()
    }
}

impl fmt::Debug for Cascade {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Cascade")
            .field("messages", &self.messages.len())
            .field("greedy", &self.greedy)
            .field("handler", &self.handler.is_some())
            .field("constraints", &self.constraints)
            .finish()
    }
}

/// Several effects as one (Go's `effect.Group`). They start in order and run
/// concurrently on the current task; the group finishes when all of them have, and then
/// fails with the first failure in the order they were added.
///
/// Effects added to [`Effects`] directly overlap too, but one that fails without waiting
/// keeps those after it from starting. A group always starts, and finishes, all of its
/// effects.
///
/// ```
/// use miruken::effect::Group;
/// use miruken::{Cascade, Effects};
///
/// struct Audit;
/// struct Notify;
///
/// let effects = Effects::new(42).effect(
///     Group::new()
///         .effect(Cascade::new().command(Audit))
///         .effect(Cascade::new().command(Notify)),
/// );
/// assert_eq!(effects.len(), 1);
/// ```
#[derive(Default)]
#[must_use = "effects only run when returned from a handler method"]
pub struct Group {
    effects: Vec<Box<dyn DynEffect>>,
}

impl Group {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an effect.
    pub fn effect(mut self, effect: impl Effect) -> Self {
        self.effects.push(Box::new(effect));
        self
    }
}

impl Effect for Group {
    async fn apply(&self, ctx: &HandleContext<'_>) -> Result<(), Error> {
        let running = self.effects.iter().map(|effect| effect.dyn_apply(ctx));
        futures::future::join_all(running)
            .await
            .into_iter()
            .collect()
    }
}

impl fmt::Debug for Group {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Group")
            .field("effects", &self.effects.len())
            .finish()
    }
}

/// What a spawned effect sees of the call that returned it: a copy of its
/// [`HandleContext`], without what the callback borrows.
struct Spawned {
    composer: Composer,
    callback: Callback<'static>,
    binding: Binding,
    handler: &'static str,
    greedy: bool,
}

impl Spawned {
    fn new(ctx: &HandleContext<'_>, composer: Composer) -> Self {
        Spawned {
            composer,
            callback: ctx.callback().detached(),
            binding: ctx.binding().detached(),
            handler: ctx.handler(),
            greedy: ctx.greedy(),
        }
    }

    async fn spawner(&self) -> Result<Arc<dyn Spawn>, Error> {
        self.composer
            .resolve::<dyn Spawn>()
            .await?
            .ok_or(Error::NoSpawner)
    }

    async fn apply(&self, effect: &AnyEffect) -> Result<(), Error> {
        let Spawned {
            composer,
            callback,
            binding,
            handler,
            greedy,
        } = self;
        let ctx = HandleContext::new(callback, binding, handler, composer, *greedy);
        effect.apply(&ctx).await
    }
}

/// Runs an effect on the [`Spawn`] service and waits for it: the callback finishes after
/// it does, and fails if it fails (Go's `effect.Async`). For an effect the callback
/// doesn't wait for, use [`Detached`].
///
/// Effects that wait overlap without it. What it adds is another thread, if the service
/// has one, as Go's goroutine does: an effect that blocks its thread or computes for long
/// doesn't hold up the effects next to it, or the rest of the caller's task.
///
/// It needs a [`Spawn`] service, such as `rt::TokioSpawn` (`tokio` feature); without
/// one the callback fails with [`Error::NoSpawner`]. An effect that panics fails the
/// callback with [`Panicked`](crate::api::Panicked), and one that the service drops before
/// it finishes (a runtime shutting down, say) with [`Error::EffectDropped`].
///
/// The effect can't borrow from the call, so it gets a copy of the [`HandleContext`]
/// whose callback has no input or attachment. Put what it needs in the effect itself.
/// Once spawned, it runs to its end even if the call is cancelled.
///
/// ```ignore
/// Effects::new(id).effect(Async::new(WriteReport { path }))
/// ```
#[derive(Clone)]
#[must_use = "effects only run when returned from a handler method"]
pub struct Async {
    effect: AnyEffect,
}

impl Async {
    pub fn new(effect: impl Effect) -> Self {
        Async {
            effect: ensure(effect),
        }
    }
}

impl Effect for Async {
    async fn apply(&self, ctx: &HandleContext<'_>) -> Result<(), Error> {
        // The call waits, so the effect stays part of it: its composer keeps the batch,
        // and the resolution chain that finds dependency cycles.
        let spawned = Spawned::new(ctx, ctx.composer().clone());
        let spawner = spawned.spawner().await?;
        let effect = self.effect.clone();
        let (finished, result) = oneshot::channel();
        spawner.spawn(Box::pin(in_current_batches(async move {
            let result = guarded("effect", spawned.apply(&effect)).await;
            // Nobody listens if the call was cancelled.
            let _ = finished.send(result);
        })));
        result.await.unwrap_or(Err(Error::EffectDropped))
    }
}

impl fmt::Debug for Async {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Async").finish_non_exhaustive()
    }
}

type OnError = Arc<dyn Fn(Error) + Send + Sync>;

/// Runs an effect in the background: the callback finishes without waiting for it. Go has
/// no counterpart; its `effect.Async` is [`Async`], which the callback waits for.
///
/// It needs a [`Spawn`] service, such as `rt::TokioSpawn` (`tokio` feature); without
/// one the callback fails with [`Error::NoSpawner`].
///
/// The effect outlives the call, so it gets a copy of the [`HandleContext`] whose
/// callback has no input or attachment, and whose composer is outside any batch. Put
/// what it needs in the effect itself. It also can't fail the callback: handle its
/// failure with [`on_error`](Detached::on_error). Otherwise the `logs` feature logs it,
/// and without that feature it is dropped.
///
/// ```ignore
/// Effects::new(id).effect(Detached::new(SendEmail { to }).on_error(|e| eprintln!("{e}")))
/// ```
#[derive(Clone)]
#[must_use = "effects only run when returned from a handler method"]
pub struct Detached {
    effect: AnyEffect,
    on_error: Option<OnError>,
}

impl Detached {
    pub fn new(effect: impl Effect) -> Self {
        Detached {
            effect: ensure(effect),
            on_error: None,
        }
    }

    /// Calls `handler` if the effect fails.
    pub fn on_error(mut self, handler: impl Fn(Error) + Send + Sync + 'static) -> Self {
        self.on_error = Some(Arc::new(handler));
        self
    }

    fn failed(&self, error: Error) {
        if let Some(handler) = &self.on_error {
            return handler(error);
        }
        #[cfg(feature = "logs")]
        tracing::error!(error = %error, "detached effect failed");
    }
}

impl Effect for Detached {
    async fn apply(&self, ctx: &HandleContext<'_>) -> Result<(), Error> {
        let composer = ctx.composer().detached().with_batch(None);
        let spawned = Spawned::new(ctx, composer);
        let spawner = spawned.spawner().await?;
        let this = self.clone();
        spawner.spawn(Box::pin(async move {
            if let Err(e) = spawned.apply(&this.effect).await {
                this.failed(e);
            }
        }));
        Ok(())
    }
}

impl fmt::Debug for Detached {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Detached")
            .field("on_error", &self.on_error.is_some())
            .finish_non_exhaustive()
    }
}
