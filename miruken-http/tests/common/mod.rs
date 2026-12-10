//! Messages and handlers shared by the server and client tests.
#![allow(dead_code)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use miruken::validates::Outcome;
use miruken::{handler, Error};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct GetQuote {
    pub symbol: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct StockQuote {
    pub symbol: String,
    pub value: u32,
}

/// A command (no response).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct SellStock {
    pub symbol: String,
    pub shares: u32,
}

/// Published to every handler.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct StockSold {
    pub symbol: String,
}

/// Registered, but no handler accepts it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Unhandled {
    pub id: u32,
}

/// Its handler panics.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Explode {}

pub fn feature() -> miruken_http::Feature {
    miruken_http::Feature::new()
        .register::<GetQuote>("test.GetQuote")
        .register::<StockQuote>("test.StockQuote")
        .register::<SellStock>("test.SellStock")
        .register::<StockSold>("test.StockSold")
        .register::<Unhandled>("test.Unhandled")
        .register::<Explode>("test.Explode")
}

/// Counts `StockSold` notifications (two handlers each count once).
#[derive(Debug, Default)]
pub struct Sold(pub AtomicUsize);

impl Sold {
    pub fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

#[derive(Default)]
pub struct StockHandler;

#[handler]
impl StockHandler {
    #[handles]
    fn quote(get: &GetQuote) -> Result<StockQuote, Error> {
        if get.symbol.is_empty() {
            let mut outcome = Outcome::default();
            outcome.add_error("Symbol", "Symbol is required");
            return Err(Error::Validation(Box::new(outcome)));
        }
        if get.symbol == "EX" {
            return Err(Error::Invalid("stock exchange is down".into()));
        }
        Ok(StockQuote {
            symbol: get.symbol.clone(),
            value: get.symbol.len() as u32 * 10,
        })
    }

    #[handles]
    fn sell(_: &SellStock) {}

    #[handles]
    fn sold(_: &StockSold, sold: Arc<Sold>) {
        sold.0.fetch_add(1, Ordering::SeqCst);
    }

    #[handles]
    fn explode(_: &Explode) {
        panic!("boom");
    }
}

#[derive(Default)]
pub struct AuditHandler;

#[handler]
impl AuditHandler {
    #[handles]
    fn sold(_: &StockSold, sold: Arc<Sold>) {
        sold.0.fetch_add(1, Ordering::SeqCst);
    }
}

/// A server context with the stock handlers and a `Sold` counter.
pub fn server_context() -> (miruken::Context, Arc<Sold>) {
    let ctx = miruken::Setup::new()
        .install(feature())
        .handler::<StockHandler>()
        .handler::<AuditHandler>()
        .build();
    let sold = Arc::new(Sold::default());
    ctx.store_shared(sold.clone());
    (ctx, sold)
}
