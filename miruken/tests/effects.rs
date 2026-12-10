//! Effects and cascades. Ports miruken-go `cascade/test/cascade_test.go`.

#![allow(clippy::disallowed_names)]

mod common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use common::*;
use miruken::{block_on, handler, Cascade, Effect, Effects, Error, HandleContext, Setup};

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
        let outbox = ctx.composer.require::<Outbox>().await?;
        outbox
            .0
            .lock()
            .unwrap()
            .push(format!("{} (from {})", self.to, ctx.binding.name()));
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
    fn register(&self, cmd: &Register) -> Option<Effects<u32>> {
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
    fn foo(&self) -> Effects<Foo> {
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
        fn run(&self, baz: &Baz) -> Effects {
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
