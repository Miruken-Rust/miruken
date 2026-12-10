//! Routing messages to named destinations (Go's `api/route.go`).
//!
//! A [`Routed`] message carries a route such as `"trash"` or `"http://host/api"`.
//! Handlers for `Routed` declare the schemes they serve with the [`Routes`] filter:
//!
//! ```ignore
//! #[handles]
//! #[filter(instance = Routes::scheme("trash"))]
//! fn trash(&self, routed: &Routed) { /* .. */ }
//! ```
//!
//! Sending a `Routed` always answers with a [`Deferred<Instance>`](crate::Deferred):
//! settled right away normally, or when the batch completes inside
//! [`Composer::batch`](crate::Composer::batch), where routed messages are grouped
//! per route and sent as one [`ConcurrentBatch`] each.

use std::sync::Mutex;

use super::schedule::ScheduledResult;
use super::{flatten, send, send_message, ConcurrentBatch, Message, Published};
use crate::{
    handler, Batcher, BoxFuture, Composer, Deferred, Error, Filter, Fulfill, HandleContext,
    Instance, Next, Outcome,
};

/// Error message for batched route requests that got no response.
pub const MISSING_RESPONSE: &str = "missing batch response";

/// A message with a route (Go's `api.Routed`).
#[derive(Clone, Debug)]
pub struct Routed {
    pub message: Message,
    pub route: String,
}

impl Routed {
    /// The route's scheme (`"http"` for `"http://host"`), or the whole route.
    pub fn scheme(&self) -> &str {
        match self.route.split_once(':') {
            Some((scheme, _)) if !scheme.is_empty() => scheme,
            _ => &self.route,
        }
    }
}

/// Wraps `message` for `route` (Go's `api.RouteTo`).
pub fn route_to<M: std::any::Any + Send + Sync>(message: M, route: impl Into<String>) -> Routed {
    let route = route.into();
    assert!(!route.is_empty(), "route cannot be empty");
    Routed {
        message: Message::new(message),
        route,
    }
}

/// Sends a routed message; await the returned `Deferred` for the response.
pub async fn send_routed(
    composer: &Composer,
    routed: &Routed,
) -> Result<Deferred<Instance>, Error> {
    send::<Deferred<Instance>>(composer, routed).await
}

/// Restricts a `Routed` handler to some schemes and batches routed messages
/// (Go's `api.Routes` filter with `scheme:".."`). Always required, so it runs
/// even on `skip_filters` bindings.
pub struct Routes {
    schemes: Vec<String>,
}

impl Routes {
    pub fn scheme(scheme: impl Into<String>) -> Self {
        Self::schemes([scheme])
    }

    pub fn schemes<S: Into<String>>(schemes: impl IntoIterator<Item = S>) -> Self {
        let schemes: Vec<String> = schemes.into_iter().map(Into::into).collect();
        assert!(!schemes.is_empty(), "Routes needs at least one scheme");
        Routes { schemes }
    }

    pub fn satisfies(&self, routed: &Routed) -> bool {
        let scheme = routed.scheme();
        self.schemes.iter().any(|s| s.eq_ignore_ascii_case(scheme))
    }
}

impl Filter for Routes {
    fn order(&self) -> i32 {
        0
    }

    fn required(&self) -> bool {
        true
    }

    fn next<'a>(
        &'a self,
        ctx: &'a HandleContext<'a>,
        next: Next<'a>,
    ) -> BoxFuture<'a, Result<Outcome, Error>> {
        Box::pin(async move {
            let Some(routed) = ctx.callback.input::<Routed>() else {
                return next.pipe().await;
            };
            if !self.satisfies(routed) {
                return next.abort().await;
            }
            if let Some(batch) = ctx.composer.batcher::<BatchRouter>() {
                let pending = batch.add(routed, ctx.greedy);
                return Ok(Outcome::Value(Instance::new(pending)));
            }
            let response = match next.pipe().await? {
                Outcome::NotHandled => return Ok(Outcome::NotHandled),
                Outcome::Unit => Instance::new(()),
                Outcome::Value(value) => flatten(value),
                Outcome::Many(values) => values
                    .into_iter()
                    .next()
                    .map_or_else(|| Instance::new(()), flatten),
            };
            Ok(Outcome::Value(Instance::new(Deferred::ready(response))))
        })
    }
}

/// Forwards routed messages with the `pass-through` scheme to this handler graph
/// (Go's `api.PassThroughRouter`).
#[derive(Default)]
pub struct PassThroughRouter;

#[handler]
impl PassThroughRouter {
    #[handles]
    #[skip_filters]
    #[filter(instance = Routes::scheme("pass-through"))]
    // Spelled out: the macro reads return shapes syntactically, so the `Response`
    // alias would hide the `Result` from it.
    async fn pass(&self, routed: &Routed, composer: Composer) -> Result<Instance, Error> {
        send_message(&composer, &routed.message).await
    }
}

type Pending = (Message, Fulfill<Instance>);

/// Collects routed messages during a batch, one group per route.
#[derive(Default)]
struct BatchRouter {
    groups: Mutex<Vec<(String, Vec<Pending>)>>,
}

impl BatchRouter {
    fn add(&self, routed: &Routed, publish: bool) -> Deferred<Instance> {
        let message = if publish {
            Message::new(Published(routed.message.clone()))
        } else {
            routed.message.clone()
        };
        let (fulfill, deferred) = Deferred::new();
        let mut groups = self
            .groups
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match groups.iter_mut().find(|(route, _)| *route == routed.route) {
            Some((_, group)) => group.push((message, fulfill)),
            None => groups.push((routed.route.clone(), vec![(message, fulfill)])),
        }
        deferred
    }
}

fn missing() -> Error {
    Error::Invalid(MISSING_RESPONSE.into())
}

impl Batcher for BatchRouter {
    fn complete<'a>(&'a self, composer: &'a Composer) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            let groups = std::mem::take(
                &mut *self
                    .groups
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner),
            );
            let mut first_error = None;
            for (route, group) in groups {
                let (messages, fulfills): (Vec<_>, Vec<_>) = group.into_iter().unzip();
                let routed = Routed {
                    message: Message::new(ConcurrentBatch { requests: messages }),
                    route,
                };
                let reply = match send_routed(composer, &routed).await {
                    Ok(pending) => pending.await,
                    Err(e) => Err(e),
                };
                match reply {
                    Ok(reply) => {
                        let responses = reply.get::<ScheduledResult>();
                        let mut responses = responses.as_ref().map(|r| r.responses.iter());
                        for fulfill in fulfills {
                            match responses.as_mut().and_then(Iterator::next) {
                                Some(Ok(value)) => fulfill.resolve(value.clone()),
                                Some(Err(e)) => fulfill.reject(e.clone()),
                                None => fulfill.reject(missing()),
                            }
                        }
                    }
                    Err(e) => {
                        for fulfill in fulfills {
                            fulfill.reject(Error::Invalid(format!("batch canceled: {e}")));
                        }
                        first_error.get_or_insert(e);
                    }
                }
            }
            first_error.map_or(Ok(()), Err)
        })
    }
}
