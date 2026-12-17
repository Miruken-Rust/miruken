//! The `garde` crate adapter.
#![cfg(feature = "garde")]

use garde::Validate;
use miruken::validates::{self, Validation};
use miruken::{block_on, handler, Error, Setup};

#[derive(Debug, Validate)]
struct Address {
    #[garde(length(min = 1))]
    city: String,
}

#[derive(Debug, Validate)]
struct Line {
    #[garde(range(min = 1))]
    quantity: u32,
}

#[derive(Debug, Validate)]
struct Order {
    #[garde(length(min = 1))]
    name: String,
    #[garde(dive)]
    address: Address,
    #[garde(dive)]
    lines: Vec<Line>,
}

fn order(name: &str, city: &str, quantities: &[u32]) -> Order {
    Order {
        name: name.into(),
        address: Address { city: city.into() },
        lines: quantities
            .iter()
            .map(|&quantity| Line { quantity })
            .collect(),
    }
}

#[derive(Default)]
struct Orders;

#[handler]
impl Orders {
    #[handles]
    fn place(order: &Order) -> String {
        format!("placed {}", order.name)
    }
}

#[derive(Default)]
struct OrderRules;

#[handler]
impl OrderRules {
    #[validates]
    fn no_test_orders(order: &Order, it: &Validation) {
        if order.name == "test" {
            it.add_error("name", "test orders are not allowed");
        }
    }
}

#[test]
fn valid_values_have_no_errors() {
    let ctx = Setup::new()
        .install(validates::garde::register::<Order>())
        .build();
    let outcome = block_on(ctx.validate(&order("o-1", "Austin", &[1, 2]))).unwrap();
    assert!(outcome.is_valid());
}

#[test]
fn reports_field_nested_and_list_errors() {
    let ctx = Setup::new()
        .install(validates::garde::register::<Order>())
        .build();
    let outcome = block_on(ctx.validate(&order("", "", &[1, 0]))).unwrap();
    assert_eq!(outcome.fields(), ["address", "lines", "name"]);
    assert_eq!(outcome.field_errors("name").len(), 1);
    assert_eq!(outcome.field_errors("address.city").len(), 1);
    assert_eq!(outcome.field_errors("lines[1].quantity").len(), 1);
    assert!(outcome.path("lines[0]").is_none());
}

#[test]
fn runs_alongside_validates_methods() {
    let ctx = Setup::new()
        .handler::<OrderRules>()
        .install(validates::garde::register::<Order>())
        .build();
    let outcome = block_on(ctx.validate(&order("test", "", &[]))).unwrap();
    assert_eq!(outcome.fields(), ["address", "name"]);
    assert_eq!(
        outcome.field_errors("name"),
        ["test orders are not allowed"]
    );
}

/// Like Go's adapters, a failure stops the validators after it (`HandledAndStop`);
/// a pass lets them run.
#[test]
fn failure_stops_later_validators() {
    let ctx = Setup::new()
        // `raw`, not `install`: features are installed after the setup's own handlers.
        .raw(validates::garde::register::<Order>())
        .handler::<OrderRules>()
        .build();
    let outcome = block_on(ctx.validate(&order("test", "", &[]))).unwrap();
    assert_eq!(outcome.fields(), ["address"]);
    let outcome = block_on(ctx.validate(&order("test", "Austin", &[]))).unwrap();
    assert_eq!(outcome.fields(), ["name"]);
}

/// The adapter has no group, so it runs only when none is requested.
#[test]
fn requested_groups_skip_the_adapter() {
    let ctx = Setup::new()
        .install(validates::garde::register::<Order>())
        .build();
    let invalid = order("", "", &[0]);
    assert!(!block_on(ctx.validate(&invalid)).unwrap().is_valid());
    for group in ["Strict", "*"] {
        let outcome = block_on(ctx.validate_groups(&invalid, [group])).unwrap();
        assert!(outcome.is_valid(), "group {group}");
    }
}

#[test]
fn ignores_other_types() {
    let ctx = Setup::new()
        .install(validates::garde::register::<Order>())
        .build();
    let outcome = block_on(ctx.validate(&Address { city: "".into() })).unwrap();
    assert!(outcome.is_valid());
}

#[test]
fn filter_rejects_invalid_commands() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<Orders>()
            .install(validates::garde::register::<Order>())
            .filter_spec(validates::filter())
            .build();
        let placed = ctx.request::<String>(&order("o-1", "Austin", &[1])).await;
        assert_eq!(placed.unwrap(), "placed o-1");

        let err = ctx
            .request::<String>(&order("o-2", "", &[1]))
            .await
            .unwrap_err();
        let Error::Validation(outcome) = &err else {
            panic!("expected a validation error, got {err:?}");
        };
        assert_eq!(outcome.fields(), ["address"]);
        assert_eq!(
            outcome.field_errors("address.city"),
            ["length is lower than 1"]
        );
    })
}
