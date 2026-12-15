//! Routing messages to named destinations (Go's `api/route.go`).
//!
//! A [`Routed`] message carries a route such as `"trash"` or `"http://host/api"`.
//! Handlers for `Routed` declare the schemes they serve with the [`Routes`] filter:
//!
//! ```ignore
//! #[handles]
//! #[filter(instance = Routes::scheme("trash"))]
//! fn trash(routed: &Routed) { /* .. */ }
//! ```
//!
//! Sending a `Routed` always answers with a [`Deferred<Instance>`](Deferred):
//! settled right away normally, or when the batch completes inside
//! [`Composer::batch`](Composer::batch), where routed messages are grouped
//! per route and sent as one [`ConcurrentBatch`] each.

use std::sync::Mutex;

use super::schedule::ScheduledResult;
use super::{flatten, ConcurrentBatch, Message, Published};
use crate::{
    handler, Batcher, Composer, Deferred, Error, Filter, Fulfill, HandleContext, Instance, Next,
    Outcome,
};

/// A message with a route (Go's `api.Routed`).
#[derive(Clone, Debug)]
pub struct Routed {
    pub message: Message,
    pub route: String,
}

impl Routed {
    /// Wraps `message` for `route` (Go's `api.RouteTo`).
    ///
    /// # Panics
    ///
    /// If `route` is empty.
    pub fn new<M: std::any::Any + Send + Sync>(message: M, route: impl Into<String>) -> Self {
        let route = route.into();
        assert!(!route.is_empty(), "route cannot be empty");
        Routed {
            message: Message::new(message),
            route,
        }
    }

    /// The route's scheme (`"http"` for `"http://host"`), or the whole route.
    pub fn scheme(&self) -> &str {
        match self.route.split_once(':') {
            Some((scheme, _)) if !scheme.is_empty() => scheme,
            _ => &self.route,
        }
    }
}

impl Composer {
    /// Sends a routed message; await the returned `Deferred` for the response.
    pub async fn send_routed(&self, routed: &Routed) -> Result<Deferred<Instance>, Error> {
        self.send::<Deferred<Instance>>(routed).await
    }
}

/// Restricts a `Routed` handler to some schemes and batches routed messages
/// (Go's `api.Routes` filter with `scheme:".."`). Always required, so it runs
/// even on `skip_filters` bindings.
#[derive(Debug)]
#[must_use]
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
        crate::filter::stage::LOGGING - 1
    }

    fn required(&self) -> bool {
        true
    }

    async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        let Some(routed) = ctx.callback().input::<Routed>() else {
            return next.pipe().await;
        };
        if !self.satisfies(routed) {
            return next.abort();
        }
        if let Some(batch) = ctx.composer().batcher::<BatchRouter>() {
            let pending = batch.add(routed, ctx.greedy());
            return Ok(Outcome::Value(Instance::new(pending)));
        }
        let response = match next.pipe().await?.into_parts().0 {
            Outcome::NotHandled => return Ok(Outcome::NotHandled),
            Outcome::Unit => Instance::new(()),
            Outcome::Value(value) => flatten(value),
            Outcome::Many(values) => values
                .into_iter()
                .next()
                .map_or_else(|| Instance::new(()), flatten),
            Outcome::Stop(_) => Instance::new(()),
        };
        Ok(Outcome::Value(Instance::new(Deferred::ready(response))))
    }
}

/// Forwards routed messages with the `pass-through` scheme to this handler graph
/// (Go's `api.PassThroughRouter`).
#[derive(Debug, Default)]
pub struct PassThroughRouter;

#[handler]
impl PassThroughRouter {
    #[handles]
    #[skip_filters]
    #[filter(instance = Routes::scheme("pass-through"))]
    // Spelled out: the macro reads return shapes syntactically, so the `Response`
    // alias would hide the `Result` from it.
    async fn pass(routed: &Routed, composer: Composer) -> Result<Instance, Error> {
        composer.send_message(&routed.message).await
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
    Error::MissingResponse
}

impl Batcher for BatchRouter {
    async fn complete(&self, composer: &Composer) -> Result<(), Error> {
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
            let reply = match composer.send_routed(&routed).await {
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
                        fulfill.reject(Error::BatchCanceled(Box::new(e.clone())));
                    }
                    first_error.get_or_insert(e);
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    }
}
