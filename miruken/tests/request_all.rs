//! Greedy requests: `request_all` (Go's `handles.RequestAll[T]` / `ExecuteAll`) and
//! `PolicyCall::request_all`.

#![allow(clippy::disallowed_names)]

mod common;

use common::*;
use miruken::{block_on, handler, Error, Maps, Policy, Setup, Variance};

struct Price(u32);

#[derive(Default)]
struct Retail;

#[handler]
impl Retail {
    #[handles]
    fn quote(price: &Price) -> u32 {
        price.0 * 2
    }
}

#[derive(Default)]
struct Wholesale;

#[handler]
impl Wholesale {
    #[handles]
    fn quote(price: &Price) -> u32 {
        price.0 + 1
    }

    /// A second answer from the same handler.
    #[handles]
    fn discount(price: &Price) -> Option<u32> {
        (price.0 > 5).then(|| price.0 - 5)
    }
}

/// Accepts the request without a value.
#[derive(Default)]
struct Audit;

#[handler]
impl Audit {
    #[handles]
    fn record(_price: &Price) {}
}

#[test]
fn collects_every_response_in_order() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<Retail>()
            .handler::<Audit>()
            .handler::<Wholesale>()
            .build();
        let quotes: Vec<u32> = ctx.request_all(&Price(10)).await.unwrap();
        assert_eq!(quotes, [20, 11, 5]);
        // `request` stops at the first.
        assert_eq!(ctx.request::<u32>(&Price(10)).await.unwrap(), 20);
    })
}

#[test]
fn nothing_handling_is_not_handled() {
    block_on(async {
        let ctx = Setup::new().handler::<Retail>().build();
        assert!(matches!(
            ctx.request_all::<u32>(&Foo::default()).await,
            Err(Error::NotHandled { .. })
        ));
    })
}

#[test]
fn handled_without_values_is_empty() {
    block_on(async {
        let ctx = Setup::new().handler::<Audit>().build();
        let quotes: Vec<u32> = ctx.request_all(&Price(1)).await.unwrap();
        assert!(quotes.is_empty());
    })
}

#[test]
fn a_response_of_another_type_fails() {
    block_on(async {
        let ctx = Setup::new().handler::<Retail>().build();
        assert!(matches!(
            ctx.request_all::<String>(&Price(1)).await,
            Err(Error::TypeMismatch { .. })
        ));
    })
}

/// A failing handler fails the call (Go's `ExecuteAll` "3 is divisible by 3").
#[test]
fn a_failure_fails_the_call() {
    #[derive(Default)]
    struct Picky;

    #[handler]
    impl Picky {
        #[handles]
        fn quote(price: &Price) -> Result<u32, Error> {
            if price.0.is_multiple_of(3) {
                Err(Error::Invalid(format!("{} is divisible by 3", price.0)))
            } else {
                Ok(price.0)
            }
        }
    }

    block_on(async {
        let ctx = Setup::new().handler::<Retail>().handler::<Picky>().build();
        let err = ctx.request_all::<u32>(&Price(3)).await.unwrap_err();
        assert_eq!(err.to_string(), "3 is divisible by 3");
        assert_eq!(ctx.request_all::<u32>(&Price(4)).await.unwrap(), [8, 4]);
    })
}

// --- other policies -----------------------------------------------------------------

struct Estimates;

impl Policy for Estimates {
    const VARIANCE: Variance = Variance::Contravariant;
}

#[derive(Default)]
struct Estimators;

#[handler]
impl Estimators {
    #[policy(Estimates)]
    fn low(price: &Price) -> u32 {
        price.0
    }

    #[policy(Estimates)]
    fn high(price: &Price) -> u32 {
        price.0 * 3
    }
}

#[derive(Default)]
struct Labels;

#[handler]
impl Labels {
    #[maps]
    fn short(price: &Price) -> String {
        format!("${}", price.0)
    }
}

#[derive(Default)]
struct LongLabels;

#[handler]
impl LongLabels {
    #[maps]
    fn long(price: &Price) -> String {
        format!("{} dollars", price.0)
    }
}

#[test]
fn policy_request_all() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<Estimators>()
            .handler::<Labels>()
            .handler::<LongLabels>()
            .build();
        let estimates: Vec<u32> = ctx
            .policy::<Estimates>()
            .request_all(&Price(2))
            .await
            .unwrap();
        assert_eq!(estimates, [2, 6]);

        let labels: Vec<String> = ctx.policy::<Maps>().request_all(&Price(2)).await.unwrap();
        assert_eq!(labels, ["$2", "2 dollars"]);

        assert!(matches!(
            ctx.policy::<miruken::Creates>()
                .request_all::<u32>(&Price(2))
                .await,
            Err(Error::WrongVariance {
                operation: "request_all",
                ..
            })
        ));
    })
}
