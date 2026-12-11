//! Batches of untyped messages (Go's `api/schedule.go`).

use super::{Message, Response};
use crate::{handler, Composer, Error, HandleContext, Instance, Key};

/// Requests to run concurrently; every response (or failure) is reported.
#[derive(Clone, Debug, Default)]
pub struct ConcurrentBatch {
    pub requests: Vec<Message>,
}

/// Requests to run in order, stopping after the first failure.
#[derive(Clone, Debug, Default)]
pub struct SequentialBatch {
    pub requests: Vec<Message>,
}

/// Marks a message to be published to every handler.
#[derive(Clone, Debug)]
pub struct Published(pub Message);

/// The responses of a scheduled batch, in request order.
#[derive(Debug, Default)]
pub struct ScheduledResult {
    pub responses: Vec<Response>,
}

/// Runs [`ConcurrentBatch`], [`SequentialBatch`] and [`Published`] messages.
/// Installed by [`api::Feature`](super::Feature).
#[derive(Debug, Default)]
pub struct Scheduler;

#[handler(single)]
impl Scheduler {
    /// Interleaves the requests on the current task (no executor needed); each gets
    /// its own stash.
    #[handles]
    async fn concurrent(batch: &ConcurrentBatch, composer: Composer) -> ScheduledResult {
        let requests = batch.requests.iter().map(|m| composer.send_message(m));
        ScheduledResult {
            responses: futures::future::join_all(requests).await,
        }
    }

    #[handles]
    async fn sequential(batch: &SequentialBatch, composer: Composer) -> ScheduledResult {
        let mut responses = Vec::with_capacity(batch.requests.len());
        for request in &batch.requests {
            let response = composer.send_message(request).await;
            let failed = response.is_err();
            responses.push(response);
            if failed {
                break;
            }
        }
        ScheduledResult { responses }
    }

    #[handles]
    async fn publish(published: &Published, composer: Composer) -> Result<(), Error> {
        composer.publish_message(&published.0).await
    }

    /// A new, empty api type by its Go name (Go's `Scheduler.New`):
    /// `ctx.create_key::<ConcurrentBatch>("api.ConcurrentBatch")`. A `Published`
    /// holds a `()` message.
    #[creates(
        key = "api.ConcurrentBatch",
        key = "api.SequentialBatch",
        key = "api.ScheduledResult",
        key = "api.Published"
    )]
    fn create(ctx: &HandleContext<'_>) -> Option<Instance> {
        let Key::Name(name) = ctx.key() else {
            return None;
        };
        Some(match &**name {
            "api.ConcurrentBatch" => Instance::new(ConcurrentBatch::default()),
            "api.SequentialBatch" => Instance::new(SequentialBatch::default()),
            "api.ScheduledResult" => Instance::new(ScheduledResult::default()),
            "api.Published" => Instance::new(Published(Message::new(()))),
            _ => return None,
        })
    }
}

/// Scheduling (Go's `api.Sequential` / `api.Concurrent`); needs the
/// [`Scheduler`] (installed by [`api::Feature`](super::Feature)).
impl Composer {
    /// Sends `requests` in order, stopping after the first failure.
    pub async fn sequential(
        &self,
        requests: impl IntoIterator<Item = Message>,
    ) -> Result<Vec<Response>, Error> {
        let batch = SequentialBatch {
            requests: requests.into_iter().collect(),
        };
        Ok(self.send::<ScheduledResult>(&batch).await?.responses)
    }

    /// Sends `requests` concurrently and reports every outcome.
    pub async fn concurrent(
        &self,
        requests: impl IntoIterator<Item = Message>,
    ) -> Result<Vec<Response>, Error> {
        let batch = ConcurrentBatch {
            requests: requests.into_iter().collect(),
        };
        Ok(self.send::<ScheduledResult>(&batch).await?.responses)
    }
}
