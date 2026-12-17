//! Effects and cascades. Ports miruken-go `cascade/test/cascade_test.go` and
//! `test/effect_test.go`.

#![allow(clippy::disallowed_names)]

mod common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use miruken::api::Panicked;
use miruken::constraint::{Metadata, Named};
use miruken::effect::{ensure, AnyEffect, Async, Detached, Group};
use miruken::rt::Spawn;
use miruken::{
    block_on, handler, handles, provides, Batcher, BoxFuture, Cascade, Composer, Deferred, Effect,
    Effects, Error, Fulfill, HandleContext, Setup,
};

// --- the Go cascade test: reservations and seat inventory --------------------------------

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn new_id() -> u64 {
    NEXT_ID.fetch_add(1, Ordering::SeqCst)
}

#[derive(Clone, Debug)]
struct Reservation {
    id: u64,
    flight_no: String,
}

struct ReserveSeats {
    flight_no: &'static str,
    count: usize,
}

struct SeatReserved {
    reservation_id: u64,
    flight_no: String,
    seat_id: u64,
}

struct ChangeReservedSeat {
    reservation_id: u64,
    old_seat_id: u64,
    new_seat_id: u64,
}

#[derive(Clone)]
struct ReservedSeatChanged {
    reservation_id: u64,
    old_seat_id: u64,
    new_seat_id: u64,
}

#[derive(Clone, Debug, PartialEq)]
struct SeatReservation {
    flight_no: String,
    seat_id: u64,
}

#[derive(Default)]
struct ReservationHandler {
    reservations: Mutex<HashMap<u64, Reservation>>,
}

#[handler(single)]
impl ReservationHandler {
    /// Go: `Reserve(_ *handles.It, reserve ReserveSeats) (Reservation, *cascade.Messages)`
    #[handles]
    fn reserve(&self, reserve: &ReserveSeats) -> Effects<Reservation> {
        let reservation = Reservation {
            id: new_id(),
            flight_no: reserve.flight_no.into(),
        };
        self.reservations
            .lock()
            .unwrap()
            .insert(reservation.id, reservation.clone());
        let seats = (0..reserve.count).map(|_| SeatReserved {
            reservation_id: reservation.id,
            flight_no: reserve.flight_no.into(),
            seat_id: new_id(),
        });
        Effects::new(reservation.clone()).commands(seats)
    }

    /// Go: `ChangeReservedSeat(..) (*promise.Promise[struct{}], *cascade.Messages)`
    /// with `cascade.Publish(ReservedSeatChanged{..})`.
    #[handles]
    async fn change_seat(&self, change: &ChangeReservedSeat) -> Result<Effects, Error> {
        if !self
            .reservations
            .lock()
            .unwrap()
            .contains_key(&change.reservation_id)
        {
            return Err(Error::Invalid("reservation not found".into()));
        }
        Ok(Effects::none().publish(ReservedSeatChanged {
            reservation_id: change.reservation_id,
            old_seat_id: change.old_seat_id,
            new_seat_id: change.new_seat_id,
        }))
    }
}

#[derive(Default)]
struct SeatInventory {
    seats: Mutex<HashMap<u64, Vec<SeatReservation>>>,
}

impl SeatInventory {
    fn get(&self, reservation_id: u64) -> Vec<SeatReservation> {
        self.seats
            .lock()
            .unwrap()
            .get(&reservation_id)
            .cloned()
            .unwrap_or_default()
    }
}

#[handler(single)]
impl SeatInventory {
    #[handles]
    fn reserved(&self, reserved: &SeatReserved) {
        self.seats
            .lock()
            .unwrap()
            .entry(reserved.reservation_id)
            .or_default()
            .push(SeatReservation {
                flight_no: reserved.flight_no.clone(),
                seat_id: reserved.seat_id,
            });
    }

    #[handles]
    fn changed(&self, changed: &ReservedSeatChanged) {
        if let Some(seats) = self.seats.lock().unwrap().get_mut(&changed.reservation_id) {
            for seat in seats
                .iter_mut()
                .filter(|s| s.seat_id == changed.old_seat_id)
            {
                seat.seat_id = changed.new_seat_id;
            }
        }
    }
}

/// A second subscriber, to show `publish` reaches every handler.
#[derive(Default)]
struct ChangeAudit(Mutex<Vec<u64>>);

#[handler(single)]
impl ChangeAudit {
    #[handles]
    fn changed(&self, changed: &ReservedSeatChanged) {
        self.0.lock().unwrap().push(changed.new_seat_id);
    }
}

fn reservation_ctx() -> miruken::Context {
    Setup::new()
        .handler::<ReservationHandler>()
        .handler::<SeatInventory>()
        .handler::<ChangeAudit>()
        .build()
}

#[test]
fn cascades_commands_after_handling() {
    block_on(async {
        let ctx = reservation_ctx();
        let reservation: Reservation = ctx
            .request(&ReserveSeats {
                flight_no: "UA 123",
                count: 5,
            })
            .await
            .unwrap();
        let inventory = ctx.require::<SeatInventory>().await.unwrap();
        let seats = inventory.get(reservation.id);
        assert_eq!(seats.len(), 5);
        assert!(seats.iter().all(|s| s.flight_no == "UA 123"));
        assert_eq!(reservation.flight_no, "UA 123");
    })
}

#[test]
fn publishes_to_every_handler() {
    block_on(async {
        let ctx = reservation_ctx();
        let reservation: Reservation = ctx
            .request(&ReserveSeats {
                flight_no: "AA 139",
                count: 3,
            })
            .await
            .unwrap();
        let inventory = ctx.require::<SeatInventory>().await.unwrap();
        let old_seat = inventory.get(reservation.id)[0].seat_id;
        let new_seat = new_id();

        ctx.command(&ChangeReservedSeat {
            reservation_id: reservation.id,
            old_seat_id: old_seat,
            new_seat_id: new_seat,
        })
        .await
        .unwrap();

        let seats = inventory.get(reservation.id);
        assert!(seats.iter().any(|s| s.seat_id == new_seat));
        assert!(seats.iter().all(|s| s.seat_id != old_seat));
        let audit = ctx.require::<ChangeAudit>().await.unwrap();
        assert_eq!(*audit.0.lock().unwrap(), [new_seat]);
    })
}

/// The Go test's own calls: `api.Send` and `api.Post` cascade as `request` and `command` do.
#[test]
fn cascades_through_send_and_post() {
    block_on(async {
        let ctx = reservation_ctx();
        let reservation: Reservation = ctx
            .send(&ReserveSeats {
                flight_no: "UA 123",
                count: 5,
            })
            .await
            .unwrap();
        let inventory = ctx.require::<SeatInventory>().await.unwrap();
        // Seats are filed by reservation id, so this also checks Go's `ReservationId`s.
        let seats = inventory.get(reservation.id);
        assert_eq!(seats.len(), 5);

        let new_seat = new_id();
        ctx.post(&ChangeReservedSeat {
            reservation_id: reservation.id,
            old_seat_id: seats[0].seat_id,
            new_seat_id: new_seat,
        })
        .await
        .unwrap();
        assert_eq!(inventory.get(reservation.id)[0].seat_id, new_seat);
    })
}

#[test]
fn effects_are_skipped_when_the_handler_fails() {
    block_on(async {
        let ctx = reservation_ctx();
        let err = ctx
            .command(&ChangeReservedSeat {
                reservation_id: 0,
                old_seat_id: 1,
                new_seat_id: 2,
            })
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "reservation not found");
        let audit = ctx.require::<ChangeAudit>().await.unwrap();
        assert!(audit.0.lock().unwrap().is_empty());
    })
}

// --- custom effects ------------------------------------------------------------------------

#[derive(Default)]
struct Outbox(Mutex<Vec<String>>);

/// Go: an effect with `Apply(ctx HandleContext) (promise.Reflect, error)`.
struct SendEmail {
    to: String,
}

impl Effect for SendEmail {
    async fn apply(&self, ctx: &HandleContext<'_>) -> Result<(), Error> {
        let outbox = ctx.composer().require::<Outbox>().await?;
        outbox
            .0
            .lock()
            .unwrap()
            .push(format!("{} (from {})", self.to, ctx.binding().name()));
        Ok(())
    }
}

struct Register {
    email: &'static str,
}

#[derive(Default)]
struct Registration;

#[handler]
impl Registration {
    /// `None` means not handled, so no email is sent.
    #[handles]
    fn register(cmd: &Register) -> Option<Effects<u32>> {
        (!cmd.email.is_empty()).then(|| {
            Effects::new(42).effect(SendEmail {
                to: cmd.email.into(),
            })
        })
    }
}

#[derive(Default)]
struct OutboxProvider(Arc<Outbox>);

#[handler]
impl OutboxProvider {
    #[provides]
    fn outbox(&self) -> Arc<Outbox> {
        self.0.clone()
    }
}

#[test]
fn custom_effects_use_the_handle_context() {
    block_on(async {
        let outbox = Arc::new(Outbox::default());
        let ctx = Setup::new()
            .handler::<Registration>()
            .instance(OutboxProvider(outbox.clone()))
            .build();
        let id: u32 = ctx.request(&Register { email: "a@b.c" }).await.unwrap();
        assert_eq!(id, 42);
        assert_eq!(*outbox.0.lock().unwrap(), ["a@b.c (from register)"]);

        assert!(ctx.request::<u32>(&Register { email: "" }).await.is_err());
        assert_eq!(
            outbox.0.lock().unwrap().len(),
            1,
            "no effects when not handled"
        );
    })
}

#[test]
fn failing_effects_fail_the_callback() {
    block_on(async {
        // No Outbox provider: the effect cannot resolve it.
        let ctx = Setup::new().handler::<Registration>().build();
        let err = ctx
            .request::<u32>(&Register { email: "a@b.c" })
            .await
            .unwrap_err();
        assert!(matches!(&err, Error::Failed(_)), "{err:?}");
        assert!(err.to_string().contains("Outbox"), "{err}");
    })
}

// --- cascades from providers and unhandled cascades ------------------------------------------

#[derive(Default)]
struct FooWithNotice;

#[handler]
impl FooWithNotice {
    /// Providers can return effects too: the key is still `Foo`.
    #[provides]
    fn foo() -> Effects<Foo> {
        Effects::new(Foo(Counted::new(7))).command(Bar::default())
    }
}

#[derive(Default)]
struct BarCounter(Counted);

#[handler(single)]
impl BarCounter {
    #[handles]
    fn bar(&self, _bar: &Bar) {
        self.0.inc();
    }
}

#[test]
fn providers_can_cascade() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<FooWithNotice>()
            .handler::<BarCounter>()
            .build();
        assert_eq!(ctx.require::<Foo>().await.unwrap().count(), 7);
        assert_eq!(ctx.require::<BarCounter>().await.unwrap().0.count(), 1);
    })
}

#[test]
fn unhandled_cascades_are_errors() {
    block_on(async {
        // Nothing handles Bar: the cascade fails instead of the provider looking unmatched.
        let ctx = Setup::new().handler::<FooWithNotice>().build();
        let err = ctx.resolve::<Foo>().await.map(|_| ()).unwrap_err();
        assert!(matches!(&err, Error::Failed(_)), "{err:?}");
        assert!(err.to_string().contains("not handled"), "{err}");
    })
}

#[test]
fn cascades_can_be_built_directly() {
    #[derive(Default)]
    struct Batch;

    #[handler]
    impl Batch {
        #[handles]
        fn run(baz: &Baz) -> Effects {
            baz.inc();
            Effects::none().effect(
                Cascade::new()
                    .command(Bar::default())
                    .command(Bar::default())
                    .greedy(),
            )
        }
    }

    block_on(async {
        let ctx = Setup::new()
            .handler::<Batch>()
            .handler::<BarCounter>()
            .build();
        ctx.command(&Baz::default()).await.unwrap();
        assert_eq!(ctx.require::<BarCounter>().await.unwrap().0.count(), 2);
    })
}

#[test]
fn cascades_can_target_another_composer() {
    /// Handles `Baz` in one context and cascades `Bar` into another.
    struct Forwarder(miruken::Composer);

    #[handler(no_constructor)]
    impl Forwarder {
        #[handles]
        fn run(&self, _baz: &Baz) -> Effects {
            Effects::none().effect(
                Cascade::new()
                    .command(Bar::default())
                    .with_handler(self.0.clone()),
            )
        }
    }

    block_on(async {
        let ctx_b = Setup::new().handler::<BarCounter>().build();
        let ctx_a = Setup::new()
            .instance(Forwarder(ctx_b.composer().clone()))
            .handler::<BarCounter>()
            .build();
        ctx_a.command(&Baz::default()).await.unwrap();
        assert_eq!(ctx_b.require::<BarCounter>().await.unwrap().0.count(), 1);
        assert_eq!(ctx_a.require::<BarCounter>().await.unwrap().0.count(), 0);
    })
}

/// Returns whatever cascade the test gives it.
struct Cascading(Mutex<Option<Cascade>>);

impl Cascading {
    fn ctx(cascade: Cascade) -> Setup {
        Setup::new().instance(Cascading(Mutex::new(Some(cascade))))
    }
}

#[handler(no_constructor)]
impl Cascading {
    #[handles]
    fn run(&self, _baz: &Baz) -> Effects {
        Effects::none().effect(self.0.lock().unwrap().take().unwrap())
    }
}

/// A subscriber that always fails.
#[derive(Default)]
struct FailingSubscriber;

#[handler]
impl FailingSubscriber {
    #[handles]
    fn bar(_bar: &Bar) -> Result<(), Error> {
        Err(Error::Invalid("bar is closed".into()))
    }
}

/// Go's `cascade.Publish` sends through `api.Publish`, which ignores a `NotHandledError`.
#[test]
fn a_published_event_may_have_no_handler() {
    #[derive(Default)]
    struct Announcer;

    #[handler]
    impl Announcer {
        #[handles]
        fn run(_baz: &Baz) -> Effects<u32> {
            Effects::new(42).publish(Bar::default())
        }
    }

    block_on(async {
        let ctx = Setup::new().handler::<Announcer>().build();
        assert_eq!(ctx.request::<u32>(&Baz::default()).await.unwrap(), 42);

        let ctx = Cascading::ctx(Cascade::new().publish(Bar::default())).build();
        ctx.command(&Baz::default()).await.unwrap();
    })
}

#[test]
fn a_failing_subscriber_fails_the_call() {
    block_on(async {
        let ctx = Cascading::ctx(Cascade::new().publish(Bar::default()))
            .handler::<FailingSubscriber>()
            .build();
        let err = ctx.command(&Baz::default()).await.unwrap_err();
        assert_eq!(err.to_string(), "bar is closed");
    })
}

#[test]
fn unhandled_commands_fail_even_when_greedy() {
    block_on(async {
        for cascade in [
            Cascade::new().command(Bar::default()),
            Cascade::new().command(Bar::default()).greedy(),
            // An event that may go unheard doesn't excuse the command after it.
            Cascade::new()
                .publish(Bar::default())
                .command(Bar::default()),
        ] {
            let ctx = Cascading::ctx(cascade).build();
            let err = ctx.command(&Baz::default()).await.unwrap_err();
            assert!(matches!(&err, Error::Failed(_)), "{err:?}");
            assert!(err.to_string().contains("not handled"), "{err}");
        }
    })
}

#[test]
fn one_cascade_sends_commands_and_events() {
    #[derive(Default)]
    struct OtherCounter(Counted);

    #[handler(single)]
    impl OtherCounter {
        #[handles]
        fn bar(&self, _bar: &Bar) {
            self.0.inc();
        }
    }

    block_on(async {
        let cascade = Cascade::new()
            .command(Bar::default())
            .publish(Bar::default());
        let ctx = Cascading::ctx(cascade)
            .handler::<BarCounter>()
            .handler::<OtherCounter>()
            .build();
        ctx.command(&Baz::default()).await.unwrap();
        // The command stops at the first handler; the event reaches both.
        assert_eq!(ctx.require::<BarCounter>().await.unwrap().0.count(), 2);
        assert_eq!(ctx.require::<OtherCounter>().await.unwrap().0.count(), 1);
    })
}

#[test]
fn events_can_be_published_through_another_composer() {
    block_on(async {
        let ctx_b = Setup::new().handler::<BarCounter>().build();
        let cascade = Cascade::new()
            .publish(Bar::default())
            .with_handler(ctx_b.composer().clone());
        let ctx_a = Cascading::ctx(cascade).handler::<BarCounter>().build();
        ctx_a.command(&Baz::default()).await.unwrap();
        assert_eq!(ctx_b.require::<BarCounter>().await.unwrap().0.count(), 1);
        assert_eq!(ctx_a.require::<BarCounter>().await.unwrap().0.count(), 0);
    })
}

/// A subscriber of `Bar` that cascades a command nothing handles.
#[handles]
fn unheard(_bar: &Bar) -> Effects {
    Effects::none().command(Boo::default())
}

/// As in Go, a publish skips a subscriber whose cascaded command nothing handles, and
/// still reaches the subscribers after it.
#[test]
fn publish_goes_on_after_an_unhandled_cascade() {
    block_on(async {
        let ctx = Setup::new()
            .handler::<unheard>()
            .handler::<BarCounter>()
            .build();
        let bar = Bar::default();
        let count = || async { ctx.require::<BarCounter>().await.unwrap().0.count() };
        ctx.publish(&bar).await.unwrap();
        assert_eq!(count().await, 1);
        ctx.publish_message(&miruken::api::Message::new(Bar::default()))
            .await
            .unwrap();
        assert_eq!(count().await, 2);
        ctx.best_effort().command(&bar).await.unwrap();
        assert_eq!(count().await, 3);

        // Without best effort it stays a hard error.
        for result in [ctx.command(&bar).await, ctx.command_all(&bar).await] {
            let err = result.unwrap_err();
            assert!(matches!(&err, Error::Failed(_)), "{err:?}");
        }
        assert_eq!(count().await, 3);

        // With no other subscriber the publish succeeds too.
        let ctx = Setup::new().handler::<unheard>().build();
        ctx.publish(&bar).await.unwrap();
    })
}

/// The command nothing handles may be several calls away from the publish.
#[test]
fn publish_goes_on_after_an_unhandled_nested_cascade() {
    /// Cascades `Bar`, whose handler cascades the unhandled `Boo`.
    #[handles]
    fn cascades(_baz: &Baz) -> Effects {
        Effects::none().command(Bar::default())
    }

    /// Sends `Bar` itself.
    #[handles]
    async fn sends(_baz: &Baz, composer: Composer) -> Result<(), Error> {
        composer.command(&Bar::default()).await
    }

    #[handles]
    fn last(baz: &Baz) {
        baz.inc();
    }

    block_on(async {
        let ctx = Setup::new()
            .handler::<unheard>()
            .handler::<cascades>()
            .handler::<sends>()
            .handler::<last>()
            .build();
        let baz = Baz::default();
        ctx.publish(&baz).await.unwrap();
        assert_eq!(baz.count(), 1);
    })
}

/// Handles `Bar` under different constraints, recording which binding answered.
#[derive(Default)]
struct Couriers(Log);

#[handler(single)]
impl Couriers {
    #[handles]
    fn any(&self, _bar: &Bar) {
        self.0.lock().unwrap().push("any".into());
    }

    #[handles(named = "express")]
    fn express(&self, _bar: &Bar) {
        self.0.lock().unwrap().push("express".into());
    }

    #[handles(meta(region = "eu"))]
    fn eu(&self, _bar: &Bar) {
        self.0.lock().unwrap().push("eu".into());
    }

    #[handles(named = "express", meta(region = "eu"))]
    fn express_eu(&self, _bar: &Bar) {
        self.0.lock().unwrap().push("express eu".into());
    }
}

/// Sends `cascade` from a context with [`Couriers`]; which of its bindings answered.
async fn delivered_by(cascade: Cascade) -> Result<Vec<String>, Error> {
    let ctx = Cascading::ctx(cascade).handler::<Couriers>().build();
    ctx.command(&Baz::default()).await?;
    let log = ctx.require::<Couriers>().await?.0.lock().unwrap().clone();
    Ok(log)
}

fn eu() -> Metadata {
    Metadata::new().with("region", "eu")
}

/// Go's `Cascade.WithConstraints`.
#[test]
fn a_constrained_cascade_reaches_only_matching_handlers() {
    block_on(async {
        let command = || Cascade::new().command(Bar::default());
        let express = || Named::new("express");
        assert_eq!(delivered_by(command()).await.unwrap(), ["any"]);
        assert_eq!(
            delivered_by(command().with_constraint(express()))
                .await
                .unwrap(),
            ["express"]
        );
        // Every command, and events too.
        let cascade = command().greedy().with_constraint(express());
        assert_eq!(
            delivered_by(cascade).await.unwrap(),
            ["express", "express eu"]
        );
        let cascade = Cascade::new()
            .publish(Bar::default())
            .command(Bar::default())
            .with_constraint(eu());
        assert_eq!(
            delivered_by(cascade).await.unwrap(),
            ["eu", "express eu", "eu"]
        );
    })
}

#[test]
fn a_constrained_cascade_without_a_match_is_unhandled() {
    block_on(async {
        let drone = || Named::new("drone");
        let command = Cascade::new()
            .command(Bar::default())
            .with_constraint(drone());
        let err = delivered_by(command).await.unwrap_err();
        assert!(matches!(&err, Error::Failed(_)), "{err:?}");
        assert!(err.to_string().contains("not handled"), "{err}");

        let event = Cascade::new()
            .publish(Bar::default())
            .with_constraint(drone());
        assert!(delivered_by(event).await.unwrap().is_empty());
    })
}

#[test]
fn cascade_constraints_combine() {
    block_on(async {
        let cascade = Cascade::new()
            .command(Bar::default())
            .greedy()
            .with_constraint(Named::new("express"))
            .with_constraint(eu());
        assert_eq!(delivered_by(cascade).await.unwrap(), ["express eu"]);
    })
}

#[test]
fn a_constrained_cascade_can_target_another_composer() {
    block_on(async {
        let ctx_b = Setup::new().handler::<Couriers>().build();
        let sent = |composer: Composer| {
            // The order of the two calls doesn't matter.
            Cascade::new()
                .command(Bar::default())
                .greedy()
                .with_constraint(Named::new("express"))
                .with_handler(composer)
        };
        let elsewhere = delivered_by(sent(ctx_b.composer().clone())).await.unwrap();
        assert!(elsewhere.is_empty(), "{elsewhere:?}");
        // The composer's own constraints still apply.
        delivered_by(sent(ctx_b.with_constraint(eu())))
            .await
            .unwrap();
        let couriers = ctx_b.require::<Couriers>().await.unwrap();
        assert_eq!(
            *couriers.0.lock().unwrap(),
            ["express", "express eu", "express eu"]
        );
    })
}

/// Handles `Bar` only as "relay", then makes a nested call and cascades in turn.
#[handles(named = "relay")]
async fn relay(_bar: &Bar, composer: Composer) -> Result<Effects, Error> {
    composer.command(&Foo::default()).await?;
    Ok(Effects::none().command(Foo::default()))
}

#[derive(Default)]
struct FooCounter(Counted);

#[handler(single)]
impl FooCounter {
    #[handles]
    fn foo(&self, _foo: &Foo) {
        self.0.inc();
    }
}

#[test]
fn cascade_constraints_do_not_reach_nested_calls() {
    block_on(async {
        let cascade = Cascade::new()
            .command(Bar::default())
            .with_constraint(Named::new("relay"));
        let ctx = Cascading::ctx(cascade)
            .handler::<relay>()
            .handler::<FooCounter>()
            .build();
        // `FooCounter` declares no constraint, so it would not answer a constrained call.
        ctx.command(&Baz::default()).await.unwrap();
        assert_eq!(ctx.require::<FooCounter>().await.unwrap().0.count(), 2);
    })
}

// --- Go's `test/effect_test.go`: accounts --------------------------------------------------

#[derive(Default)]
struct Database(Mutex<HashMap<u32, String>>);

#[handler(single)]
impl Database {}

impl Database {
    async fn new_account(&self, id: u32, name: &str) -> Result<(), Error> {
        match name {
            "Fail" => return Err(Error::Invalid("database is unavailable".into())),
            "FailAsync" => {
                yield_once().await;
                return Err(Error::Invalid("database is busy".into()));
            }
            _ => {}
        }
        self.0.lock().unwrap().insert(id, name.into());
        Ok(())
    }
}

#[derive(Default)]
struct Mailer(Mutex<HashMap<String, String>>);

#[handler(single)]
impl Mailer {}

/// Lets other futures run once.
async fn yield_once() {
    let mut yielded = false;
    std::future::poll_fn(|cx| {
        if yielded {
            return std::task::Poll::Ready(());
        }
        yielded = true;
        cx.waker().wake_by_ref();
        std::task::Poll::Pending
    })
    .await
}

struct NewEntity {
    id: u32,
    name: String,
}

impl Effect for NewEntity {
    async fn apply(&self, ctx: &HandleContext<'_>) -> Result<(), Error> {
        let database = ctx.composer().require::<Database>().await?;
        database.new_account(self.id, &self.name).await
    }
}

struct SendMail {
    to: String,
    msg: String,
}

impl Effect for SendMail {
    async fn apply(&self, ctx: &HandleContext<'_>) -> Result<(), Error> {
        let mailer = ctx.composer().require::<Mailer>().await?;
        mailer
            .0
            .lock()
            .unwrap()
            .insert(self.to.clone(), self.msg.clone());
        Ok(())
    }
}

struct CreateAccount(&'static str, &'static str);
struct ConfirmAccount(&'static str, &'static str);
struct RecordTransaction(String);

#[derive(Default)]
struct AccountHandler {
    next_id: AtomicU64,
    transactions: Mutex<Vec<String>>,
}

#[handler(single)]
impl AccountHandler {
    #[handles]
    fn create(&self, create: &CreateAccount) -> Effects<u32> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst) as u32 + 1;
        Effects::new(id)
            .effect(NewEntity {
                id,
                name: create.0.into(),
            })
            .effect(SendMail {
                to: create.1.into(),
                msg: format!("Welcome {}", create.0),
            })
            .command(RecordTransaction(format!("{} created", create.1)))
    }

    #[handles]
    async fn confirm(&self, confirm: &ConfirmAccount) -> Effects<String> {
        Effects::new(confirm.1.to_string())
            .effect(SendMail {
                to: confirm.1.into(),
                msg: format!("Confirm your account {}", confirm.0),
            })
            .command(RecordTransaction(format!("{} confirmed", confirm.1)))
    }

    #[handles]
    fn record(&self, record: &RecordTransaction) {
        self.transactions.lock().unwrap().push(record.0.clone());
    }
}

fn account_ctx() -> miruken::Context {
    Setup::new()
        .handler::<Database>()
        .handler::<Mailer>()
        .handler::<AccountHandler>()
        .build()
}

#[test]
fn single_effect() {
    block_on(async {
        let ctx = account_ctx();
        let email: String = ctx
            .request(&ConfirmAccount("John Doe", "jd@gmail.com"))
            .await
            .unwrap();
        assert_eq!(email, "jd@gmail.com");
        let mailer = ctx.require::<Mailer>().await.unwrap();
        assert_eq!(
            mailer.0.lock().unwrap()["jd@gmail.com"],
            "Confirm your account John Doe"
        );
    })
}

#[test]
fn multiple_effects() {
    block_on(async {
        let ctx = account_ctx();
        let id: u32 = ctx
            .request(&CreateAccount("John Doe", "jd@gmail.com"))
            .await
            .unwrap();
        let database = ctx.require::<Database>().await.unwrap();
        assert_eq!(database.0.lock().unwrap()[&id], "John Doe");
        let mailer = ctx.require::<Mailer>().await.unwrap();
        assert_eq!(mailer.0.lock().unwrap()["jd@gmail.com"], "Welcome John Doe");
        let accounts = ctx.require::<AccountHandler>().await.unwrap();
        assert_eq!(
            *accounts.transactions.lock().unwrap(),
            ["jd@gmail.com created"]
        );
    })
}

#[test]
fn effect_errors() {
    block_on(async {
        // The next effect, which sends a mail, starts only if the failing one waits first.
        for (name, message, mails) in [
            ("Fail", "database is unavailable", 0),
            ("FailAsync", "database is busy", 1),
        ] {
            let ctx = account_ctx();
            let err = ctx
                .request::<u32>(&CreateAccount(name, "fail@gmail.com"))
                .await
                .unwrap_err();
            assert_eq!(err.to_string(), message);
            let mailer = ctx.require::<Mailer>().await.unwrap();
            assert_eq!(mailer.0.lock().unwrap().len(), mails, "{name}");
        }
    })
}

// --- groups ----------------------------------------------------------------------------------

type Log = Arc<Mutex<Vec<String>>>;

/// Logs its start, yields, logs its end, then maybe fails.
struct Step(&'static str, Log, bool);

impl Effect for Step {
    async fn apply(&self, _ctx: &HandleContext<'_>) -> Result<(), Error> {
        self.1.lock().unwrap().push(format!("{} start", self.0));
        yield_once().await;
        self.1.lock().unwrap().push(format!("{} end", self.0));
        if self.2 {
            return Err(Error::Invalid(format!("{} failed", self.0)));
        }
        Ok(())
    }
}

struct RunGroup(Log, bool);

#[handles]
fn run_group(cmd: &RunGroup) -> Effects {
    let step = |name, fails| Step(name, cmd.0.clone(), fails);
    Effects::none()
        .effect(step("first", false))
        .effect(
            Group::new()
                .effect(step("a", cmd.1))
                .effect(Cascade::new().command(Baz::default()))
                .effect(step("b", cmd.1)),
        )
        .effect(step("last", false))
}

#[handles]
fn ignore_baz(_baz: &Baz) {}

#[test]
fn groups_overlap_with_the_effects_around_them() {
    let ctx = Setup::new()
        .handler::<run_group>()
        .handler::<ignore_baz>()
        .build();
    let log = Log::default();
    block_on(ctx.command(&RunGroup(log.clone(), false))).unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        [
            "first start",
            "a start",
            "b start",
            "last start",
            "first end",
            "a end",
            "b end",
            "last end"
        ]
    );
}

#[test]
fn a_failing_group_finishes_then_fails_with_the_first_error() {
    let ctx = Setup::new()
        .handler::<run_group>()
        .handler::<ignore_baz>()
        .build();
    let log = Log::default();
    let err = block_on(ctx.command(&RunGroup(log.clone(), true))).unwrap_err();
    assert_eq!(err.to_string(), "a failed");
    let log = log.lock().unwrap();
    assert_eq!(log[log.len() - 3..], ["a end", "b end", "last end"]);
}

/// Logs its name without waiting, then maybe fails.
struct Now(&'static str, Log, bool);

impl Effect for Now {
    async fn apply(&self, _ctx: &HandleContext<'_>) -> Result<(), Error> {
        self.1.lock().unwrap().push(self.0.into());
        if self.2 {
            return Err(Error::Invalid(format!("{} failed", self.0)));
        }
        Ok(())
    }
}

/// Returns whatever effects the test gives it.
struct Returning(Mutex<Option<Effects>>);

#[handler(no_constructor)]
impl Returning {
    #[handles]
    fn run(&self, _foo: &Foo) -> Effects {
        self.0.lock().unwrap().take().unwrap()
    }
}

/// The result of a call that returns `effects`.
fn apply(effects: Effects) -> Result<(), Error> {
    let ctx = Setup::new()
        .instance(Returning(Mutex::new(Some(effects))))
        .build();
    block_on(ctx.command(&Foo::default()))
}

#[test]
fn effects_that_do_not_wait_run_in_order() {
    let log = Log::default();
    let now = |name, fails| Now(name, log.clone(), fails);
    apply(
        Effects::none()
            .effect(now("a", false))
            .effect(now("b", false))
            .effect(now("c", false)),
    )
    .unwrap();
    assert_eq!(std::mem::take(&mut *log.lock().unwrap()), ["a", "b", "c"]);

    // A failure stops the next ones.
    let err = apply(
        Effects::none()
            .effect(now("a", false))
            .effect(now("b", true))
            .effect(now("c", false)),
    )
    .unwrap_err();
    assert_eq!(err.to_string(), "b failed");
    assert_eq!(std::mem::take(&mut *log.lock().unwrap()), ["a", "b"]);

    // Except in a group, which starts them all.
    let err = apply(Effects::none().group([now("a", true), now("b", false)])).unwrap_err();
    assert_eq!(err.to_string(), "a failed");
    assert_eq!(*log.lock().unwrap(), ["a", "b"]);
}

#[test]
fn started_effects_finish_after_a_failure() {
    let log = Log::default();
    for (first_fails, message) in [(false, "now failed"), (true, "first failed")] {
        let err = apply(
            Effects::none()
                .effect(Step("first", log.clone(), first_fails))
                .effect(Now("now", log.clone(), true))
                .effect(Now("never", log.clone(), false)),
        )
        .unwrap_err();
        // The first failure in order, not in time.
        assert_eq!(err.to_string(), message);
        assert_eq!(
            std::mem::take(&mut *log.lock().unwrap()),
            ["first start", "now", "first end"]
        );
    }
}

#[test]
fn a_failed_message_stops_the_rest_of_its_cascade() {
    block_on(async {
        // Nothing handles `Boo`.
        let cascade = Cascade::new()
            .command(Bar::default())
            .command(Boo::default())
            .command(Bar::default());
        let ctx = Cascading::ctx(cascade).handler::<BarCounter>().build();
        let err = ctx.command(&Baz::default()).await.unwrap_err();
        assert!(matches!(&err, Error::Failed(_)), "{err:?}");
        assert_eq!(ctx.require::<BarCounter>().await.unwrap().0.count(), 1);
    })
}

struct Mixed(Log);

#[handles]
fn mixed(cmd: &Mixed) -> Effects {
    Effects::none()
        .group([
            ensure(Step("a", cmd.0.clone(), false)),
            ensure(Cascade::new().command(Baz::default())),
        ])
        .group(Vec::<Step>::new())
}

#[test]
fn ensure_mixes_effect_types() {
    let log = Log::default();
    let ctx = Setup::new()
        .handler::<mixed>()
        .handler::<ignore_baz>()
        .build();
    block_on(ctx.command(&Mixed(log.clone()))).unwrap();
    assert_eq!(*log.lock().unwrap(), ["a start", "a end"]);
    // The cascade in the group runs too: without a handler for it, the call fails.
    let ctx = Setup::new().handler::<mixed>().build();
    let err = block_on(ctx.command(&Mixed(log))).unwrap_err();
    assert!(err.to_string().contains("not handled"), "{err}");
}

// --- detached effects ------------------------------------------------------------------------

/// Holds spawned futures until the test runs them.
#[derive(Default)]
struct Queue(Mutex<Vec<BoxFuture<'static, ()>>>);

impl Queue {
    fn run(&self) -> usize {
        let queued = std::mem::take(&mut *self.0.lock().unwrap());
        let count = queued.len();
        queued.into_iter().for_each(block_on);
        count
    }
}

impl Spawn for Queue {
    fn spawn(&self, future: BoxFuture<'static, ()>) {
        self.0.lock().unwrap().push(future);
    }
}

struct SpawnQueue(Arc<Queue>);

#[handler(no_constructor)]
impl SpawnQueue {
    #[provides]
    fn spawn(&self) -> Arc<dyn Spawn> {
        self.0.clone()
    }
}

struct Audit(&'static str);

/// Records what a detached effect sees of its call.
struct Snapshot(Log);

impl Effect for Snapshot {
    async fn apply(&self, ctx: &HandleContext<'_>) -> Result<(), Error> {
        let mut log = self.0.lock().unwrap();
        log.push(ctx.binding().name().into());
        log.push(ctx.key().to_string());
        log.push(ctx.binding().metadata::<Audit>().unwrap().0.into());
        log.push(format!("input={}", ctx.callback().input_any().is_some()));
        log.push(format!("batching={}", ctx.composer().is_batching()));
        Ok(())
    }
}

struct Background(Log);

#[handles]
#[meta(Audit("audited"))]
fn background(cmd: &Background) -> Effects<&'static str> {
    Effects::new("done").effect(Detached::new(Snapshot(cmd.0.clone())))
}

#[test]
fn detached_effects_run_after_the_call() {
    let queue = Arc::new(Queue::default());
    let ctx = Setup::new()
        .handler::<background>()
        .instance(SpawnQueue(queue.clone()))
        .build();
    let log = Log::default();
    let reply: &str = block_on(ctx.batch(|batch| {
        let cmd = Background(log.clone());
        async move { batch.request(&cmd).await }
    }))
    .unwrap()
    .unwrap();
    assert_eq!(reply, "done");
    assert!(log.lock().unwrap().is_empty());

    assert_eq!(queue.run(), 1);
    let log = log.lock().unwrap();
    assert_eq!(log[0], "background");
    assert!(log[1].contains("Background"), "{log:?}");
    assert_eq!(log[2..], ["audited", "input=false", "batching=false"]);
}

struct FailLater(Log);

#[handles]
fn fail_later(cmd: &FailLater) -> Effects {
    let errors = cmd.0.clone();
    Effects::none()
        .effect(
            Detached::new(Step("step", Log::default(), true))
                .on_error(move |e| errors.lock().unwrap().push(e.to_string())),
        )
        .effect(Detached::new(Step("unobserved", Log::default(), true)))
}

#[test]
fn detached_effects_report_failures_to_on_error() {
    let queue = Arc::new(Queue::default());
    let ctx = Setup::new()
        .handler::<fail_later>()
        .instance(SpawnQueue(queue.clone()))
        .build();
    let errors = Log::default();
    block_on(ctx.command(&FailLater(errors.clone()))).unwrap();
    assert_eq!(queue.run(), 2);
    assert_eq!(*errors.lock().unwrap(), ["step failed"]);
}

#[test]
fn detached_effects_need_a_spawner() {
    let ctx = Setup::new().handler::<background>().build();
    let err = block_on(ctx.request::<&str>(&Background(Log::default()))).unwrap_err();
    assert!(matches!(err, Error::NoSpawner), "{err:?}");
    assert!(err.to_string().contains("TokioSpawn"), "{err}");
}

/// A detached effect can use services through its composer.
#[handles]
fn confirm_later(confirm: &ConfirmAccount) -> Effects {
    Effects::none().effect(Detached::new(SendMail {
        to: confirm.1.into(),
        msg: confirm.0.into(),
    }))
}

#[provides(single)]
fn thread_spawner() -> Arc<dyn Spawn> {
    struct Threads;
    impl Spawn for Threads {
        fn spawn(&self, future: BoxFuture<'static, ()>) {
            std::thread::spawn(|| block_on(future)).join().unwrap();
        }
    }
    Arc::new(Threads)
}

#[test]
fn detached_effects_resolve_services() {
    let ctx = Setup::new()
        .handler::<confirm_later>()
        .handler::<thread_spawner>()
        .handler::<Mailer>()
        .build();
    let composer: &Composer = &ctx;
    block_on(composer.command(&ConfirmAccount("hi", "a@b.c"))).unwrap();
    let mailer = block_on(ctx.require::<Mailer>()).unwrap();
    assert_eq!(mailer.0.lock().unwrap()["a@b.c"], "hi");
}

// --- async effects ---------------------------------------------------------------------------

/// Runs each future on a thread of its own, without waiting for it.
#[provides(single)]
fn threads() -> Arc<dyn Spawn> {
    struct Threads;
    impl Spawn for Threads {
        fn spawn(&self, future: BoxFuture<'static, ()>) {
            std::thread::spawn(|| block_on(future));
        }
    }
    Arc::new(Threads)
}

/// Returns `0` with the effect `1`, run as [`Async`].
struct Await(&'static str, AnyEffect);

#[handles]
#[meta(Audit("awaited"))]
fn await_effect(cmd: &Await) -> Effects<&'static str> {
    Effects::new(cmd.0).effect(Async::new(cmd.1.clone()))
}

/// Runs `effect` as [`Async`], on threads.
fn run_async(effect: impl Effect) -> Result<&'static str, Error> {
    let ctx = Setup::new()
        .handler::<await_effect>()
        .handler::<threads>()
        .build();
    block_on(ctx.request(&Await("done", ensure(effect))))
}

/// Blocks its thread for a while, then logs the thread's id.
struct Block(Log);

impl Effect for Block {
    async fn apply(&self, _ctx: &HandleContext<'_>) -> Result<(), Error> {
        std::thread::sleep(std::time::Duration::from_millis(20));
        let id = format!("{:?}", std::thread::current().id());
        self.0.lock().unwrap().push(id);
        Ok(())
    }
}

#[test]
fn async_effects_finish_before_the_call() {
    let log = Log::default();
    assert_eq!(run_async(Block(log.clone())).unwrap(), "done");
    let log = log.lock().unwrap();
    assert_eq!(log.len(), 1);
    assert_ne!(log[0], format!("{:?}", std::thread::current().id()));
}

#[test]
fn async_effects_fail_the_call() {
    let err = run_async(Step("step", Log::default(), true)).unwrap_err();
    assert_eq!(err.to_string(), "step failed");
}

#[test]
fn async_effects_fail_the_call_hard() {
    // Nothing handles the cascaded command, but the handler still matched.
    let err = run_async(Cascade::new().command(Baz)).unwrap_err();
    assert!(matches!(err, Error::Failed(_)), "{err:?}");
    assert!(err.to_string().contains("not handled"), "{err}");
}

struct Panics;

impl Effect for Panics {
    async fn apply(&self, _ctx: &HandleContext<'_>) -> Result<(), Error> {
        panic!("boom")
    }
}

#[test]
fn async_effects_report_a_panic() {
    let err = run_async(Panics).unwrap_err();
    let Error::Failed(cause) = &err else {
        panic!("{err:?}");
    };
    let panicked = cause.downcast_ref::<Panicked>().unwrap();
    assert_eq!((panicked.operation, &*panicked.message), ("effect", "boom"));
}

#[provides(single)]
fn dropping_spawner() -> Arc<dyn Spawn> {
    struct Drops;
    impl Spawn for Drops {
        fn spawn(&self, _future: BoxFuture<'static, ()>) {}
    }
    Arc::new(Drops)
}

#[test]
fn async_effects_dropped_by_the_spawner_fail_the_call() {
    let ctx = Setup::new()
        .handler::<await_effect>()
        .handler::<dropping_spawner>()
        .build();
    let cmd = Await("done", ensure(Block(Log::default())));
    let err = block_on(ctx.request::<&str>(&cmd)).unwrap_err();
    assert!(matches!(err, Error::EffectDropped), "{err:?}");
}

#[test]
fn async_effects_need_a_spawner() {
    let ctx = Setup::new().handler::<await_effect>().build();
    let cmd = Await("done", ensure(Block(Log::default())));
    let err = block_on(ctx.request::<&str>(&cmd)).unwrap_err();
    assert!(matches!(err, Error::NoSpawner), "{err:?}");
}

#[test]
fn async_effects_stay_in_the_batch_of_the_call() {
    let ctx = Setup::new()
        .handler::<await_effect>()
        .handler::<threads>()
        .build();
    let log = Log::default();
    let cmd = Await("done", ensure(Snapshot(log.clone())));
    let cmd = &cmd;
    block_on(ctx.batch(|batch| async move { batch.request::<&str>(cmd).await }))
        .unwrap()
        .unwrap();
    let log = log.lock().unwrap();
    assert_eq!(log[0], "await_effect");
    assert_eq!(log[2..], ["awaited", "input=false", "batching=true"]);
}

/// Holds what settles at the end of the batch.
#[derive(Default)]
struct Pending(Mutex<Vec<Fulfill<()>>>);

impl Batcher for Pending {
    type Output = ();

    async fn complete(&self, _composer: &Composer) -> Result<(), Error> {
        let pending = std::mem::take(&mut *self.0.lock().unwrap());
        pending.into_iter().for_each(|fulfill| fulfill.resolve(()));
        Ok(())
    }
}

/// Awaits a result of the batch the call is in.
struct AwaitBatched;

impl Effect for AwaitBatched {
    async fn apply(&self, ctx: &HandleContext<'_>) -> Result<(), Error> {
        let (fulfill, deferred) = Deferred::new();
        let pending = ctx.composer().batcher::<Pending>().unwrap();
        pending.0.lock().unwrap().push(fulfill);
        deferred.await
    }
}

#[test]
fn async_effects_cannot_await_their_own_batch() {
    let ctx = Setup::new()
        .handler::<await_effect>()
        .handler::<threads>()
        .build();
    let cmd = Await("done", ensure(AwaitBatched));
    let cmd = &cmd;
    let result = block_on(ctx.batch(|batch| async move { batch.request::<&str>(cmd).await }));
    let err = result.unwrap().unwrap_err();
    assert!(matches!(err, Error::AwaitedInBatch), "{err:?}");
}

struct Selfish;

/// Needs the `Selfish` whose provider returned it.
struct NeedSelfish;

impl Effect for NeedSelfish {
    async fn apply(&self, ctx: &HandleContext<'_>) -> Result<(), Error> {
        ctx.composer().require::<Selfish>().await.map(|_| ())
    }
}

#[provides(single)]
fn selfish() -> Effects<Selfish> {
    Effects::new(Selfish).effect(Async::new(NeedSelfish))
}

#[test]
fn async_effects_find_dependency_cycles() {
    let ctx = Setup::new()
        .handler::<selfish>()
        .handler::<threads>()
        .build();
    let err = block_on(ctx.require::<Selfish>()).err().unwrap();
    assert!(err.to_string().contains("Selfish"), "{err}");
    assert!(err.to_string().contains("cycl"), "{err}");
}
