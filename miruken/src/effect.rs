use std::any::Any;
use std::sync::Arc;

use crate::{BoxFuture, Composer, Error, HandleContext};

/// An action performed after a handler method succeeds (Go's `miruken.Effect`):
/// usually I/O such as saving, sending or publishing. Return effects with
/// [`Effects`].
///
/// Effects run in order, after the method returned a handled result, with the same
/// [`HandleContext`] filters see. A failing effect fails the callback.
///
/// ```
/// use std::sync::{Mutex, PoisonError};
/// use miruken::{BoxFuture, Effect, Error, HandleContext};
///
/// struct SendEmail { to: String }
///
/// #[derive(Default)]
/// struct Outbox(Mutex<Vec<String>>);
///
/// impl Effect for SendEmail {
///     fn apply<'a>(&'a self, ctx: &'a HandleContext<'a>) -> BoxFuture<'a, Result<(), Error>> {
///         Box::pin(async move {
///             let outbox = ctx.composer.require::<Outbox>().await?;
///             outbox.0.lock().unwrap_or_else(PoisonError::into_inner).push(self.to.clone());
///             Ok(())
///         })
///     }
/// }
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
pub trait Effect: Send + Sync + 'static {
    fn apply<'a>(&'a self, ctx: &'a HandleContext<'a>) -> BoxFuture<'a, Result<(), Error>>;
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
    effects: Vec<Box<dyn Effect>>,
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

    /// Cascades a command to every handler that accepts it (Go's `cascade.Publish`).
    pub fn publish<C: Any + Send + Sync>(self, event: C) -> Self {
        self.effect(Cascade::new().greedy().command(event))
    }

    /// Cascades several commands of one type, in order.
    pub fn commands<C: Any + Send + Sync>(self, commands: impl IntoIterator<Item = C>) -> Self {
        self.effect(Cascade::new().commands(commands))
    }

    pub fn len(&self) -> usize {
        self.effects.len()
    }

    pub fn is_empty(&self) -> bool {
        self.effects.is_empty()
    }

    /// The result and the effects to apply (used by generated code).
    pub fn into_parts(self) -> (T, Vec<Box<dyn Effect>>) {
        (self.value, self.effects)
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

/// Applies `effects` in order; failures become hard errors so a cascade that is not
/// handled fails the callback instead of making its handler look unmatched.
pub(crate) async fn apply(
    ctx: &HandleContext<'_>,
    effects: &[Box<dyn Effect>],
) -> Result<(), Error> {
    for effect in effects {
        effect.apply(ctx).await.map_err(|e| {
            if e.is_soft() {
                Error::Failed(Arc::new(e))
            } else {
                e
            }
        })?;
    }
    Ok(())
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

/// The standard [`Effect`] for sending follow-up commands (Go's `miruken.Cascade` /
/// `cascade.Handle`), through the composer that handled the original callback.
#[derive(Default)]
pub struct Cascade {
    messages: Vec<Box<dyn Cascaded>>,
    greedy: bool,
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

    /// Send every command to every handler that accepts it.
    pub fn greedy(mut self) -> Self {
        self.greedy = true;
        self
    }
}

impl Effect for Cascade {
    fn apply<'a>(&'a self, ctx: &'a HandleContext<'a>) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            for message in &self.messages {
                message.send(ctx.composer, self.greedy).await?;
            }
            Ok(())
        })
    }
}
