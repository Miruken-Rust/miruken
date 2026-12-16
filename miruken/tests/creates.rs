//! `creates`: ports miruken-go `test/creates_test.go` and `api.Scheduler.New`.
//!
//! In Go a constructor can have the `creates` role ("Infer", "Returns Promise"). Here a
//! `#[constructor]` only answers `resolve`; a `#[creates]` method builds the type.

#![allow(clippy::disallowed_names)]

mod common;

use std::sync::Arc;

use common::*;
use miruken::api::{self, ConcurrentBatch, Published, ScheduledResult, SequentialBatch};
use miruken::{block_on, creates, handler, provides, Error, HandleContext, Instance, Key, Setup};

/// Go's `SpecificationProvider` as an instance with a count of 10.
struct SpecificationProvider {
    foo: Foo,
}

#[handler(no_constructor)]
impl SpecificationProvider {
    #[creates]
    fn create(&self) -> Foo {
        Foo(Counted::new(self.foo.inc()))
    }
}

#[test]
fn invariant() {
    block_on(async {
        let ctx = Setup::new()
            .instance(SpecificationProvider {
                foo: Foo(Counted::new(10)),
            })
            .build();
        assert_eq!(ctx.create::<Foo>().await.unwrap().count(), 11);
    })
}

/// Go's `KeyFactory`: a creates binding by type and one under the key "foo". A
/// method has one role, so the two bindings are two methods.
#[derive(Default)]
struct KeyFactory;

#[handler]
impl KeyFactory {
    #[creates(key = "foo")]
    fn create_key() -> Foo {
        Foo(Counted::new(1))
    }

    #[creates]
    fn create() -> Foo {
        Foo(Counted::new(1))
    }
}

#[test]
fn key() {
    block_on(async {
        let ctx = Setup::new().handler::<KeyFactory>().build();
        assert_eq!(ctx.create_key::<Foo>("foo").await.unwrap().count(), 1);
        assert!(matches!(
            ctx.create_key::<Foo>("bar").await,
            Err(Error::NotHandled { .. })
        ));
        assert!(matches!(
            ctx.create_key::<Bar>("foo").await,
            Err(Error::TypeMismatch { .. })
        ));
    })
}

#[test]
fn infer_key() {
    block_on(async {
        let ctx = Setup::new().handler::<KeyFactory>().build();
        assert_eq!(ctx.create::<Foo>().await.unwrap().count(), 1);
    })
}

/// A keyed binding answers only its key.
#[test]
fn a_keyed_binding_answers_only_its_key() {
    #[creates(key = "only")]
    fn only() -> Bar {
        Bar(Counted::new(5))
    }

    block_on(async {
        let ctx = Setup::new().handler::<only>().build();
        assert_eq!(ctx.create_key::<Bar>("only").await.unwrap().count(), 5);
        assert!(ctx.create::<Bar>().await.is_err());
    })
}

/// Go's `MultiKeyFactory`: one method answers `creates` under several keys, and one
/// `provides` (single) for each.
#[derive(Default)]
struct MultiKeyFactory {
    foo: Counted,
    bar: Counted,
}

#[handler(no_constructor)]
impl MultiKeyFactory {
    #[creates(key = "foo", key = "bar")]
    fn create(&self, ctx: &HandleContext<'_>) -> Option<Instance> {
        let Key::Name(name) = ctx.key() else {
            return None;
        };
        match &**name {
            "foo" => Some(Instance::new(Foo(Counted::new(self.foo.inc())))),
            "bar" => Some(Instance::new(Bar(Counted::new(self.bar.inc())))),
            _ => None,
        }
    }

    #[provides(single, key = "foo")]
    fn provide_foo(&self) -> Foo {
        Foo(Counted::new(self.foo.inc()))
    }

    #[provides(single, key = "bar")]
    fn provide_bar(&self) -> Bar {
        Bar(Counted::new(self.bar.inc()))
    }
}

#[test]
fn multiple_keys() {
    block_on(async {
        let ctx = Setup::new().instance(MultiKeyFactory::default()).build();
        assert_eq!(ctx.create_key::<Foo>("foo").await.unwrap().count(), 1);
        assert_eq!(ctx.create_key::<Foo>("foo").await.unwrap().count(), 2);
        assert_eq!(ctx.create_key::<Bar>("bar").await.unwrap().count(), 1);
        assert_eq!(ctx.create_key::<Bar>("bar").await.unwrap().count(), 2);
        assert!(matches!(
            ctx.create_key::<Foo>("boo").await,
            Err(Error::NotHandled { .. })
        ));
    })
}

#[test]
fn multiple_key_callbacks() {
    block_on(async {
        let ctx = Setup::new().instance(MultiKeyFactory::default()).build();
        assert_eq!(ctx.create_key::<Foo>("foo").await.unwrap().count(), 1);
        assert_eq!(ctx.create_key::<Foo>("foo").await.unwrap().count(), 2);
        let foo: Arc<Foo> = ctx.resolve_key("foo").await.unwrap().unwrap();
        assert_eq!(foo.count(), 3);
        let foo: Arc<Foo> = ctx.resolve_key("foo").await.unwrap().unwrap();
        assert_eq!(foo.count(), 3, "single");
    })
}

/// Repeated keys on `#[provides]` give one binding per key.
#[test]
fn provides_under_several_keys() {
    #[provides(key = "first", key = "second")]
    fn named() -> Baz {
        Baz(Counted::new(7))
    }

    block_on(async {
        let ctx = Setup::new().handler::<named>().build();
        for key in ["first", "second"] {
            let baz: Arc<Baz> = ctx.resolve_key(key).await.unwrap().unwrap();
            assert_eq!(baz.count(), 7);
        }
        assert!(ctx.resolve_key::<Baz>("third").await.unwrap().is_none());
    })
}

/// Go's `Scheduler.New`: the api types by their Go names.
#[test]
fn scheduler_creates_the_api_types() {
    block_on(async {
        let ctx = Setup::new().install(api::Feature).build();
        let batch = ctx
            .create_key::<ConcurrentBatch>("api.ConcurrentBatch")
            .await
            .unwrap();
        assert!(batch.requests.is_empty());
        let batch = ctx
            .create_key::<SequentialBatch>("api.SequentialBatch")
            .await
            .unwrap();
        assert!(batch.requests.is_empty());
        let result = ctx
            .create_key::<ScheduledResult>("api.ScheduledResult")
            .await
            .unwrap();
        assert!(result.responses.is_empty());
        let published = ctx.create_key::<Published>("api.Published").await.unwrap();
        assert!(published.0.is::<()>());
        assert!(matches!(
            ctx.create_key::<SequentialBatch>("api.ConcurrentBatch")
                .await,
            Err(Error::TypeMismatch { .. })
        ));
        assert!(ctx.create_key::<ConcurrentBatch>("api.Nope").await.is_err());
    })
}

/// Go's `ComplexAsyncProvider`, which creates itself.
#[derive(Default)]
struct SelfMade(Counted);

#[handler]
impl SelfMade {
    #[creates]
    async fn create() -> SelfMade {
        let made = SelfMade::default();
        made.0.inc();
        std::future::ready(()).await;
        made.0.inc();
        made
    }
}

/// Go's "Infer" and "Returns Promise".
#[test]
fn a_type_creates_itself() {
    block_on(async {
        let ctx = Setup::new().handler::<SelfMade>().build();
        let first = ctx.create::<SelfMade>().await.unwrap();
        assert_eq!(first.0.count(), 2);
        let second = ctx.create::<SelfMade>().await.unwrap();
        assert!(!Arc::ptr_eq(&first, &second));
    })
}
