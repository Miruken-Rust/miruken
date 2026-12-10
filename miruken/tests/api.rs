//! The api package. Ports miruken-go `api/test/{message,stash,schedule,route}_test.go`.

use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use miruken::api::{self, Message, Routed, Routes};
use miruken::{
    block_on, handler, BoxFuture, Deferred, Error, Filter, HandleContext, Instance, Next, Outcome,
    Setup,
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
    async fn launch(&self, launch: &Launch) -> String {
        if launch.missile == "Tomahawk" {
            panic!("launch misfire: {}", launch.missile);
        }
        LAUNCH_CODES.fetch_add(1, Ordering::SeqCst).to_string()
    }

    #[handles]
    fn track(&self, track: &MissileTracked) {
        track.count.fetch_add(1, Ordering::SeqCst);
    }
}

#[derive(Default)]
struct PresidentHandler;

#[handler]
impl PresidentHandler {
    #[handles]
    fn track(&self, track: &MissileTracked) {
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
    block_on(api::post(&ctx, &Launch { missile: "Patriot" })).unwrap();
}

#[test]
fn send() {
    let ctx = message_ctx();
    let code: String = block_on(api::send(&ctx, &Launch { missile: "Patriot" })).unwrap();
    assert!(!code.is_empty());
}

#[test]
fn send_panic_becomes_an_error() {
    let ctx = message_ctx();
    let err = block_on(api::send::<String>(
        &ctx,
        &Launch {
            missile: "Tomahawk",
        },
    ))
    .unwrap_err();
    assert_eq!(err.to_string(), "send: panic: launch misfire: Tomahawk");
}

#[test]
fn publish_reaches_every_handler() {
    block_on(async {
        let ctx = message_ctx();
        let code: String = api::send(&ctx, &Launch { missile: "Patriot" })
            .await
            .unwrap();
        assert!(!code.is_empty());
        let tracked = MissileTracked::default();
        api::publish(&ctx, &tracked).await.unwrap();
        assert_eq!(tracked.count.load(Ordering::SeqCst), 2);
        // Publishing what nobody handles is fine.
        api::publish(&ctx, &42u8).await.unwrap();
    })
}

#[test]
fn untyped_messages() {
    block_on(async {
        let ctx = message_ctx();
        let code = api::send_message(&ctx, &Message::new(Launch { missile: "Patriot" }))
            .await
            .unwrap();
        assert!(code.get::<String>().is_some());
        let tracked = Message::new(MissileTracked::default());
        api::publish_message(&ctx, &tracked).await.unwrap();
        assert_eq!(
            tracked
                .get::<MissileTracked>()
                .unwrap()
                .count
                .load(Ordering::SeqCst),
            2
        );
        let unit = api::send_message(&ctx, &tracked).await.unwrap();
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
    fn next<'a>(
        &'a self,
        ctx: &'a HandleContext<'a>,
        next: Next<'a>,
    ) -> BoxFuture<'a, Result<Outcome, Error>> {
        let cancel = ctx.callback.input::<CancelOrder>().expect("CancelOrder");
        api::stash_put(ctx.composer, Order::new(cancel.order_id));
        next.pipe()
    }
}

#[derive(Default)]
struct OrderHandler;

#[handler]
impl OrderHandler {
    #[handles]
    #[filter(CancelOrderFilter)]
    fn cancel(&self, _cancel: &CancelOrder, order: Arc<Order>) -> Arc<Order> {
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
    let order = api::stash_put(&ctx, Order::new(1));
    assert!(Arc::ptr_eq(&order, &api::stash_get::<Order>(&ctx).unwrap()));
}

#[test]
fn stash_get_or_put() {
    block_on(async {
        let ctx = stash_ctx();
        let order = api::stash_get_or_put(&ctx, Order::new(1));
        assert!(Arc::ptr_eq(
            &order,
            &api::stash_get_or_put(&ctx, Order::new(2))
        ));
        assert_eq!(api::stash_get::<Order>(&ctx).unwrap().id, 1);

        let made = api::stash_get_or_put_with(&ctx, || async { Ok(String::from("made")) })
            .await
            .unwrap();
        assert_eq!(*made, "made");
        let again = api::stash_get_or_put_with::<String, _, _>(&ctx, || async {
            unreachable!("already stashed")
        })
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
    fn probe(&self, probe: &InStash, composer: miruken::Composer) {
        (probe.0)(&composer);
    }
}

fn with_child_stash(
    ctx: &miruken::Context,
    f: impl Fn(&miruken::Composer) + Send + Sync + 'static,
) {
    block_on(api::post(ctx, &InStash(Box::new(f)))).unwrap();
}

#[test]
fn stash_drop() {
    let ctx = Setup::new().handler::<StashProbe>().build();
    with_child_stash(&ctx, |child| {
        api::stash_put(child, Order::new(1));
        assert!(api::stash_drop::<Order>(child));
        assert!(api::stash_get::<Order>(child).is_none());
    });
}

#[test]
fn stash_cascades_to_enclosing_stashes() {
    let ctx = Setup::new().handler::<StashProbe>().build();
    let order = api::stash_put(&ctx, Order::new(1));
    with_child_stash(&ctx, move |child| {
        assert!(Arc::ptr_eq(
            &order,
            &api::stash_get::<Order>(child).unwrap()
        ));
    });
}

#[test]
fn stash_hide() {
    let ctx = Setup::new().handler::<StashProbe>().build();
    api::stash_put(&ctx, Order::new(1));
    with_child_stash(&ctx, |child| {
        api::stash_hide::<Order>(child);
        assert!(api::stash_get::<Order>(child).is_none());
    });
    assert!(
        api::stash_get::<Order>(&ctx).is_some(),
        "hidden only inside the call"
    );
}

#[test]
fn stash_values_are_provided() {
    block_on(async {
        let ctx = stash_ctx();
        let order = api::stash_put(&ctx, Order::new(1));
        let provided = ctx.require::<Order>().await.unwrap();
        assert!(Arc::ptr_eq(&order, &provided));
    })
}

#[test]
fn stash_access_from_filter() {
    block_on(async {
        let ctx = stash_ctx();
        let order: Arc<Order> = api::send(&ctx, &CancelOrder { order_id: 1 }).await.unwrap();
        assert_eq!(order.id, 1);
        assert_eq!(*order.status.lock().unwrap(), OrderStatus::Canceled);
        assert!(
            api::stash_get::<Order>(&ctx).is_none(),
            "the call's stash is gone afterwards"
        );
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
    async fn quote(&self, quote: &GetStockQuote) -> Result<StockQuote, Error> {
        if quote.symbol == "EX" {
            return Err(Error::Invalid("stock exchange is down".into()));
        }
        Ok(StockQuote {
            symbol: quote.symbol.into(),
            value: quote.symbol.len() as f64 + 1.0,
        })
    }

    #[handles]
    fn sell(&self, sell: &SellStock) -> Result<(), Error> {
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
        let result: api::ScheduledResult = api::send(&ctx, &batch).await.unwrap();
        assert_eq!(fold(&result.responses), ["APPL", "MSFT", "GOOGL"]);
        let variadic = api::sequential(&ctx, quotes(&["APPL", "MSFT", "GOOGL"]))
            .await
            .unwrap();
        assert_eq!(fold(&variadic), ["APPL", "MSFT", "GOOGL"]);
    })
}

#[test]
fn sequential_stops_at_first_failure() {
    block_on(async {
        let ctx = schedule_ctx();
        let responses = api::sequential(&ctx, quotes(&["APPL", "EX", "EX"]))
            .await
            .unwrap();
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
        let result: api::ScheduledResult = api::send(&ctx, &batch).await.unwrap();
        assert_eq!(fold(&result.responses), ["APPL", "MSFT", "GOOGL"]);
        let variadic = api::concurrent(&ctx, quotes(&["APPL", "MSFT", "GOOGL"]))
            .await
            .unwrap();
        assert_eq!(fold(&variadic), ["APPL", "MSFT", "GOOGL"]);
    })
}

#[test]
fn concurrent_reports_every_failure() {
    block_on(async {
        let ctx = schedule_ctx();
        let single = api::concurrent(&ctx, quotes(&["APPL", "EX", "GOOGL"]))
            .await
            .unwrap();
        assert_eq!(fold(&single), ["APPL", "stock exchange is down", "GOOGL"]);
        let multiple = api::concurrent(&ctx, quotes(&["APPL", "EX", "EX"]))
            .await
            .unwrap();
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
        let responses = api::concurrent(&ctx, [Message::new(api::Published(tracked.clone()))])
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
    fn trash(&self, routed: &Routed, trash: Arc<Trash>) {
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
        let reply = api::send_routed(&ctx, &api::route_to(get_quote.clone(), "trash"))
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
        api::post(&ctx, &api::route_to(sell.clone(), "trash"))
            .await
            .unwrap();
        assert_eq!(trash.items()[0].get::<SellStock>(), Some(&sell));
    })
}

#[test]
fn route_pass_through() {
    block_on(async {
        let ctx = route_ctx();
        let reply = api::send_routed(
            &ctx,
            &api::route_to(GetStockQuote { symbol: "GOOGL" }, "pass-through"),
        )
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
        let routed = api::route_to(GetStockQuote { symbol: "GOOGL" }, "NoWhere");
        assert!(matches!(
            api::send_routed(&ctx, &routed).await,
            Err(Error::NotHandled { .. })
        ));
    })
}

#[test]
fn route_scheme_parsing() {
    assert_eq!(api::route_to((), "http://host/api").scheme(), "http");
    assert_eq!(api::route_to((), "trash").scheme(), "trash");
    assert!(Routes::schemes(["HTTP", "https"]).satisfies(&api::route_to((), "http://x")));
}

#[test]
fn route_batch_requests() {
    block_on(async {
        let ctx = route_ctx();
        let trash = ctx.require::<Trash>().await.unwrap();
        let get_quote = GetStockQuote { symbol: "GOOGL" };
        let pending = ctx
            .batch(|batch| {
                let routed = api::route_to(get_quote.clone(), "trash");
                async move { api::send_routed(&batch, &routed).await.unwrap() }
            })
            .await
            .unwrap();
        let err = pending.await.unwrap_err();
        assert_eq!(err.to_string(), api::MISSING_RESPONSE);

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
        let (googl, appl): (Deferred<Instance>, Deferred<Instance>) = ctx
            .batch(|batch| async move {
                let a = api::send_routed(
                    &batch,
                    &api::route_to(GetStockQuote { symbol: "GOOGL" }, "pass-through"),
                )
                .await
                .unwrap();
                let b = api::send_routed(
                    &batch,
                    &api::route_to(GetStockQuote { symbol: "APPL" }, "pass-through"),
                )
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
    })
}

#[test]
fn route_batch_reports_individual_failures() {
    block_on(async {
        let ctx = route_ctx();
        let (ok, bad) = ctx
            .batch(|batch| async move {
                let ok = api::send_routed(
                    &batch,
                    &api::route_to(GetStockQuote { symbol: "MSFT" }, "pass-through"),
                )
                .await
                .unwrap();
                let bad = api::send_routed(
                    &batch,
                    &api::route_to(GetStockQuote { symbol: "EX" }, "pass-through"),
                )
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
