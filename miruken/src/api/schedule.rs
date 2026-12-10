//! Batches of untyped messages (Go's `api/schedule.go`).

use super::{publish_message, send, send_message, Message, Response};
use crate::rt::join_all;
use crate::{handler, BoxFuture, Composer, Error};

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
#[derive(Default)]
pub struct Scheduler;

#[handler(single)]
impl Scheduler {
    /// Interleaves the requests on the current task (no executor needed); each gets
    /// its own stash.
    #[handles]
    async fn concurrent(&self, batch: &ConcurrentBatch, composer: Composer) -> ScheduledResult {
        let futures = batch
            .requests
            .iter()
            .map(|m| Box::pin(send_message(&composer, m)) as BoxFuture<'_, Response>)
            .collect();
        ScheduledResult {
            responses: join_all(futures).await,
        }
    }

    #[handles]
    async fn sequential(&self, batch: &SequentialBatch, composer: Composer) -> ScheduledResult {
        let mut responses = Vec::with_capacity(batch.requests.len());
        for request in &batch.requests {
            let response = send_message(&composer, request).await;
            let failed = response.is_err();
            responses.push(response);
            if failed {
                break;
            }
        }
        ScheduledResult { responses }
    }

    #[handles]
    async fn publish(&self, published: &Published, composer: Composer) -> Result<(), Error> {
        publish_message(&composer, &published.0).await
    }
}

/// Sends `requests` in order, stopping after the first failure (Go's
/// `api.Sequential`).
pub async fn sequential(
    composer: &Composer,
    requests: impl IntoIterator<Item = Message>,
) -> Result<Vec<Response>, Error> {
    let batch = SequentialBatch {
        requests: requests.into_iter().collect(),
    };
    Ok(send::<ScheduledResult>(composer, &batch).await?.responses)
}

/// Sends `requests` concurrently and reports every outcome (Go's `api.Concurrent`).
pub async fn concurrent(
    composer: &Composer,
    requests: impl IntoIterator<Item = Message>,
) -> Result<Vec<Response>, Error> {
    let batch = ConcurrentBatch {
        requests: requests.into_iter().collect(),
    };
    Ok(send::<ScheduledResult>(composer, &batch).await?.responses)
}
