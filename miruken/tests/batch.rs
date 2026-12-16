//! Batching. Ports miruken-go `test/batch_test.go`.
//!
//! "No Batch After Completed" differs: Go awaits a batched promise in the body of a
//! `BatchAsync`, which completes the batch meanwhile. Here that fails at once
//! (`awaiting_inside_the_batch_fails_instead_of_hanging`), and a batch composer kept after
//! the batch no longer batches (`no_batch_after_completed`).

use std::sync::{Arc, Mutex};

use miruken::{block_on, handler, handles, Batcher, Composer, Deferred, Error, Fulfill, Setup};

struct SendEmail(&'static str);

struct ConfirmSend(&'static str);

struct FailConfirm(&'static str);

/// A confirmation sent over a tagged channel ("email", "sms", ..).
struct Notify {
    channel: &'static str,
    message: &'static str,
}

/// `Sent(None)` = queued in a batch. (A bare `Option` return would mean "not handled".)
#[derive(Debug, PartialEq)]
struct Sent(Option<String>);

/// What actually goes out: one message per send, or one aggregate per batch.
struct DeliverEmails(Vec<String>);

#[derive(Default)]
struct EmailHandler;

#[handler]
impl EmailHandler {
    /// Go: `Send(_ *handles.It, send SendEmail, composer miruken.Handler) any`
    #[handles]
    async fn send(send: &SendEmail, composer: Composer) -> Result<Sent, Error> {
        if let Some(batch) = composer.batcher::<EmailBatcher>() {
            batch.send(send.0);
            return Ok(Sent(None)); // queued
        }
        composer
            .command(&DeliverEmails(vec![send.0.into()]))
            .await?;
        Ok(Sent(Some(send.0.into())))
    }

    /// Go: `ConfirmSend(..) *promise.Promise[any]`
    #[handles]
    fn confirm(confirm: &ConfirmSend, composer: Composer) -> Deferred<String> {
        match composer.batcher::<EmailBatcher>() {
            Some(batch) => batch.confirm(confirm.0),
            None => Deferred::ready(confirm.0.into()),
        }
    }

    #[handles]
    fn fail_confirm(fail: &FailConfirm, composer: Composer) -> Deferred<String> {
        match composer.batcher::<EmailBatcher>() {
            Some(batch) => batch.fail(fail.0),
            None => Deferred::ready(fail.0.into()),
        }
    }
}

/// A pending confirmation and how it will be settled.
type Confirmation = (Fulfill<String>, Result<String, String>);

#[derive(Default)]
struct EmailBatcher {
    messages: Mutex<Vec<String>>,
    confirms: Mutex<Vec<Confirmation>>,
}

impl EmailBatcher {
    fn send(&self, message: &str) {
        self.messages
            .lock()
            .unwrap()
            .push(format!("{message} batch"));
    }

    fn confirm(&self, message: &str) -> Deferred<String> {
        self.messages.lock().unwrap().push(message.into());
        let (fulfill, deferred) = Deferred::new();
        self.confirms
            .lock()
            .unwrap()
            .push((fulfill, Ok(format!("{message} batch"))));
        deferred
    }

    fn fail(&self, _message: &str) -> Deferred<String> {
        let (fulfill, deferred) = Deferred::new();
        self.confirms
            .lock()
            .unwrap()
            .push((fulfill, Err("can't send message".into())));
        deferred
    }
}

impl Batcher for EmailBatcher {
    /// Go: `CompleteBatch(composer)`: settle the promises, send one aggregate and
    /// report it.
    type Output = Vec<String>;

    async fn complete(&self, composer: &Composer) -> Result<Vec<String>, Error> {
        let mut failed = None;
        for (fulfill, outcome) in std::mem::take(&mut *self.confirms.lock().unwrap()) {
            match outcome {
                Ok(value) => fulfill.resolve(value),
                Err(e) => {
                    failed.get_or_insert_with(|| e.clone());
                    fulfill.reject(Error::Invalid(e));
                }
            }
        }
        let messages = std::mem::take(&mut *self.messages.lock().unwrap());
        composer.command(&DeliverEmails(messages.clone())).await?;
        failed.map_or(Ok(messages), |e| Err(Error::Invalid(e)))
    }
}

#[derive(Default)]
struct Mailbox(Mutex<Vec<Vec<String>>>);

#[handler(single)]
impl Mailbox {
    #[handles]
    fn deliver(&self, deliver: &DeliverEmails) {
        self.0.lock().unwrap().push(deliver.0.clone());
    }
}

fn setup() -> miruken::Context {
    Setup::new()
        .handler::<EmailHandler>()
        .handler::<Mailbox>()
        .build()
}

async fn deliveries(ctx: &Composer) -> Vec<Vec<String>> {
    ctx.require::<Mailbox>()
        .await
        .unwrap()
        .0
        .lock()
        .unwrap()
        .clone()
}

#[test]
fn uses_same_batcher() {
    block_on(async {
        let ctx = setup();
        assert!(ctx.batcher::<EmailBatcher>().is_none(), "no batch outside");
        ctx.batch(|batch| async move {
            let a = batch.batcher::<EmailBatcher>().unwrap();
            let b = batch.batcher::<EmailBatcher>().unwrap();
            assert!(Arc::ptr_eq(&a, &b));
            assert!(batch.is_batching());
        })
        .await
        .unwrap();
    })
}

#[test]
fn batches_sends_into_one_delivery() {
    block_on(async {
        let ctx = setup();
        let sent: Sent = ctx.request(&SendEmail("hello")).await.unwrap();
        assert_eq!(sent, Sent(Some("hello".into())));
        assert_eq!(deliveries(&ctx).await, [vec!["hello".to_string()]]);

        ctx.batch(|batch| async move {
            for msg in ["hello", "world"] {
                let queued: Sent = batch.request(&SendEmail(msg)).await.unwrap();
                assert_eq!(queued, Sent(None));
            }
        })
        .await
        .unwrap();
        assert_eq!(
            deliveries(&ctx).await[1],
            ["hello batch".to_string(), "world batch".to_string()]
        );
    })
}

#[test]
fn batched_results_settle_on_completion() {
    block_on(async {
        let ctx = setup();
        let unbatched: Deferred<String> = ctx.request(&ConfirmSend("hello")).await.unwrap();
        assert_eq!(unbatched.await.unwrap(), "hello");

        let pending = ctx
            .batch(|batch| async move {
                let mut pending: Deferred<String> =
                    batch.request(&ConfirmSend("hello")).await.unwrap();
                assert!(!pending.is_settled());
                pending
            })
            .await
            .unwrap();
        assert_eq!(pending.await.unwrap(), "hello batch");
        assert_eq!(deliveries(&ctx).await, [vec!["hello".to_string()]]);

        // Go's "No Batch After Await".
        let after: Deferred<String> = ctx.request(&ConfirmSend("hello")).await.unwrap();
        assert_eq!(after.await.unwrap(), "hello");
    })
}

#[test]
fn batch_fails_when_completion_fails() {
    block_on(async {
        let ctx = setup();
        let mut pending = None;
        let slot = &mut pending;
        let result = ctx
            .batch(|batch| async move {
                *slot = Some(
                    batch
                        .request::<Deferred<String>>(&FailConfirm("hello"))
                        .await
                        .unwrap(),
                );
            })
            .await;
        assert_eq!(result.unwrap_err().to_string(), "can't send message");
        let err = pending.unwrap().await.unwrap_err();
        assert_eq!(err.to_string(), "can't send message");
    })
}

#[test]
fn no_batch_after_completed() {
    block_on(async {
        let ctx = setup();
        let mut kept = None;
        let slot = &mut kept;
        ctx.batch(|batch| async move {
            *slot = Some(batch);
        })
        .await
        .unwrap();
        // The batch composer outlives the batch but no longer batches.
        let batch = kept.unwrap();
        assert!(!batch.is_batching());
        let reply: Deferred<String> = batch.request(&ConfirmSend("hello")).await.unwrap();
        assert_eq!(reply.await.unwrap(), "hello");
    })
}

#[test]
fn awaiting_inside_the_batch_fails_instead_of_hanging() {
    block_on(async {
        let ctx = setup();
        let inner = ctx
            .batch(|batch| async move {
                let pending: Deferred<String> = batch.request(&ConfirmSend("hello")).await.unwrap();
                pending.await
            })
            .await
            .unwrap();
        let err = inner.unwrap_err();
        assert!(
            err.to_string().contains("awaited inside its batch"),
            "{err}"
        );
    })
}

#[test]
fn no_batch_bypasses_the_batch() {
    block_on(async {
        let ctx = setup();
        ctx.batch(|batch| async move {
            let direct = batch.no_batch();
            assert!(!direct.is_batching());
            let reply: Deferred<String> = direct.request(&ConfirmSend("now")).await.unwrap();
            assert_eq!(reply.await.unwrap(), "now", "settled immediately");
        })
        .await
        .unwrap();
        assert_eq!(
            deliveries(&ctx).await,
            Vec::<Vec<String>>::new(),
            "no batcher used"
        );
    })
}

#[test]
fn dropped_fulfill_fails_the_deferred() {
    block_on(async {
        let (fulfill, deferred) = Deferred::<u32>::new();
        drop(fulfill);
        assert!(deferred.await.is_err());
        let (fulfill, deferred) = Deferred::new();
        std::thread::spawn(move || fulfill.resolve(5));
        assert_eq!(deferred.await.unwrap(), 5);
    })
}

// ------------------------------------------------------------------ batch tags (Go's `BatchTag`)

/// Batches only when the batch accepts the notification's channel tag.
#[handles]
fn notify(notify: &Notify, composer: Composer) -> Deferred<String> {
    match composer.batcher_tagged::<EmailBatcher>(notify.channel) {
        Some(batch) => batch.confirm(notify.message),
        None => Deferred::ready(notify.message.into()),
    }
}

fn tagged_setup() -> miruken::Context {
    Setup::new()
        .handler::<notify>()
        .handler::<Mailbox>()
        .build()
}

#[test]
fn untagged_batch_accepts_any_tag() {
    block_on(async {
        let ctx = tagged_setup();
        assert!(
            ctx.batcher_tagged::<EmailBatcher>("email").is_none(),
            "no batch outside"
        );
        ctx.batch(|batch| async move {
            let plain = batch.batcher::<EmailBatcher>().unwrap();
            let email = batch.batcher_tagged::<EmailBatcher>("email").unwrap();
            let sms = batch.batcher_tagged::<EmailBatcher>("sms").unwrap();
            assert!(Arc::ptr_eq(&plain, &email));
            assert!(Arc::ptr_eq(&plain, &sms));
        })
        .await
        .unwrap();
    })
}

#[test]
fn tagged_batch_only_batches_its_tags() {
    block_on(async {
        let ctx = tagged_setup();
        let (email, sms) = ctx
            .batch_tagged(["email"], |batch| async move {
                assert!(batch.is_batching());
                assert!(batch.batcher_tagged::<EmailBatcher>("email").is_some());
                assert!(batch.batcher_tagged::<EmailBatcher>("sms").is_none());
                // An untagged request still gets the batch's batcher.
                assert!(batch.batcher::<EmailBatcher>().is_some());

                let mut email: Deferred<String> = batch
                    .request(&Notify {
                        channel: "email",
                        message: "hello",
                    })
                    .await
                    .unwrap();
                assert!(!email.is_settled(), "email is batched");
                let mut sms: Deferred<String> = batch
                    .request(&Notify {
                        channel: "sms",
                        message: "hi",
                    })
                    .await
                    .unwrap();
                assert!(sms.is_settled(), "sms is handled immediately");
                (email, sms)
            })
            .await
            .unwrap();
        assert_eq!(sms.await.unwrap(), "hi");
        assert_eq!(email.await.unwrap(), "hello batch");
    })
}

#[test]
fn tagged_batcher_completes() {
    block_on(async {
        let ctx = tagged_setup();
        ctx.batch_tagged(["email", "fax"], |batch| async move {
            for (channel, message) in [("email", "a"), ("sms", "b"), ("fax", "c")] {
                let _: Deferred<String> =
                    batch.request(&Notify { channel, message }).await.unwrap();
            }
        })
        .await
        .unwrap();
        // One delivery from the batcher's completion, holding only the tagged channels.
        assert_eq!(
            deliveries(&ctx).await,
            [vec!["a".to_string(), "c".to_string()]]
        );
    })
}

// --- batchers that are also handlers (Go's `batchHandler.Handle` → `batch.Handle`) ------

/// A request answered differently inside a batch.
struct Quote(&'static str);

#[derive(Debug, PartialEq)]
struct Quoted(String);

#[handles]
fn quote_now(quote: &Quote) -> Quoted {
    Quoted(format!("{} now", quote.0))
}

/// Collects quotes in a batch and answers for them itself.
#[derive(Default)]
struct QuoteBatcher {
    quotes: Mutex<Vec<String>>,
    completed: Mutex<Vec<String>>,
}

#[handler]
impl QuoteBatcher {
    #[handles]
    fn quote(&self, quote: &Quote) -> Quoted {
        self.quotes.lock().unwrap().push(quote.0.into());
        Quoted(format!("{} batched", quote.0))
    }
}

impl Batcher for QuoteBatcher {
    type Output = ();

    async fn complete(&self, _composer: &Composer) -> Result<(), Error> {
        let quotes = std::mem::take(&mut *self.quotes.lock().unwrap());
        self.completed.lock().unwrap().extend(quotes);
        Ok(())
    }
}

#[test]
fn batchers_can_be_handlers() {
    block_on(async {
        let ctx = Setup::new().handler::<quote_now>().build();
        let (batcher, quoted) = ctx
            .batch(|batch| async move {
                // Before the batcher is in the batch, the registered handler answers.
                let before = batch.request::<Quoted>(&Quote("a")).await.unwrap();
                let batcher = batch.batch_handler::<QuoteBatcher>().unwrap();
                let during = batch.request::<Quoted>(&Quote("b")).await.unwrap();
                let again = batch.request::<Quoted>(&Quote("c")).await.unwrap();
                // Asking again returns the same batcher.
                assert!(Arc::ptr_eq(
                    &batcher,
                    &batch.batch_handler::<QuoteBatcher>().unwrap()
                ));
                (batcher, vec![before, during, again])
            })
            .await
            .unwrap();
        assert_eq!(
            quoted,
            [
                Quoted("a now".into()),
                Quoted("b batched".into()),
                Quoted("c batched".into())
            ]
        );
        assert_eq!(*batcher.completed.lock().unwrap(), ["b", "c"]);

        // Outside a batch the registered handler answers.
        let after = ctx.request::<Quoted>(&Quote("d")).await.unwrap();
        assert_eq!(after, Quoted("d now".into()));
        assert!(ctx.batch_handler::<QuoteBatcher>().is_none());
    })
}

#[test]
fn batch_handlers_share_greedy_commands_and_skip_no_batch() {
    block_on(async {
        let ctx = Setup::new().handler::<quote_now>().build();
        ctx.batch(|batch| async move {
            let batcher = batch.batch_handler::<QuoteBatcher>().unwrap();
            // A batcher first fetched as a plain batcher becomes a handler too.
            let plain = batch.batcher::<QuoteBatcher>().unwrap();
            assert!(Arc::ptr_eq(&batcher, &plain));
            // `no_batch` bypasses the batch handler.
            let direct = batch.no_batch().request::<Quoted>(&Quote("x")).await;
            assert_eq!(direct.unwrap(), Quoted("x now".into()));
            // A greedy command reaches the batcher and the registered handler.
            batch.command_all(&Quote("y")).await.unwrap();
            assert_eq!(*batcher.quotes.lock().unwrap(), ["y"]);
        })
        .await
        .unwrap();
    })
}

// --- completion results (Go's `Batch` returning `[]any`) --------------------------------

#[test]
fn batch_returns_completion_results() {
    block_on(async {
        let ctx = setup();
        // Go's "Batch".
        let (queued, results) = ctx
            .batch_with_results(|batch| async move {
                batch.request::<Sent>(&SendEmail("hello")).await.unwrap()
            })
            .await
            .unwrap();
        assert_eq!(queued, Sent(None));
        assert_eq!(results.len(), 1);
        assert_eq!(*results[0].get::<Vec<String>>().unwrap(), ["hello batch"]);

        // Go's "Batch Async".
        let (pending, results) = ctx
            .batch_with_results(|batch| async move {
                batch
                    .request::<Deferred<String>>(&ConfirmSend("hello"))
                    .await
                    .unwrap()
            })
            .await
            .unwrap();
        assert_eq!(pending.await.unwrap(), "hello batch");
        assert_eq!(results.len(), 1);
        assert_eq!(*results[0].get::<Vec<String>>().unwrap(), ["hello"]);

        // No batcher, no results.
        let ((), results) = ctx.batch_with_results(|_| async {}).await.unwrap();
        assert!(results.is_empty());
    })
}

#[test]
fn completion_results_follow_the_order_batchers_were_used() {
    block_on(async {
        let ctx = setup();
        let ((), results) = ctx
            .batch_with_results(|batch| async move {
                batch.batcher::<QuoteBatcher>().unwrap();
                batch.batcher::<EmailBatcher>().unwrap().send("a");
                batch.batcher::<QuoteBatcher>().unwrap();
            })
            .await
            .unwrap();
        assert_eq!(results.len(), 2);
        assert!(results[0].is::<()>());
        assert_eq!(*results[1].get::<Vec<String>>().unwrap(), ["a batch"]);
    })
}

#[test]
fn a_failed_batch_has_no_results() {
    block_on(async {
        let ctx = setup();
        let mut quotes = None;
        let slot = &mut quotes;
        let result = ctx
            .batch_with_results(|batch| async move {
                batch.batcher::<EmailBatcher>().unwrap().fail("x");
                let batcher = batch.batcher::<QuoteBatcher>().unwrap();
                batcher.quotes.lock().unwrap().push("q".into());
                *slot = Some(batcher);
            })
            .await;
        assert_eq!(result.unwrap_err().to_string(), "can't send message");
        // The other batcher still completed.
        assert_eq!(*quotes.unwrap().completed.lock().unwrap(), ["q"]);
    })
}

#[test]
fn tagged_batches_return_completion_results() {
    block_on(async {
        let ctx = tagged_setup();
        let ((), results) = ctx
            .batch_tagged_with_results(["email"], |batch| async move {
                for (channel, message) in [("email", "a"), ("sms", "b")] {
                    let _: Deferred<String> =
                        batch.request(&Notify { channel, message }).await.unwrap();
                }
            })
            .await
            .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(*results[0].get::<Vec<String>>().unwrap(), ["a"]);
    })
}
