//! The `validator` crate adapter (Go: `validates/go`, which wraps govalidator). Ports
//! `validates/go/test/validator_test.go`, and the cases of
//! `validates/play/test/validator_test.go`, with the fields and the rules that fail rather
//! than Go's message texts.
#![cfg(feature = "validator")]

use std::sync::Arc;

use miruken::validates::validator::Translator;
use miruken::validates::{self, Validation};
use miruken::{block_on, handler, provides, Error, Setup};
use validator::{Validate, ValidateEmail, ValidationError, ValidationErrors};

#[derive(Debug, Validate)]
struct Address {
    #[validate(length(min = 1, message = "city is required"))]
    city: String,
}

#[derive(Debug, Validate)]
struct Line {
    #[validate(range(min = 1))]
    quantity: u32,
}

#[derive(Debug, Validate)]
struct Order {
    #[validate(length(min = 1))]
    name: String,
    #[validate(nested)]
    address: Address,
    #[validate(nested)]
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
        .install(validates::validator::register::<Order>())
        .build();
    let outcome = block_on(ctx.validate(&order("o-1", "Austin", &[1, 2]))).unwrap();
    assert!(outcome.is_valid());
}

#[test]
fn reports_field_nested_and_list_errors() {
    let ctx = Setup::new()
        .install(validates::validator::register::<Order>())
        .build();
    let outcome = block_on(ctx.validate(&order("", "", &[1, 0]))).unwrap();
    assert_eq!(outcome.fields(), ["address", "lines", "name"]);
    // No message: the error's code is used.
    assert_eq!(outcome.field_errors("name"), ["length"]);
    assert_eq!(outcome.field_errors("address.city"), ["city is required"]);
    assert_eq!(outcome.field_errors("lines[1].quantity"), ["range"]);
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
        let ctx = setup
            .install(validates::validator::register::<Order>())
            .build();
        let outcome = block_on(ctx.validate(&order("test", "", &[]))).unwrap();
        assert_eq!(outcome.fields(), ["address", "name"]);
    }
    let ctx = Setup::new()
        .install(|setup: Setup| {
            setup
                .install(validates::validator::register::<Order>())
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
        .raw(validates::validator::register::<Order>())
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
        .install(validates::validator::register::<Order>())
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
        .install(validates::validator::register::<Order>())
        .build();
    let outcome = block_on(ctx.validate(&Address { city: "".into() })).unwrap();
    assert!(outcome.is_valid());
}

#[test]
fn filter_rejects_invalid_commands() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<Orders>()
            .install(validates::validator::register::<Order>())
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
        assert_eq!(outcome.to_string(), "address: (city: city is required)");
    })
}

// --- Translated messages (Go's `UseTranslator`) ---------------------------------------

/// Knows `length` only, and names the language and the path it was asked about.
struct Lengths(&'static str);

impl Translator for Lengths {
    fn translate(&self, field: &str, error: &ValidationError) -> Option<String> {
        let min = error.params.get("min")?;
        (error.code == "length").then(|| format!("{}: {field} < {min}", self.0))
    }
}

/// Translates everything.
struct Codes;

impl Translator for Codes {
    fn translate(&self, field: &str, error: &ValidationError) -> Option<String> {
        Some(format!("<{field}|{}>", error.code))
    }
}

#[test]
fn translates_field_nested_and_list_errors() {
    let ctx = Setup::new()
        .install(validates::validator::register::<Order>().translated_by(Codes))
        .build();
    let outcome = block_on(ctx.validate(&order("", "", &[1, 0]))).unwrap();
    assert_eq!(outcome.field_errors("name"), ["<name|length>"]);
    // Ahead of the message written on the rule.
    assert_eq!(
        outcome.field_errors("address.city"),
        ["<address.city|length>"]
    );
    assert_eq!(
        outcome.field_errors("lines[1].quantity"),
        ["<lines[1].quantity|range>"]
    );
}

#[test]
fn untranslated_rules_keep_their_message_or_code() {
    #[derive(Debug, Validate)]
    struct Range {
        #[validate(range(min = 1, message = "too low"))]
        low: u32,
        #[validate(range(min = 1))]
        high: u32,
        #[validate(length(min = 2))]
        name: String,
    }
    let ctx = Setup::new()
        .install(validates::validator::register::<Range>().translated_by(Lengths("de")))
        .build();
    let range = Range {
        low: 0,
        high: 0,
        name: "".into(),
    };
    let outcome = block_on(ctx.validate(&range)).unwrap();
    assert_eq!(
        outcome.to_string(),
        "high: range; low: too low; name: de: name < 2"
    );
}

#[test]
fn translates_struct_level_errors() {
    fn never(_: &Pair) -> Result<(), ValidationError> {
        Err(ValidationError::new("never"))
    }
    #[derive(Debug, Validate)]
    #[validate(schema(function = never))]
    struct Pair {}
    let ctx = Setup::new()
        .install(validates::validator::register::<Pair>().translated_by(Codes))
        .build();
    let outcome = block_on(ctx.validate(&Pair {})).unwrap();
    assert_eq!(outcome.field_errors(""), ["<|never>"]);
}

/// One for the application, replaced for the calls through a layer, the filter's included.
#[test]
fn resolves_a_shared_translator() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<Orders>()
            .install(validates::validator::register::<Order>())
            .with_shared::<dyn Translator>(Arc::new(Lengths("en")))
            .filter_spec(validates::filter())
            .build();
        let invalid = order("", "Austin", &[]);
        let outcome = ctx.validate(&invalid).await.unwrap();
        assert_eq!(outcome.to_string(), "name: en: name < 1");

        let german = ctx.with_shared::<dyn Translator>(Arc::new(Lengths("de")));
        let outcome = german.validate(&invalid).await.unwrap();
        assert_eq!(outcome.to_string(), "name: de: name < 1");
        let err = german.request::<String>(&invalid).await.unwrap_err();
        let Error::Validation(outcome) = &err else {
            panic!("expected a validation error, got {err:?}");
        };
        assert_eq!(outcome.to_string(), "name: de: name < 1");

        // Only for that layer.
        let outcome = ctx.validate(&invalid).await.unwrap();
        assert_eq!(outcome.to_string(), "name: en: name < 1");
    })
}

#[test]
fn a_types_own_translator_comes_first() {
    let ctx = Setup::new()
        .install(validates::validator::register::<Order>().translated_by(Lengths("own")))
        .with_shared::<dyn Translator>(Arc::new(Lengths("shared")))
        .build();
    let layered = ctx.with_shared::<dyn Translator>(Arc::new(Lengths("layer")));
    let outcome = block_on(layered.validate(&order("", "Austin", &[]))).unwrap();
    assert_eq!(outcome.to_string(), "name: own: name < 1");
}

#[provides]
fn broken_translator() -> Result<Arc<dyn Translator>, Error> {
    Err(Error::failed(std::io::Error::other("no catalog")))
}

#[test]
fn a_failing_translator_provider_fails_the_validation() {
    let ctx = Setup::new()
        .handler::<broken_translator>()
        .install(validates::validator::register::<Order>())
        .build();
    let err = block_on(ctx.validate(&order("", "", &[]))).unwrap_err();
    assert!(err.to_string().contains("no catalog"), "{err}");
    // It isn't asked for when there is nothing to translate.
    let outcome = block_on(ctx.validate(&order("o-1", "Austin", &[]))).unwrap();
    assert!(outcome.is_valid());
}

// --- Go's `play` test: rules on the type ("Tags") and apart from it ("No Tags") ------

fn is_color(color: &str) -> Result<(), ValidationError> {
    let digits = color.strip_prefix('#').unwrap_or_default();
    if matches!(digits.len(), 3 | 4 | 6 | 8) && digits.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err(ValidationError::new("iscolor"))
    }
}

#[derive(Clone, Debug, Default, serde::Serialize, Validate)]
struct UserAddress {
    #[validate(length(min = 1, code = "required"))]
    street: String,
    #[validate(length(min = 1, code = "required"))]
    planet: String,
}

#[derive(Clone, Debug, Default, serde::Serialize, Validate)]
struct User {
    id: u32,
    #[validate(length(min = 1, code = "required"))]
    first_name: String,
    #[validate(range(max = 130, code = "lte"))]
    age: u8,
    #[validate(email)]
    email: String,
    #[validate(custom(function = is_color))]
    favourite_color: String,
    #[validate(length(min = 1, code = "required"), nested)]
    addresses: Vec<UserAddress>,
}

#[derive(Debug, Validate)]
struct CreateUser {
    #[validate(nested)]
    user: User,
}

/// The same user without attributes. Go gives the rules to a validator (`WithRules`); here
/// they are a hand-written `Validate`.
#[derive(Debug)]
struct CreateUserNoTags {
    user: User,
}

impl Validate for CreateUserNoTags {
    fn validate(&self) -> Result<(), ValidationErrors> {
        struct Rules<'a>(&'a User);

        impl Validate for Rules<'_> {
            fn validate(&self) -> Result<(), ValidationErrors> {
                let user = self.0;
                let mut errors = ValidationErrors::new();
                if user.first_name.is_empty() {
                    errors.add("first_name", ValidationError::new("required"));
                }
                if user.age > 130 {
                    errors.add("age", ValidationError::new("lte"));
                }
                if !user.email.validate_email() {
                    errors.add("email", ValidationError::new("email"));
                }
                if let Err(error) = is_color(&user.favourite_color) {
                    errors.add("favourite_color", error);
                }
                errors.merge_self("addresses", user.addresses.validate());
                if errors.is_empty() {
                    Ok(())
                } else {
                    Err(errors)
                }
            }
        }

        let mut errors = ValidationErrors::new();
        errors.merge_self("user", Rules(&self.user).validate());
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

#[derive(Default)]
struct UserHandler;

#[handler]
impl UserHandler {
    #[handles]
    fn create(create: &CreateUser) -> User {
        User {
            id: 1,
            ..create.user.clone()
        }
    }

    #[handles]
    fn create_no_tags(create: &CreateUserNoTags) -> User {
        User {
            id: 2,
            ..create.user.clone()
        }
    }
}

#[test]
fn users_with_and_without_attributes() {
    let badger = User {
        id: 0,
        first_name: "Badger".into(),
        age: 52,
        email: "Badger.Smith@gmail.com".into(),
        favourite_color: "#000".into(),
        addresses: vec![UserAddress {
            street: "Eavesdown Docks".into(),
            planet: "Persphone".into(),
        }],
    };
    let invalid = User {
        age: 200,
        email: "Badger.Smith".into(),
        favourite_color: "#000-".into(),
        addresses: vec![UserAddress::default()],
        ..User::default()
    };
    let expected = "addresses: (0: (planet: required; street: required)); age: lte; \
                    email: email; favourite_color: iscolor; first_name: required";

    block_on(async {
        let ctx = Setup::new()
            .handler::<UserHandler>()
            .install(validates::validator::register::<CreateUser>())
            .install(validates::validator::register::<CreateUserNoTags>())
            .filter_spec(validates::filter())
            .build();
        let rejected = |result: Result<User, Error>| match result.unwrap_err() {
            Error::Validation(outcome) => outcome.path("user").unwrap().to_string(),
            other => panic!("expected a validation error, got {other:?}"),
        };

        let user = badger.clone();
        let user: User = ctx.request(&CreateUser { user }).await.unwrap();
        assert_eq!(user.id, 1);
        let user = invalid.clone();
        let error = rejected(ctx.request(&CreateUser { user }).await);
        assert_eq!(error, expected);

        let user = badger;
        let user: User = ctx.request(&CreateUserNoTags { user }).await.unwrap();
        assert_eq!(user.id, 2);
        let user = invalid;
        let error = rejected(ctx.request(&CreateUserNoTags { user }).await);
        assert_eq!(error, expected);
    })
}
