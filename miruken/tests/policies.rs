//! Custom policies and the built-in `Maps` / `Creates` (Go's `maps.It`, `creates.It`).

#![allow(clippy::disallowed_names)]

mod common;

use std::any::Any;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use miruken::{block_on, handler, Error, HandleResult, Policy, Setup, Variance};

// --- maps --------------------------------------------------------------------------

struct Entity {
    id: u32,
    name: &'static str,
}

#[derive(Debug, PartialEq)]
struct EntityDto {
    id: String,
    label: String,
}

struct Locale(&'static str);

#[derive(Default)]
struct EntityMapper;

#[handler]
impl EntityMapper {
    /// Go: `func (m *EntityMapper) ToDto(_ *maps.It, e *Entity) EntityDto`
    #[maps]
    async fn to_dto(&self, entity: &Entity, locale: Arc<Locale>) -> EntityDto {
        EntityDto {
            id: entity.id.to_string(),
            label: format!("{} ({})", entity.name, locale.0),
        }
    }

    /// Go: `_ *struct{ maps.It; maps.Format `to:"application/json"` }`
    #[maps(key = "application/json")]
    fn to_json(&self, entity: &Entity) -> String {
        format!(r#"{{"id":{},"name":"{}"}}"#, entity.id, entity.name)
    }

    #[maps(key = "text/csv")]
    fn to_csv(&self, entity: &Entity) -> Option<String> {
        (!entity.name.contains(',')).then(|| format!("{},{}", entity.id, entity.name))
    }

    /// Any source to a debug string.
    #[maps(key = "debug")]
    fn debug(&self, value: &dyn Any) -> String {
        match value.downcast_ref::<Foo>() {
            Some(foo) => format!("Foo({})", foo.count()),
            None => "?".into(),
        }
    }
}

#[derive(Default)]
struct LocaleProvider;

#[handler]
impl LocaleProvider {
    #[provides]
    fn locale(&self) -> Locale {
        Locale("en")
    }
}

fn map_ctx() -> miruken::Context {
    Setup::new()
        .handler::<EntityMapper>()
        .handler::<LocaleProvider>()
        .build()
}

#[test]
fn maps_between_types() {
    block_on(async {
        let ctx = map_ctx();
        let entity = Entity {
            id: 7,
            name: "widget",
        };
        let dto: EntityDto = ctx.map(&entity).await.unwrap();
        assert_eq!(
            dto,
            EntityDto {
                id: "7".into(),
                label: "widget (en)".into()
            }
        );
        // Nothing maps an Entity to a u32.
        assert!(matches!(
            ctx.map::<u32>(&entity).await,
            Err(Error::NotHandled { .. })
        ));
    })
}

#[test]
fn maps_to_named_formats() {
    block_on(async {
        let ctx = map_ctx();
        let entity = Entity {
            id: 7,
            name: "widget",
        };
        let json: String = ctx.map_to(&entity, "application/json").await.unwrap();
        assert_eq!(json, r#"{"id":7,"name":"widget"}"#);
        assert_eq!(
            ctx.map_to::<String>(&entity, "text/csv").await.unwrap(),
            "7,widget"
        );

        let comma = Entity { id: 8, name: "a,b" };
        assert!(
            ctx.map_to::<String>(&comma, "text/csv").await.is_err(),
            "None = not handled"
        );
        assert!(ctx.map_to::<String>(&entity, "text/xml").await.is_err());

        let foo = Foo(Counted::new(3));
        assert_eq!(ctx.map_to::<String>(&foo, "debug").await.unwrap(), "Foo(3)");
    })
}

#[test]
fn policies_are_isolated() {
    block_on(async {
        let ctx = map_ctx();
        let entity = Entity { id: 1, name: "x" };
        // Mapping methods are not command handlers or providers.
        assert!(ctx.command(&entity).await.is_err());
        assert!(ctx.request::<EntityDto>(&entity).await.is_err());
        assert!(ctx.resolve::<EntityDto>().await.unwrap().is_none());
    })
}

// --- creates ------------------------------------------------------------------------

#[derive(Default)]
struct FooFactory(AtomicUsize);

#[handler(single)]
impl FooFactory {
    /// Go: `func (f *FooFactory) New(_ *creates.It) *Foo`
    #[creates]
    fn new_foo(&self) -> Foo {
        Foo(Counted::new(self.0.fetch_add(1, Ordering::SeqCst) + 1))
    }
}

#[test]
fn creates_new_instances_separately_from_provides() {
    block_on(async {
        let ctx = Setup::new().handler::<FooFactory>().build();
        assert_eq!(ctx.create::<Foo>().await.unwrap().count(), 1);
        assert_eq!(ctx.create::<Foo>().await.unwrap().count(), 2);
        assert!(
            ctx.resolve::<Foo>().await.unwrap().is_none(),
            "not used for injection"
        );
        assert!(matches!(
            ctx.create::<Bar>().await,
            Err(Error::NotHandled { .. })
        ));
    })
}

// --- a custom contravariant policy ----------------------------------------------------------

/// "Validate this": every validator runs.
struct Validates;

impl Policy for Validates {
    const VARIANCE: Variance = Variance::Contravariant;
}

struct Order {
    qty: u32,
    sku: &'static str,
}

#[derive(Default)]
struct Violations(Mutex<Vec<String>>);

#[derive(Default)]
struct OrderRules;

#[handler]
impl OrderRules {
    #[policy(Validates)]
    fn quantity(&self, order: &Order, violations: Arc<Violations>) {
        if order.qty == 0 {
            violations.0.lock().unwrap().push("qty".into());
        }
    }

    #[policy(Validates)]
    async fn sku(&self, order: &Order, violations: Arc<Violations>) -> HandleResult {
        if order.sku.is_empty() {
            violations.0.lock().unwrap().push("sku".into());
        }
        HandleResult::Handled
    }

    /// The same message under `handles` is a different binding.
    #[handles]
    fn place(&self, order: &Order) -> String {
        format!("placed {} x {}", order.qty, order.sku)
    }
}

#[derive(Default)]
struct ViolationsProvider(Arc<Violations>);

#[handler]
impl ViolationsProvider {
    #[provides]
    fn violations(&self) -> Arc<Violations> {
        self.0.clone()
    }
}

#[test]
fn custom_contravariant_policy() {
    block_on(async {
        let violations = Arc::new(Violations::default());
        let ctx = Setup::new()
            .handler::<OrderRules>()
            .instance(ViolationsProvider(violations.clone()))
            .build();
        let bad = Order { qty: 0, sku: "" };
        ctx.policy::<Validates>().command_all(&bad).await.unwrap();
        assert_eq!(*violations.0.lock().unwrap(), ["qty", "sku"]);

        let good = Order { qty: 2, sku: "A1" };
        assert_eq!(ctx.request::<String>(&good).await.unwrap(), "placed 2 x A1");
        assert!(matches!(
            ctx.policy::<Validates>().command_all(&Bar::default()).await,
            Err(Error::NotHandled { .. })
        ));
    })
}

// --- a custom covariant policy ----------------------------------------------------------------

/// Feature toggles contributed by any handler.
struct Features;

impl Policy for Features {
    const VARIANCE: Variance = Variance::Covariant;
}

trait Feature: Send + Sync {
    fn name(&self) -> &'static str;
}

struct DarkMode;

impl Feature for DarkMode {
    fn name(&self) -> &'static str {
        "dark-mode"
    }
}

#[derive(Default)]
struct UiFeatures;

#[handler]
impl UiFeatures {
    #[policy(Features)]
    fn dark_mode(&self) -> Arc<dyn Feature> {
        Arc::new(DarkMode)
    }

    #[policy(Features)]
    fn beta(&self) -> Vec<Arc<dyn Feature>> {
        struct Beta;
        impl Feature for Beta {
            fn name(&self) -> &'static str {
                "beta"
            }
        }
        vec![Arc::new(Beta)]
    }
}

#[test]
fn custom_covariant_policy() {
    block_on(async {
        let ctx = Setup::new().handler::<UiFeatures>().build();
        let names: Vec<_> = ctx
            .policy::<Features>()
            .resolve_all::<dyn Feature>()
            .await
            .unwrap()
            .iter()
            .map(|f| f.name())
            .collect();
        assert_eq!(names, ["dark-mode", "beta"]);
        assert!(ctx.resolve::<dyn Feature>().await.unwrap().is_none());
    })
}

// --- misuse at run time ------------------------------------------------------------------------

#[test]
fn calls_must_fit_the_policy_variance() {
    block_on(async {
        let ctx = map_ctx();
        let entity = Entity { id: 1, name: "x" };
        let err = ctx
            .policy::<miruken::Maps>()
            .command(&entity)
            .await
            .unwrap_err();
        assert!(
            matches!(
                &err,
                Error::WrongVariance {
                    variance: Variance::Bivariant,
                    operation: "command",
                    ..
                }
            ),
            "{err}"
        );
        let err = ctx
            .policy::<miruken::Creates>()
            .request::<Foo>(&entity)
            .await
            .unwrap_err();
        assert!(
            matches!(
                &err,
                Error::WrongVariance {
                    variance: Variance::Covariant,
                    operation: "request",
                    ..
                }
            ),
            "{err}"
        );
    })
}
