//! The `garde` crate adapter.
#![cfg(feature = "garde")]

use std::borrow::Cow;
use std::fmt::Display;
use std::sync::Arc;

use garde::i18n::{
    DefaultI18n, I18n, InvalidCreditCard, InvalidEmail, InvalidPhoneNumber, InvalidUrl, IpKind,
};
use garde::Validate;
use miruken::validates::garde::Translator;
use miruken::validates::{self, Validation};
use miruken::{block_on, handler, provides, Error, Setup};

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
    // After them, so its failure doesn't stop them, whether they are a type's or an
    // instance's.
    for setup in [
        Setup::new().handler::<OrderRules>(),
        Setup::new().instance(OrderRules),
    ] {
        let ctx = setup.install(validates::garde::register::<Order>()).build();
        let outcome = block_on(ctx.validate(&order("test", "", &[]))).unwrap();
        assert_eq!(outcome.fields(), ["address", "name"]);
    }
    let ctx = Setup::new()
        .install(|setup: Setup| {
            setup
                .install(validates::garde::register::<Order>())
                .handler::<OrderRules>()
        })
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
        // `raw`, not `install`: raw handlers come before types.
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

// --- Translated messages (Go's `UseTranslator`) ---------------------------------------

/// Words `length` and `range`, naming the language, and leaves the rest to garde.
struct Lang(&'static str);

impl I18n for Lang {
    fn length_lower_than(&self, min: usize) -> Cow<'static, str> {
        format!("{}: length < {min}", self.0).into()
    }
    fn range_lower_than(&self, min: &dyn Display) -> Cow<'static, str> {
        format!("{}: value < {min}", self.0).into()
    }

    fn length_greater_than(&self, max: usize) -> Cow<'static, str> {
        DefaultI18n.length_greater_than(max)
    }
    fn range_greater_than(&self, max: &dyn Display) -> Cow<'static, str> {
        DefaultI18n.range_greater_than(max)
    }
    fn credit_card_invalid(&self, reason: InvalidCreditCard) -> Cow<'static, str> {
        DefaultI18n.credit_card_invalid(reason)
    }
    fn pattern_no_match(&self, pattern: &dyn Display) -> Cow<'static, str> {
        DefaultI18n.pattern_no_match(pattern)
    }
    fn contains_missing(&self, pattern: &dyn Display) -> Cow<'static, str> {
        DefaultI18n.contains_missing(pattern)
    }
    fn url_invalid(&self, reason: InvalidUrl) -> Cow<'static, str> {
        DefaultI18n.url_invalid(reason)
    }
    fn prefix_missing(&self, pattern: &dyn Display) -> Cow<'static, str> {
        DefaultI18n.prefix_missing(pattern)
    }
    fn suffix_missing(&self, pattern: &dyn Display) -> Cow<'static, str> {
        DefaultI18n.suffix_missing(pattern)
    }
    fn phone_number_invalid(&self, reason: InvalidPhoneNumber) -> Cow<'static, str> {
        DefaultI18n.phone_number_invalid(reason)
    }
    fn ip_invalid(&self, kind: IpKind) -> Cow<'static, str> {
        DefaultI18n.ip_invalid(kind)
    }
    fn matches_field_mismatch(&self, field: &dyn Display) -> Cow<'static, str> {
        DefaultI18n.matches_field_mismatch(field)
    }
    fn email_invalid(&self, reason: InvalidEmail) -> Cow<'static, str> {
        DefaultI18n.email_invalid(reason)
    }
    fn ascii_invalid(&self) -> Cow<'static, str> {
        DefaultI18n.ascii_invalid()
    }
    fn alphanumeric_invalid(&self) -> Cow<'static, str> {
        DefaultI18n.alphanumeric_invalid()
    }
    fn required_not_set(&self) -> Cow<'static, str> {
        DefaultI18n.required_not_set()
    }
}

#[test]
fn translates_field_nested_and_list_errors() {
    let ctx = Setup::new()
        .install(validates::garde::register::<Order>().translated_by(Lang("de")))
        .build();
    let outcome = block_on(ctx.validate(&order("", "", &[1, 0]))).unwrap();
    assert_eq!(outcome.field_errors("name"), ["de: length < 1"]);
    assert_eq!(outcome.field_errors("address.city"), ["de: length < 1"]);
    assert_eq!(outcome.field_errors("lines[1].quantity"), ["de: value < 1"]);
}

/// A rule the translator leaves to garde, and a `custom` one, which garde never asks about.
#[test]
fn untranslated_rules_keep_their_message() {
    fn never(_: &str, _: &()) -> garde::Result {
        Err(garde::Error::new("never valid"))
    }
    #[derive(Debug, Validate)]
    struct Codes {
        #[garde(ascii)]
        ascii: String,
        #[garde(custom(never))]
        custom: String,
        #[garde(length(min = 2))]
        name: String,
    }
    let ctx = Setup::new()
        .install(validates::garde::register::<Codes>().translated_by(Lang("de")))
        .build();
    let codes = Codes {
        ascii: "é".into(),
        custom: "".into(),
        name: "".into(),
    };
    let outcome = block_on(ctx.validate(&codes)).unwrap();
    assert_eq!(
        outcome.to_string(),
        "ascii: not ascii; custom: never valid; name: de: length < 2"
    );
}

/// One for the application, replaced for the calls through a layer, the filter's included.
#[test]
fn resolves_a_shared_translator() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<Orders>()
            .install(validates::garde::register::<Order>())
            .with_shared::<Translator>(Arc::new(Lang("en")))
            .filter_spec(validates::filter())
            .build();
        let invalid = order("", "Austin", &[]);
        let outcome = ctx.validate(&invalid).await.unwrap();
        assert_eq!(outcome.to_string(), "name: en: length < 1");

        let german = ctx.with_shared::<Translator>(Arc::new(Lang("de")));
        let outcome = german.validate(&invalid).await.unwrap();
        assert_eq!(outcome.to_string(), "name: de: length < 1");
        let err = german.request::<String>(&invalid).await.unwrap_err();
        let Error::Validation(outcome) = &err else {
            panic!("expected a validation error, got {err:?}");
        };
        assert_eq!(outcome.to_string(), "name: de: length < 1");

        // Only for that layer.
        let outcome = ctx.validate(&invalid).await.unwrap();
        assert_eq!(outcome.to_string(), "name: en: length < 1");
    })
}

#[test]
fn a_types_own_translator_comes_first() {
    let ctx = Setup::new()
        .install(validates::garde::register::<Order>().translated_by(Lang("own")))
        .with_shared::<Translator>(Arc::new(Lang("shared")))
        .build();
    let layered = ctx.with_shared::<Translator>(Arc::new(Lang("layer")));
    let outcome = block_on(layered.validate(&order("", "Austin", &[]))).unwrap();
    assert_eq!(outcome.to_string(), "name: own: length < 1");
}

#[provides]
fn broken_translator() -> Result<Arc<Translator>, Error> {
    Err(Error::failed(std::io::Error::other("no catalog")))
}

#[test]
fn a_failing_translator_provider_fails_the_validation() {
    let ctx = Setup::new()
        .handler::<broken_translator>()
        .install(validates::garde::register::<Order>())
        .build();
    let err = block_on(ctx.validate(&order("", "", &[]))).unwrap_err();
    assert!(err.to_string().contains("no catalog"), "{err}");
}
