//! The api package. Ports miruken-go `api/test/{message,stash,schedule,route}_test.go`.
//!
//! Not ported: `feature_test.go` has no cases (it is the generated list of handlers, which
//! each `*_ctx` function below registers itself), and `message_test.go`'s "Success" and
//! "Failure" test `either.FlatMap`/`Match`, which are `Result::and_then` and `match` here.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use miruken::api::{self, Message, RouteReply, Routed, Routes};
use miruken::{
    block_on, handler, handles, Deferred, Error, Filter, HandleContext, Instance, Key, Next,
    Outcome, Setup,
};

// ===================================================================== messages

struct Launch {
    missile: &'static str,
}

#[derive(Default)]
struct MissileTracked {
    count: AtomicUsize,
}

static LAUNCH_CODES: AtomicU64 = AtomicU64::new(1000);

#[derive(Default)]
struct MissionControlHandler;

#[handler]
impl MissionControlHandler {
    #[handles]
    async fn launch(launch: &Launch) -> String {
        if launch.missile == "Tomahawk" {
            panic!("launch misfire: {}", launch.missile);
        }
        LAUNCH_CODES.fetch_add(1, Ordering::SeqCst).to_string()
    }

    #[handles]
    fn track(track: &MissileTracked) {
        track.count.fetch_add(1, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct PresidentHandler;

#[handler]
impl PresidentHandler {
    #[handles]
    fn track(track: &MissileTracked) {
        track.count.fetch_add(1, Ordering::SeqCst);
    }
}

fn message_ctx() -> miruken::Context {
    Setup::new()
        .install(api::Feature)
        .handler::<MissionControlHandler>()
        .handler::<PresidentHandler>()
        .build()
}

#[test]
fn post() {
    let ctx = message_ctx();
    block_on(ctx.post(&Launch { missile: "Patriot" })).unwrap();
}

#[test]
fn send() {
    let ctx = message_ctx();
    let code: String = block_on(ctx.send(&Launch { missile: "Patriot" })).unwrap();
    assert!(!code.is_empty());
}

#[test]
fn send_panic_becomes_an_error() {
    let ctx = message_ctx();
    let err = block_on(ctx.send::<String>(&Launch {
        missile: "Tomahawk",
    }))
    .unwrap_err();
    assert_eq!(err.to_string(), "send: panic: launch misfire: Tomahawk");
}

#[test]
fn send_optional() {
    block_on(async {
        let ctx = message_ctx();
        let code = ctx
            .send_optional::<String>(&Launch { missile: "Patriot" })
            .await
            .unwrap();
        assert!(code.is_some());
        // Nothing handles it.
        assert_eq!(ctx.send_optional::<String>(&42u8).await.unwrap(), None);
        // Handled without a value.
        let tracked = MissileTracked::default();
        assert_eq!(ctx.send_optional::<String>(&tracked).await.unwrap(), None);
        assert_eq!(tracked.count.load(Ordering::SeqCst), 1);
        // `send` still fails.
        let err = ctx.send::<String>(&tracked).await.unwrap_err();
        assert!(matches!(err, Error::NoResponse), "unexpected {err}");
    })
}

#[test]
fn send_optional_keeps_failures() {
    block_on(async {
        let ctx = message_ctx();
        let panicked = ctx
            .send_optional::<String>(&Launch {
                missile: "Tomahawk",
            })
            .await
            .unwrap_err();
        assert_eq!(
            panicked.to_string(),
            "send: panic: launch misfire: Tomahawk"
        );
        let wrong = ctx
            .send_optional::<u8>(&Launch { missile: "Patriot" })
            .await
            .unwrap_err();
        assert!(matches!(wrong, Error::TypeMismatch { .. }), "{wrong}");
    })
}

#[test]
fn publish_reaches_every_handler() {
    block_on(async {
        let ctx = message_ctx();
        let code: String = ctx.send(&Launch { missile: "Patriot" }).await.unwrap();
        assert!(!code.is_empty());
        let tracked = MissileTracked::default();
        ctx.publish(&tracked).await.unwrap();
        assert_eq!(tracked.count.load(Ordering::SeqCst), 2);
        // Publishing what nobody handles is fine.
        ctx.publish(&42u8).await.unwrap();
    })
}

#[test]
fn untyped_messages() {
    block_on(async {
        let ctx = message_ctx();
        let code = ctx
            .send_message(&Message::new(Launch { missile: "Patriot" }))
            .await
            .unwrap();
        assert!(code.get::<String>().is_some());
        let tracked = Message::new(MissileTracked::default());
        ctx.publish_message(&tracked).await.unwrap();
        assert_eq!(
            tracked
                .get::<MissileTracked>()
                .unwrap()
                .count
                .load(Ordering::SeqCst),
            2
        );
        let unit = ctx.send_message(&tracked).await.unwrap();
        assert!(unit.is::<()>(), "commands respond with ()");
    })
}

// ===================================================================== stash

#[derive(Debug, PartialEq, Clone, Copy)]
enum OrderStatus {
    Created,
    Canceled,
}

#[derive(Debug)]
struct Order {
    id: u32,
    status: Mutex<OrderStatus>,
}

impl Order {
    fn new(id: u32) -> Self {
        Order {
            id,
            status: Mutex::new(OrderStatus::Created),
        }
    }
}

struct CancelOrder {
    order_id: u32,
}

/// Go's `CancelOrderFilter`: stashes the order for the handler to inject.
#[derive(Default)]
struct CancelOrderFilter;

#[handler]
impl CancelOrderFilter {}

impl Filter for CancelOrderFilter {
    async fn next(&self, ctx: &HandleContext<'_>, next: Next<'_>) -> Result<Outcome, Error> {
        let cancel = ctx.callback().input::<CancelOrder>().expect("CancelOrder");
        ctx.composer().stash().put(Order::new(cancel.order_id));
        next.pipe().await
    }
}

#[derive(Default)]
struct OrderHandler;

#[handler]
impl OrderHandler {
    #[handles]
    #[filter(CancelOrderFilter)]
    fn cancel(_cancel: &CancelOrder, order: Arc<Order>) -> Arc<Order> {
        *order.status.lock().unwrap() = OrderStatus::Canceled;
        order
    }
}

fn stash_ctx() -> miruken::Context {
    Setup::new()
        .install(api::Feature)
        .handler::<OrderHandler>()
        .handler::<CancelOrderFilter>()
        .build()
}

#[test]
fn stash_put_and_get() {
    let ctx = stash_ctx();
    let order = ctx.stash().put(Order::new(1));
    assert!(Arc::ptr_eq(&order, &ctx.stash().get::<Order>().unwrap()));
}

#[test]
fn stash_get_or_put() {
    block_on(async {
        let ctx = stash_ctx();
        let order = ctx.stash().get_or_put(Order::new(1));
        assert!(Arc::ptr_eq(&order, &ctx.stash().get_or_put(Order::new(2))));
        assert_eq!(ctx.stash().get::<Order>().unwrap().id, 1);

        let made = ctx
            .stash()
            .get_or_put_with(|| async { Ok(String::from("made")) })
            .await
            .unwrap();
        assert_eq!(*made, "made");
        let again = ctx
            .stash()
            .get_or_put_with::<String, _, _>(|| async { unreachable!("already stashed") })
            .await
            .unwrap();
        assert!(Arc::ptr_eq(&made, &again));
    })
}

/// Go's handler2 = `AddHandlers(handler1, NewStash(false))`: here, a stash scope
/// created by a handler while it handles a message.
struct InStash(Box<dyn Fn(&miruken::Composer) + Send + Sync>);

#[derive(Default)]
struct StashProbe;

#[handler]
impl StashProbe {
    #[handles]
    fn probe(probe: &InStash, composer: miruken::Composer) {
        probe.0(&composer);
    }
}

fn with_child_stash(
    ctx: &miruken::Context,
    f: impl Fn(&miruken::Composer) + Send + Sync + 'static,
) {
    block_on(ctx.post(&InStash(Box::new(f)))).unwrap();
}

#[test]
fn stash_drop() {
    let ctx = Setup::new().handler::<StashProbe>().build();
    with_child_stash(&ctx, |child| {
        child.stash().put(Order::new(1));
        assert!(child.stash().remove::<Order>());
        assert!(child.stash().get::<Order>().is_none());
    });
}

#[test]
fn stash_cascades_to_enclosing_stashes() {
    let ctx = Setup::new().handler::<StashProbe>().build();
    let order = ctx.stash().put(Order::new(1));
    with_child_stash(&ctx, move |child| {
        assert!(Arc::ptr_eq(&order, &child.stash().get::<Order>().unwrap()));
    });
}

#[test]
fn stash_hide() {
    let ctx = Setup::new().handler::<StashProbe>().build();
    ctx.stash().put(Order::new(1));
    with_child_stash(&ctx, |child| {
        child.stash().hide::<Order>();
        assert!(child.stash().get::<Order>().is_none());
    });
    assert!(
        ctx.stash().get::<Order>().is_some(),
        "hidden only inside the call"
    );
}

#[test]
fn stash_values_are_provided() {
    block_on(async {
        let ctx = stash_ctx();
        let order = ctx.stash().put(Order::new(1));
        let provided = ctx.require::<Order>().await.unwrap();
        assert!(Arc::ptr_eq(&order, &provided));
    })
}

#[test]
fn stash_access_from_filter() {
    block_on(async {
        let ctx = stash_ctx();
        let order: Arc<Order> = ctx.send(&CancelOrder { order_id: 1 }).await.unwrap();
        assert_eq!(order.id, 1);
        assert_eq!(*order.status.lock().unwrap(), OrderStatus::Canceled);
        assert!(
            ctx.stash().get::<Order>().is_none(),
            "the call's stash is gone afterwards"
        );
    })
}

/// Go's "Unmanaged": nothing creates a stash implicitly.
#[test]
fn stash_is_not_created() {
    let ctx = stash_ctx();
    let err = block_on(ctx.create::<api::Stash<'static>>()).unwrap_err();
    assert!(matches!(err, Error::NotHandled { .. }), "{err:?}");
}

// Go's stash test has no keyed cases; these repeat the typed ones above by name.

#[test]
fn stash_keys_are_independent() {
    let ctx = stash_ctx();
    let stash = ctx.stash();
    let first = stash.put_key("first", Order::new(1));
    let second = stash.put_key(String::from("second"), Order::new(2));
    assert!(Arc::ptr_eq(&first, &stash.get_key("first").unwrap()));
    assert!(Arc::ptr_eq(&second, &stash.get_key("second").unwrap()));
    assert!(stash.get::<Order>().is_none(), "names aren't types");
    assert!(stash.get_key::<Order>("third").is_none());
    assert!(stash.get_key::<String>("first").is_none(), "another type");

    // The type itself is a key too.
    stash.put(Order::new(3));
    assert_eq!(stash.get_key::<Order>(Key::of::<Order>()).unwrap().id, 3);

    let replaced = stash.put_key("first", Order::new(4));
    assert!(Arc::ptr_eq(&replaced, &stash.get_key("first").unwrap()));

    let shared: Arc<dyn std::fmt::Debug + Send + Sync> = Arc::new(5);
    stash.put_key_shared("debug", shared);
    let shared = stash.get_key::<dyn std::fmt::Debug + Send + Sync>("debug");
    assert_eq!(format!("{:?}", shared.unwrap()), "5");
}

#[test]
fn stash_get_or_put_key() {
    block_on(async {
        let ctx = stash_ctx();
        let stash = ctx.stash();
        let order = stash.get_or_put_key("order", Order::new(1));
        assert!(Arc::ptr_eq(
            &order,
            &stash.get_or_put_key("order", Order::new(2))
        ));
        assert_eq!(stash.get_or_put_key("other", Order::new(3)).id, 3);

        let err = stash
            .get_or_put_key_with::<String, _, _>("made", || async {
                Err(Error::Invalid("not yet".into()))
            })
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "not yet");
        assert!(stash.get_key::<String>("made").is_none());
        let made = stash
            .get_or_put_key_with("made", || async { Ok(String::from("made")) })
            .await
            .unwrap();
        let again = stash
            .get_or_put_key_with::<String, _, _>("made", || async {
                unreachable!("already stashed")
            })
            .await
            .unwrap();
        assert!(Arc::ptr_eq(&made, &again));
    })
}

#[test]
fn stash_keys_cascade_hide_and_drop() {
    let ctx = Setup::new().handler::<StashProbe>().build();
    let order = ctx.stash().put_key("order", Order::new(1));
    with_child_stash(&ctx, move |child| {
        let stash = child.stash();
        let get = || stash.get_key::<Order>("order");
        assert!(Arc::ptr_eq(&order, &get().unwrap()));
        assert!(!stash.remove_key("order"), "only from the nearest stash");
        stash.put_key("order", Order::new(2));
        assert_eq!(get().unwrap().id, 2);
        assert!(stash.remove_key("order"));
        assert_eq!(get().unwrap().id, 1);
        stash.hide_key("order");
        assert!(get().is_none());
    });
    assert_eq!(ctx.stash().get_key::<Order>("order").unwrap().id, 1);
    assert!(ctx.stash().remove_key("order"));
    assert!(!ctx.stash().remove_key("order"));
    assert!(ctx.stash().get_key::<Order>("order").is_none());
}

struct CompareOrders;

#[handles]
fn compare_orders(
    _: &CompareOrders,
    #[key("old")] old: Arc<Order>,
    #[key("new")] new: Option<Arc<Order>>,
) -> (u32, Option<u32>) {
    (old.id, new.map(|o| o.id))
}

#[test]
fn stash_keys_are_injected() {
    block_on(async {
        let ctx = Setup::new().handler::<compare_orders>().build();
        ctx.stash().put_key("old", Order::new(1));
        let ids: (u32, Option<u32>) = ctx.send(&CompareOrders).await.unwrap();
        assert_eq!(ids, (1, None));
        ctx.stash().put_key("new", Order::new(2));
        let ids: (u32, Option<u32>) = ctx.send(&CompareOrders).await.unwrap();
        assert_eq!(ids, (1, Some(2)));
        let old = ctx.resolve_key::<Order>("old").await.unwrap();
        assert_eq!(old.unwrap().id, 1);
    })
}

// ===================================================================== schedule

#[derive(Clone, Debug, PartialEq)]
struct StockQuote {
    symbol: String,
    value: f64,
}

#[derive(Clone, Debug, PartialEq)]
struct GetStockQuote {
    symbol: &'static str,
}

#[derive(Clone, Debug, PartialEq)]
struct SellStock {
    symbol: &'static str,
    shares: u32,
}

#[derive(Default)]
struct StockQuoteHandler;

#[handler]
impl StockQuoteHandler {
    #[handles]
    async fn quote(quote: &GetStockQuote) -> Result<StockQuote, Error> {
        if quote.symbol == "EX" {
            return Err(Error::Invalid("stock exchange is down".into()));
        }
        Ok(StockQuote {
            symbol: quote.symbol.into(),
            value: quote.symbol.len() as f64 + 1.0,
        })
    }

    #[handles]
    fn sell(sell: &SellStock) -> Result<(), Error> {
        if sell.symbol == "EX" {
            return Err(Error::Invalid("stock exchange is down".into()));
        }
        Ok(())
    }
}

fn quotes(symbols: &[&'static str]) -> Vec<Message> {
    symbols
        .iter()
        .map(|&symbol| Message::new(GetStockQuote { symbol }))
        .collect()
}

/// Symbol on success, error message on failure (Go's `either.Fold`).
fn fold(responses: &[api::Response]) -> Vec<String> {
    responses
        .iter()
        .map(|r| match r {
            Ok(quote) => quote.get::<StockQuote>().unwrap().symbol.clone(),
            Err(e) => e.to_string(),
        })
        .collect()
}

fn schedule_ctx() -> miruken::Context {
    Setup::new()
        .install(api::Feature)
        .handler::<StockQuoteHandler>()
        .build()
}

#[test]
fn sequential_success() {
    block_on(async {
        let ctx = schedule_ctx();
        let batch = api::SequentialBatch {
            requests: quotes(&["APPL", "MSFT", "GOOGL"]),
        };
        let result: api::ScheduledResult = ctx.send(&batch).await.unwrap();
        assert_eq!(fold(&result.responses), ["APPL", "MSFT", "GOOGL"]);
        let variadic = ctx
            .sequential(quotes(&["APPL", "MSFT", "GOOGL"]))
            .await
            .unwrap();
        assert_eq!(fold(&variadic), ["APPL", "MSFT", "GOOGL"]);
    })
}

#[test]
fn sequential_stops_at_first_failure() {
    block_on(async {
        let ctx = schedule_ctx();
        let responses = ctx.sequential(quotes(&["APPL", "EX", "EX"])).await.unwrap();
        assert_eq!(fold(&responses), ["APPL", "stock exchange is down"]);
    })
}

#[test]
fn concurrent_success() {
    block_on(async {
        let ctx = schedule_ctx();
        let batch = api::ConcurrentBatch {
            requests: quotes(&["APPL", "MSFT", "GOOGL"]),
        };
        let result: api::ScheduledResult = ctx.send(&batch).await.unwrap();
        assert_eq!(fold(&result.responses), ["APPL", "MSFT", "GOOGL"]);
        let variadic = ctx
            .concurrent(quotes(&["APPL", "MSFT", "GOOGL"]))
            .await
            .unwrap();
        assert_eq!(fold(&variadic), ["APPL", "MSFT", "GOOGL"]);
    })
}

#[test]
fn concurrent_reports_every_failure() {
    block_on(async {
        let ctx = schedule_ctx();
        let single = ctx
            .concurrent(quotes(&["APPL", "EX", "GOOGL"]))
            .await
            .unwrap();
        assert_eq!(fold(&single), ["APPL", "stock exchange is down", "GOOGL"]);
        let multiple = ctx.concurrent(quotes(&["APPL", "EX", "EX"])).await.unwrap();
        assert_eq!(
            fold(&multiple),
            ["APPL", "stock exchange is down", "stock exchange is down"]
        );
    })
}

#[test]
fn published_messages_reach_every_handler() {
    block_on(async {
        let ctx = message_ctx();
        let tracked = Message::new(MissileTracked::default());
        let responses = ctx
            .concurrent([Message::new(api::Published(tracked.clone()))])
            .await
            .unwrap();
        assert!(responses[0].is_ok());
        assert_eq!(
            tracked
                .get::<MissileTracked>()
                .unwrap()
                .count
                .load(Ordering::SeqCst),
            2
        );
    })
}

// ===================================================================== routes

#[derive(Default)]
struct Trash(Mutex<Vec<Message>>);

impl Trash {
    fn items(&self) -> Vec<Message> {
        self.0.lock().unwrap().clone()
    }
}

#[handler(single)]
impl Trash {}

#[derive(Default)]
struct TrashHandler;

#[handler]
impl TrashHandler {
    /// Go: `_ *struct{ handles.It; api.Routes `scheme:"trash"` }, routed api.Routed`
    #[handles]
    #[filter(instance = Routes::scheme("trash"))]
    fn trash(routed: &Routed, trash: Arc<Trash>) {
        trash.0.lock().unwrap().push(routed.message.clone());
    }
}

fn route_ctx() -> miruken::Context {
    Setup::new()
        .install(api::Feature)
        .handler::<StockQuoteHandler>()
        .handler::<TrashHandler>()
        .handler::<Trash>()
        .build()
}

#[test]
fn route_requests() {
    block_on(async {
        let ctx = route_ctx();
        let trash = ctx.require::<Trash>().await.unwrap();
        let get_quote = GetStockQuote { symbol: "GOOGL" };
        let reply = ctx
            .send_routed(&Routed::new(get_quote.clone(), "trash"))
            .await
            .unwrap()
            .await
            .unwrap();
        assert!(reply.is::<()>(), "trash has no response");
        let items = trash.items();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].get::<GetStockQuote>(), Some(&get_quote));
    })
}

#[test]
fn route_without_response() {
    block_on(async {
        let ctx = route_ctx();
        let trash = ctx.require::<Trash>().await.unwrap();
        let sell = SellStock {
            symbol: "EX",
            shares: 10,
        };
        ctx.post(&Routed::new(sell.clone(), "trash")).await.unwrap();
        assert_eq!(trash.items()[0].get::<SellStock>(), Some(&sell));
    })
}

#[test]
fn route_pass_through() {
    block_on(async {
        let ctx = route_ctx();
        let reply = ctx
            .send_routed(&Routed::new(
                GetStockQuote { symbol: "GOOGL" },
                "pass-through",
            ))
            .await
            .unwrap()
            .await
            .unwrap();
        let quote = reply.get::<StockQuote>().unwrap();
        assert_eq!(quote.symbol, "GOOGL");
        assert!(quote.value > 0.0);
    })
}

#[test]
fn route_unrecognized() {
    block_on(async {
        let ctx = route_ctx();
        let routed = Routed::new(GetStockQuote { symbol: "GOOGL" }, "NoWhere");
        assert!(matches!(
            ctx.send_routed(&routed).await,
            Err(Error::NotHandled { .. })
        ));
    })
}

#[test]
fn route_scheme_parsing() {
    assert_eq!(Routed::new((), "http://localhost/api").scheme(), "http");
    assert_eq!(Routed::new((), "trash").scheme(), "trash");
    assert!(Routes::schemes(["HTTP", "https"]).satisfies(&Routed::new((), "http://x")));
}

#[test]
fn route_batch_requests() {
    block_on(async {
        let ctx = route_ctx();
        let trash = ctx.require::<Trash>().await.unwrap();
        let get_quote = GetStockQuote { symbol: "GOOGL" };
        let (pending, results) = ctx
            .batch_with_results(|batch| {
                let routed = Routed::new(get_quote.clone(), "trash");
                async move { batch.send_routed(&routed).await.unwrap() }
            })
            .await
            .unwrap();
        let err = pending.await.unwrap_err();
        assert!(matches!(err, Error::MissingResponse), "{err:?}");

        // Go: `[]any{api.RouteReply{Uri: "trash", Responses: []any{}}}`.
        assert_eq!(results.len(), 1);
        let replies = results[0].get::<Vec<RouteReply>>().unwrap();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].uri, "trash");
        assert!(replies[0].responses.is_empty());

        // The trash received one ConcurrentBatch holding the routed request.
        let items = trash.items();
        assert_eq!(items.len(), 1);
        let batch = items[0].get::<api::ConcurrentBatch>().unwrap();
        assert_eq!(batch.requests.len(), 1);
        assert_eq!(batch.requests[0].get::<GetStockQuote>(), Some(&get_quote));
    })
}

#[test]
fn route_batch_pass_through() {
    block_on(async {
        let ctx = route_ctx();
        type Pair = (Deferred<Instance>, Deferred<Instance>);
        let ((googl, appl), results): (Pair, _) = ctx
            .batch_with_results(|batch| async move {
                let a = batch
                    .send_routed(&Routed::new(
                        GetStockQuote { symbol: "GOOGL" },
                        "pass-through",
                    ))
                    .await
                    .unwrap();
                let b = batch
                    .send_routed(&Routed::new(
                        GetStockQuote { symbol: "APPL" },
                        "pass-through",
                    ))
                    .await
                    .unwrap();
                (a, b)
            })
            .await
            .unwrap();
        assert_eq!(
            googl.await.unwrap().get::<StockQuote>().unwrap().symbol,
            "GOOGL"
        );
        assert_eq!(
            appl.await.unwrap().get::<StockQuote>().unwrap().symbol,
            "APPL"
        );
        assert_eq!(results.len(), 1);
        let replies = results[0].get::<Vec<RouteReply>>().unwrap();
        assert_eq!(replies.len(), 1);
        assert_eq!(replies[0].uri, "pass-through");
        let symbols: Vec<_> = replies[0]
            .responses
            .iter()
            .map(|r| {
                r.as_ref()
                    .unwrap()
                    .get::<StockQuote>()
                    .unwrap()
                    .symbol
                    .clone()
            })
            .collect();
        assert_eq!(symbols, ["GOOGL", "APPL"]);
    })
}

#[test]
fn route_batch_reports_individual_failures() {
    block_on(async {
        let ctx = route_ctx();
        let (ok, bad) = ctx
            .batch(|batch| async move {
                let ok = batch
                    .send_routed(&Routed::new(
                        GetStockQuote { symbol: "MSFT" },
                        "pass-through",
                    ))
                    .await
                    .unwrap();
                let bad = batch
                    .send_routed(&Routed::new(GetStockQuote { symbol: "EX" }, "pass-through"))
                    .await
                    .unwrap();
                (ok, bad)
            })
            .await
            .unwrap();
        assert_eq!(
            ok.await.unwrap().get::<StockQuote>().unwrap().symbol,
            "MSFT"
        );
        assert_eq!(bad.await.unwrap_err().to_string(), "stock exchange is down");
    })
}

#[test]
fn route_batch_replies_per_route() {
    block_on(async {
        let ctx = route_ctx();
        let ((), results) = ctx
            .batch_with_results(|batch| async move {
                for (symbol, route) in [
                    ("MSFT", "pass-through"),
                    ("GOOGL", "trash"),
                    ("EX", "pass-through"),
                ] {
                    let routed = Routed::new(GetStockQuote { symbol }, route);
                    batch.send_routed(&routed).await.unwrap();
                }
            })
            .await
            .unwrap();
        let replies = results[0].get::<Vec<RouteReply>>().unwrap();
        let uris: Vec<_> = replies.iter().map(|r| r.uri.as_str()).collect();
        assert_eq!(uris, ["pass-through", "trash"]);
        // A failed message is a failed response, not a failed batch.
        let [ok, bad] = &replies[0].responses[..] else {
            panic!("{replies:?}");
        };
        assert!(ok.as_ref().unwrap().is::<StockQuote>());
        assert_eq!(
            bad.as_ref().unwrap_err().to_string(),
            "stock exchange is down"
        );
    })
}
