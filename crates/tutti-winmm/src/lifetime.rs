//! The lifetime of an open input against its callback: who may touch the
//! state, and when it may be torn down.
//!
//! The OS calls a callback on a thread of its own, possibly after the owner has
//! begun to close, and names its input by an id, never a pointer. The state
//! lives in a [`Slot`] that a [`Registry`] holds one `Arc` of per open input:
//!
//! - [`Registry::enter`] looks the id up and counts the callback in, both
//!   under the registry lock; the returned [`Inside`] keeps the slot allocated
//!   and ends the count when dropped, however the callback leaves;
//! - [`Owner::begin_close`] sets [`Slot::closing`] under the same lock, so after it
//!   no `enter` finds the slot and the count only falls; the flag is also the
//!   early-out for callbacks already inside. The id stays in the registry so the
//!   driver's `MIM_CLOSE` for the close can still be told apart ([`Registry::confirm`]);
//! - [`Closing::poll`] reports [`Poll::Quiesced`] once the count reads 0. The
//!   [`Closed`] it carries is the proof that no callback is inside or can
//!   enter, and the teardown that frees what the OS holds (reset, unprepare,
//!   close) runs only through [`Closed::teardown`], which says whether the OS
//!   let go;
//! - a teardown whose `midiInClose` succeeded gives a [`Confirming`]: the OS
//!   closed the port, and the driver says it is done with the state by sending
//!   `MIM_CLOSE`, which a callback records with [`Registry::confirm`]. Only
//!   [`Confirm::Confirmed`] lets the state go;
//! - [`Poll::TimedOut`], [`Closing::leak`], a teardown the OS did not
//!   complete and [`Confirm::TimedOut`] give a [`Leaked`] instead, which owns the
//!   slot and never frees it: the OS may still reach the state, so dropping a
//!   `Leaked` leaks it.
//!
//! A callback that sees the driver close the port records it with
//! [`Slot::note_driver_closed`]. [`Closed::teardown`] then runs no teardown,
//! because the OS has declared the handle invalid (and may have reused its
//! value), and gives a [`Leaked`]: the driver may still hold the headers and
//! buffers, so the state is never freed. The mark is made while the callback is
//! inside, so a [`Closed`] always sees it.
//!
//! No callback that entered holds a reference the teardown could free, because
//! the count is final (above) before the teardown starts, and the slot itself
//! is an `Arc`, so a callback that outlives the owner leaves last and frees it.
//!
//! The owner decides what a wait is: [`Closing::poll`] and [`Confirming::poll`]
//! take the time as a `Duration` from any origin the caller keeps, and read no
//! clock. An explicit close waits up to [`CLOSE_BOUND`] for each; a drop gives
//! both a zero bound, so each is looked at once and never waited on.
//!
//! The models in `loom_model` and the tests above run this code.

#![deny(unsafe_code)]

use std::ops::Deref;
use std::time::Duration;

use sync::{Arc, AtomicBool, AtomicUsize, Mutex, Ordering};

/// How long an explicit close waits for the callbacks inside to leave, and then
/// for the driver's `MIM_CLOSE`: two seconds each. A driver closes its port in
/// milliseconds; the bound only ends a wait on a driver that never answers.
#[cfg_attr(loom, allow(dead_code))]
pub(crate) const CLOSE_BOUND: Duration = Duration::from_secs(2);

mod sync {
    #[cfg(loom)]
    pub(super) use loom::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    #[cfg(loom)]
    pub(super) use loom::sync::{Arc, Mutex, MutexGuard};
    #[cfg(not(loom))]
    pub(super) use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    #[cfg(not(loom))]
    pub(super) use std::sync::{Arc, MutexGuard};
    #[cfg(not(loom))]
    pub(super) use tutti_rt_lock::Mutex;
}

/// One open input's state and the counts that guard it.
#[derive(Debug)]
pub(crate) struct Slot<S> {
    state: S,
    /// Callbacks inside; incremented under the registry lock.
    in_flight: AtomicUsize,
    closing: AtomicBool,
    /// Set by a callback inside when the driver has closed the port.
    driver_closed: AtomicBool,
    /// Set by [`Registry::confirm`] when the driver's `MIM_CLOSE` came after the
    /// close began: the driver is done with the state.
    confirmed: AtomicBool,
}

impl<S> Slot<S> {
    /// Whether the owner has begun to close: what a callback already inside
    /// does not start now, and what the worker no longer feeds.
    pub(crate) fn closing(&self) -> bool {
        self.closing.load(Ordering::Acquire)
    }

    /// Records that the driver closed the port (`MIM_CLOSE`): the OS documents
    /// the handle as no longer valid, so a teardown must not call the OS with
    /// it. A callback calls this while it is [`Inside`], so the mark is made
    /// before the count a [`Closed`] proves is 0.
    pub(crate) fn note_driver_closed(&self) {
        self.driver_closed.store(true, Ordering::Release);
    }

    /// Whether a callback has recorded the driver's close. Read by a teardown,
    /// which runs after every callback has left, so it reads the final value.
    pub(crate) fn driver_closed(&self) -> bool {
        self.driver_closed.load(Ordering::Acquire)
    }
}

impl<S> Deref for Slot<S> {
    type Target = S;
    fn deref(&self) -> &S {
        &self.state
    }
}

/// The open inputs, by the id their callback is given.
#[derive(Debug)]
pub(crate) struct Registry<S> {
    slots: Mutex<Vec<(usize, Arc<Slot<S>>)>>,
    next: AtomicUsize,
}

impl<S> Registry<S> {
    #[cfg(not(loom))]
    pub(crate) const fn new() -> Self {
        Self {
            slots: Mutex::new(Vec::new()),
            next: AtomicUsize::new(1),
        }
    }

    #[cfg(loom)]
    pub(crate) fn new() -> Self {
        Self {
            slots: Mutex::new(Vec::new()),
            next: AtomicUsize::new(1),
        }
    }

    fn slots(&self) -> sync::MutexGuard<'_, Vec<(usize, Arc<Slot<S>>)>> {
        // A poisoned lock still holds a consistent list: every critical
        // section is a scan, a push or a retain. `tutti_rt_lock`'s answers its guard
        // either way; loom's lock is its own, and the model reads a poisoned one alike.
        #[cfg(not(loom))]
        {
            self.slots.lock()
        }
        #[cfg(loom)]
        {
            self.slots.lock().unwrap_or_else(|e| e.into_inner())
        }
    }

    /// Registers `state` under a fresh id.
    pub(crate) fn open(&self, state: S) -> Owner<'_, S> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let slot = Arc::new(Slot {
            state,
            in_flight: AtomicUsize::new(0),
            closing: AtomicBool::new(false),
            driver_closed: AtomicBool::new(false),
            confirmed: AtomicBool::new(false),
        });
        self.slots().push((id, Arc::clone(&slot)));
        Owner {
            registry: self,
            id,
            slot,
            registered: true,
        }
    }

    /// The callback's entry: the input named `id`, counted in, or `None` when
    /// it is not open (never was, or its close has begun).
    pub(crate) fn enter(&self, id: usize) -> Option<Inside<S>> {
        let slots = self.slots();
        let (_, slot) = slots.iter().find(|(registered, _)| *registered == id)?;
        if slot.closing.load(Ordering::Acquire) {
            return None;
        }
        // Relaxed: the registry lock orders this against the closer's `remove`,
        // so a count the closer's load reads after it is final.
        slot.in_flight.fetch_add(1, Ordering::Relaxed);
        Some(Inside(Arc::clone(slot)))
    }

    fn remove(&self, id: usize) {
        self.slots().retain(|(registered, _)| *registered != id);
    }

    /// Sets `closing` on the input named `id`, under the lock `enter` takes.
    fn begin(&self, id: usize) {
        let slots = self.slots();
        if let Some((_, slot)) = slots.iter().find(|(registered, _)| *registered == id) {
            slot.closing.store(true, Ordering::Release);
        }
    }

    /// The callback's record of the driver's `MIM_CLOSE` for an input whose close
    /// has begun (`enter` found nothing). Returns whether `id` was such an input.
    ///
    /// The slot is touched only under the lock, so no reference to it outlives
    /// the call.
    pub(crate) fn confirm(&self, id: usize) -> bool {
        let slots = self.slots();
        let Some((_, slot)) = slots.iter().find(|(registered, _)| *registered == id) else {
            return false;
        };
        if !slot.closing.load(Ordering::Acquire) {
            return false;
        }
        // Release: pairs with the `Acquire` load in `Confirming::poll`, so what the
        // driver did with the state before it sent `MIM_CLOSE` happens before the
        // free a confirmed close allows.
        slot.confirmed.store(true, Ordering::Release);
        true
    }
}

/// A callback inside its body: the count drops when this does.
#[derive(Debug)]
pub(crate) struct Inside<S>(Arc<Slot<S>>);

impl<S> Deref for Inside<S> {
    type Target = Slot<S>;
    fn deref(&self) -> &Slot<S> {
        &self.0
    }
}

impl<S> Drop for Inside<S> {
    fn drop(&mut self) {
        // Release: pairs with the `Acquire` load in `Closing::poll`, so what the
        // callback did with the state happens before a teardown that follows a
        // count of 0.
        self.0.in_flight.fetch_sub(1, Ordering::Release);
    }
}

/// An open input's registration. Dropping it removes the registration.
#[derive(Debug)]
pub(crate) struct Owner<'r, S> {
    registry: &'r Registry<S>,
    id: usize,
    slot: Arc<Slot<S>>,
    registered: bool,
}

impl<'r, S> Owner<'r, S> {
    /// The id the callback is given.
    pub(crate) fn id(&self) -> usize {
        self.id
    }

    /// The slot, for a thread of the input's own.
    pub(crate) fn slot(&self) -> Arc<Slot<S>> {
        Arc::clone(&self.slot)
    }

    /// Removes the registration: no `enter` from here finds the slot.
    fn unregister(&mut self) {
        if std::mem::take(&mut self.registered) {
            self.registry.remove(self.id);
        }
    }

    /// Sets `closing`, so no `enter` from here finds the slot. `bound` is how long
    /// [`Closing::poll`] waits for the callbacks inside, and then
    /// [`Confirming::poll`] for the driver's `MIM_CLOSE`.
    pub(crate) fn begin_close(mut self, bound: Duration) -> Closing<'r, S> {
        // The id stays registered, for `Registry::confirm`, until the close
        // ends ([`Held`]).
        self.registered = false;
        self.registry.begin(self.id);
        Closing {
            held: Held {
                registry: self.registry,
                id: self.id,
                slot: Arc::clone(&self.slot),
            },
            bound,
            since: None,
        }
    }
}

impl<S> Deref for Owner<'_, S> {
    type Target = Slot<S>;
    fn deref(&self) -> &Slot<S> {
        &self.slot
    }
}

impl<S> Drop for Owner<'_, S> {
    fn drop(&mut self) {
        self.unregister();
    }
}

/// The slot of an input whose close has begun, and its id in the registry, which
/// the driver's `MIM_CLOSE` is looked up by. However the close ends (confirmed,
/// leaked, or dropped) the id leaves the registry first and the slot is released
/// after it.
#[derive(Debug)]
struct Held<'r, S> {
    registry: &'r Registry<S>,
    id: usize,
    slot: Arc<Slot<S>>,
}

impl<S> Held<'_, S> {
    /// A state the OS may still reach: the slot, kept for good.
    fn leak(self) -> Leaked<S> {
        Leaked(Some(Arc::clone(&self.slot)))
    }
}

impl<S> Drop for Held<'_, S> {
    fn drop(&mut self) {
        self.registry.remove(self.id);
    }
}

/// A close that waits for the callbacks inside to leave.
#[must_use = "a close that is never polled leaves the port open"]
#[derive(Debug)]
pub(crate) struct Closing<'r, S> {
    held: Held<'r, S>,
    bound: Duration,
    since: Option<Duration>,
}

/// What one look at a [`Closing`] found.
#[must_use]
#[derive(Debug)]
pub(crate) enum Poll<'r, S> {
    /// A callback is inside and the bound has not passed: look again.
    Waiting(Closing<'r, S>),
    /// No callback is inside or can enter.
    Quiesced(Closed<'r, S>),
    /// A callback was still inside `bound` after the first look.
    TimedOut(Leaked<S>),
}

impl<'r, S> Closing<'r, S> {
    /// Looks at the count. `now` is a time from any origin the caller keeps;
    /// the first look starts the wait, so a count that is already 0 never
    /// times out.
    pub(crate) fn poll(mut self, now: Duration) -> Poll<'r, S> {
        if self.held.slot.in_flight.load(Ordering::Acquire) == 0 {
            return Poll::Quiesced(Closed {
                held: self.held,
                bound: self.bound,
            });
        }
        let since = *self.since.get_or_insert(now);
        if now.saturating_sub(since) >= self.bound {
            return Poll::TimedOut(self.held.leak());
        }
        Poll::Waiting(self)
    }

    /// Gives up without waiting: the OS edge cannot promise it is done with the
    /// state.
    pub(crate) fn leak(self) -> Leaked<S> {
        self.held.leak()
    }
}

/// A closed input with no callback inside: the teardown may free what the OS
/// holds of the state.
#[must_use = "a closed input must be torn down"]
#[derive(Debug)]
pub(crate) struct Closed<'r, S> {
    held: Held<'r, S>,
    bound: Duration,
}

impl<'r, S> Closed<'r, S> {
    /// Runs the teardown, which frees what the OS holds of the state and says
    /// whether it let go (the port closed, or gone); when it did not, the state
    /// is [`Leaked`]. When it did, the state waits for the driver's `MIM_CLOSE`
    /// in a [`Confirming`].
    ///
    /// After a driver close ([`Slot::note_driver_closed`]) `f` does not run and
    /// the state is [`Leaked`].
    pub(crate) fn teardown(self, f: impl FnOnce(&Slot<S>) -> bool) -> Outcome<'r, S> {
        if !self.held.slot.driver_closed() && f(&self.held.slot) {
            Outcome::Closed(Confirming {
                held: self.held,
                bound: self.bound,
                since: None,
            })
        } else {
            Outcome::Leaked(self.held.leak())
        }
    }
}

impl<S> Deref for Closed<'_, S> {
    type Target = Slot<S>;
    fn deref(&self) -> &Slot<S> {
        &self.held.slot
    }
}

/// A port the OS closed, whose driver has not yet said it is done with the state.
#[must_use = "a close that is never polled keeps the state allocated"]
#[derive(Debug)]
pub(crate) struct Confirming<'r, S> {
    held: Held<'r, S>,
    bound: Duration,
    since: Option<Duration>,
}

/// What one look at a [`Confirming`] found.
#[must_use]
#[derive(Debug)]
pub(crate) enum Confirm<'r, S> {
    /// The driver has not confirmed and the bound has not passed: look again.
    Waiting(Confirming<'r, S>),
    /// The driver sent `MIM_CLOSE`: it holds nothing of the state, which is freed
    /// with its last reference.
    Confirmed,
    /// No `MIM_CLOSE` came within `bound` of the first look.
    TimedOut(Leaked<S>),
}

impl<'r, S> Confirming<'r, S> {
    /// Looks for the driver's `MIM_CLOSE`. `now` is a time from any origin the
    /// caller keeps; the first look starts the wait, so a confirmation already
    /// there never times out, and a zero bound looks once.
    pub(crate) fn poll(mut self, now: Duration) -> Confirm<'r, S> {
        if self.held.slot.confirmed.load(Ordering::Acquire) {
            return Confirm::Confirmed;
        }
        let since = *self.since.get_or_insert(now);
        if now.saturating_sub(since) >= self.bound {
            return Confirm::TimedOut(self.held.leak());
        }
        Confirm::Waiting(self)
    }
}

/// How a close ended.
#[must_use]
#[derive(Debug)]
pub(crate) enum Outcome<'r, S> {
    /// The OS closed the port: the driver's `MIM_CLOSE` is what lets the state go.
    Closed(Confirming<'r, S>),
    /// The OS may still hold the state.
    Leaked(Leaked<S>),
}

/// A state the OS may still reach: dropping it leaks the state, the port stays
/// open, and the allocation lives for the life of the process.
#[must_use = "dropping a `Leaked` leaves the port open and the state allocated for good"]
#[derive(Debug)]
pub(crate) struct Leaked<S>(Option<Arc<Slot<S>>>);

impl<S> Drop for Leaked<S> {
    fn drop(&mut self) {
        if let Some(slot) = self.0.take() {
            std::mem::forget(slot);
        }
    }
}

#[cfg(test)]
impl<S> Leaked<S> {
    /// Frees the state with its last reference, for tests that know the OS has
    /// let go.
    pub(crate) fn release(mut self) {
        drop(self.0.take());
    }
}

#[cfg(all(test, not(loom)))]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;

    const BOUND: Duration = Duration::from_millis(10);

    impl<'r, S> Poll<'r, S> {
        fn into_closed(self) -> Closed<'r, S> {
            let Poll::Quiesced(closed) = self else {
                panic!("nothing is inside");
            };
            closed
        }
    }

    /// Counts its own drops.
    struct Counted<'a>(&'a AtomicUsize);
    impl Drop for Counted<'_> {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn enter_finds_an_open_id_and_no_other() {
        let registry = Registry::new();
        let owner = registry.open(());
        assert!(registry.enter(owner.id()).is_some());
        assert!(registry.enter(owner.id() + 1).is_none());
    }

    #[test]
    fn a_callback_already_inside_sees_closing_once_the_close_begins() {
        let registry = Registry::new();
        let owner = registry.open(());
        let inside = registry.enter(owner.id()).expect("open");
        assert!(!inside.closing());
        let _closing = owner.begin_close(BOUND);
        assert!(inside.closing());
    }

    #[test]
    fn enter_after_begin_close_finds_nothing() {
        let registry = Registry::new();
        let owner = registry.open(());
        let id = owner.id();
        assert!(!owner.slot().closing());
        let _closing = owner.begin_close(BOUND);
        assert!(registry.enter(id).is_none());
    }

    #[test]
    fn a_dropped_owner_unregisters() {
        let registry = Registry::new();
        let owner = registry.open(());
        let id = owner.id();
        drop(owner);
        assert!(registry.enter(id).is_none());
    }

    #[test]
    fn no_callback_inside_is_quiesced_at_the_first_look_even_with_a_zero_bound() {
        let registry = Registry::new();
        let closing = registry.open(()).begin_close(Duration::ZERO);
        assert!(matches!(closing.poll(Duration::ZERO), Poll::Quiesced(_)));
    }

    #[test]
    fn a_callback_inside_holds_the_wait_until_the_bound_then_times_out() {
        let registry = Registry::new();
        let owner = registry.open(());
        let _inside = registry.enter(owner.id()).expect("open");
        let t0 = Duration::from_secs(100);
        let Poll::Waiting(closing) = owner.begin_close(BOUND).poll(t0) else {
            panic!("a callback is inside");
        };
        let Poll::Waiting(closing) = closing.poll(t0 + BOUND - Duration::from_nanos(1)) else {
            panic!("the bound has not passed");
        };
        let Poll::TimedOut(leaked) = closing.poll(t0 + BOUND) else {
            panic!("the bound has passed");
        };
        leaked.release();
    }

    #[test]
    fn the_last_callback_out_quiesces_the_close() {
        let registry = Registry::new();
        let owner = registry.open(());
        let id = owner.id();
        let first = registry.enter(id).expect("open");
        let second = registry.enter(id).expect("a second callback may be inside");
        let Poll::Waiting(closing) = owner.begin_close(BOUND).poll(Duration::ZERO) else {
            panic!("two callbacks are inside");
        };
        drop(first);
        let Poll::Waiting(closing) = closing.poll(Duration::ZERO) else {
            panic!("one callback is still inside");
        };
        drop(second);
        assert!(matches!(closing.poll(Duration::ZERO), Poll::Quiesced(_)));
    }

    #[test]
    fn a_driver_close_noted_inside_a_callback_is_seen_by_the_teardown_and_not_before() {
        let registry = Registry::new();
        let owner = registry.open(());
        let inside = registry.enter(owner.id()).expect("open");
        assert!(!inside.driver_closed());
        inside.note_driver_closed();
        drop(inside);
        let closed = owner.begin_close(BOUND).poll(Duration::ZERO).into_closed();
        assert!(closed.driver_closed());

        let fresh = registry.open(()).begin_close(BOUND);
        assert!(!fresh.poll(Duration::ZERO).into_closed().driver_closed());
    }

    #[test]
    fn a_driver_closed_teardown_runs_nothing_and_leaks_the_state() {
        let drops = AtomicUsize::new(0);
        let registry = Registry::new();
        let owner = registry.open(Counted(&drops));
        registry
            .enter(owner.id())
            .expect("open")
            .note_driver_closed();
        let ran = AtomicBool::new(false);
        let Outcome::Leaked(leaked) = owner
            .begin_close(BOUND)
            .poll(Duration::ZERO)
            .into_closed()
            .teardown(|_| {
                ran.store(true, Ordering::SeqCst);
                true
            })
        else {
            panic!("the driver may still hold the buffers");
        };
        assert!(!ran.load(Ordering::SeqCst));
        drop(leaked);
        assert_eq!(drops.load(Ordering::SeqCst), 0);
    }

    /// Closes `registry`'s input of `state` as far as the OS's own close: nothing
    /// inside, teardown that let go.
    fn closed_at_the_os<S>(
        registry: &Registry<S>,
        state: S,
        bound: Duration,
    ) -> (usize, Confirming<'_, S>) {
        let owner = registry.open(state);
        let id = owner.id();
        let Outcome::Closed(confirming) = owner
            .begin_close(bound)
            .poll(Duration::ZERO)
            .into_closed()
            .teardown(|_| true)
        else {
            panic!("the OS let go");
        };
        (id, confirming)
    }

    #[test]
    fn a_confirmed_close_frees_the_state_once_and_only_then() {
        let drops = AtomicUsize::new(0);
        let registry = Registry::new();
        let (id, confirming) = closed_at_the_os(&registry, Counted(&drops), BOUND);
        assert_eq!(
            drops.load(Ordering::SeqCst),
            0,
            "the OS closing is not the driver's word"
        );
        assert!(registry.confirm(id));
        assert!(matches!(
            confirming.poll(Duration::ZERO),
            Confirm::Confirmed
        ));
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn only_an_input_whose_close_has_begun_is_confirmed() {
        let registry = Registry::new();
        let owner = registry.open(());
        let id = owner.id();
        assert!(!registry.confirm(id), "an open input is not confirmed");
        assert!(!registry.confirm(id + 1), "an unknown id is not confirmed");
        let closing = owner.begin_close(BOUND);
        assert!(registry.enter(id).is_none());
        assert!(registry.confirm(id));
        assert!(registry.confirm(id), "the id stays until the close ends");
        drop(closing);
        assert!(!registry.confirm(id), "a close that ended forgets the id");
    }

    #[test]
    fn an_unconfirmed_close_waits_until_the_bound_then_leaks_the_state() {
        let drops = AtomicUsize::new(0);
        let registry = Registry::new();
        let (_, confirming) = closed_at_the_os(&registry, Counted(&drops), BOUND);
        let t0 = Duration::from_secs(100);
        let Confirm::Waiting(confirming) = confirming.poll(t0) else {
            panic!("the first look starts the wait");
        };
        let Confirm::Waiting(confirming) = confirming.poll(t0 + BOUND - Duration::from_nanos(1))
        else {
            panic!("the bound has not passed");
        };
        let Confirm::TimedOut(leaked) = confirming.poll(t0 + BOUND) else {
            panic!("the bound has passed");
        };
        drop(leaked);
        assert_eq!(
            drops.load(Ordering::SeqCst),
            0,
            "no word from the driver: never freed"
        );
    }

    #[test]
    fn a_zero_bound_looks_once_for_each_wait() {
        let drops = AtomicUsize::new(0);
        let registry = Registry::new();

        // Confirmed already: freed at the one look.
        let (id, confirming) = closed_at_the_os(&registry, Counted(&drops), Duration::ZERO);
        registry.confirm(id);
        assert!(matches!(
            confirming.poll(Duration::ZERO),
            Confirm::Confirmed
        ));
        assert_eq!(drops.load(Ordering::SeqCst), 1);

        // Not confirmed: leaked at the one look.
        let (_, confirming) = closed_at_the_os(&registry, Counted(&drops), Duration::ZERO);
        let Confirm::TimedOut(leaked) = confirming.poll(Duration::ZERO) else {
            panic!("a zero bound does not wait");
        };
        drop(leaked);
        assert_eq!(drops.load(Ordering::SeqCst), 1);

        // A callback inside: leaked at the one look, nothing torn down.
        let owner = registry.open(Counted(&drops));
        let _inside = registry.enter(owner.id()).expect("open");
        let Poll::TimedOut(leaked) = owner.begin_close(Duration::ZERO).poll(Duration::ZERO) else {
            panic!("a zero bound does not wait");
        };
        drop(leaked);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    /// An explicit close waits exactly [`CLOSE_BOUND`] for each of the callbacks
    /// inside and the driver's `MIM_CLOSE`, measured by the `now` it is given.
    #[test]
    fn an_explicit_close_waits_the_close_bound_for_each_wait() {
        assert_eq!(CLOSE_BOUND, Duration::from_secs(2));
        let registry = Registry::new();
        let t0 = Duration::from_secs(7);

        let owner = registry.open(());
        let _inside = registry.enter(owner.id()).expect("open");
        let Poll::Waiting(closing) = owner.begin_close(CLOSE_BOUND).poll(t0) else {
            panic!("a callback is inside");
        };
        let Poll::Waiting(closing) = closing.poll(t0 + CLOSE_BOUND - Duration::from_nanos(1))
        else {
            panic!("the close bound has not passed");
        };
        assert!(matches!(closing.poll(t0 + CLOSE_BOUND), Poll::TimedOut(_)));

        let (_, confirming) = closed_at_the_os(&registry, (), CLOSE_BOUND);
        let Confirm::Waiting(confirming) = confirming.poll(t0) else {
            panic!("the driver has not confirmed");
        };
        let Confirm::Waiting(confirming) =
            confirming.poll(t0 + CLOSE_BOUND - Duration::from_nanos(1))
        else {
            panic!("the close bound has not passed");
        };
        assert!(matches!(
            confirming.poll(t0 + CLOSE_BOUND),
            Confirm::TimedOut(_)
        ));
    }

    #[test]
    fn a_leaked_state_stays_allocated_when_the_leak_is_dropped_and_is_freed_only_by_release() {
        let drops = AtomicUsize::new(0);
        let registry = Registry::new();
        let Poll::Quiesced(closed) = registry
            .open(Counted(&drops))
            .begin_close(BOUND)
            .poll(Duration::ZERO)
        else {
            panic!("nothing is inside");
        };
        let Outcome::Leaked(leaked) = closed.teardown(|_| false) else {
            panic!("the OS has not let go");
        };
        drop(leaked);
        assert_eq!(drops.load(Ordering::SeqCst), 0);

        let registry = Registry::new();
        drop(registry.open(Counted(&drops)).begin_close(BOUND).leak());
        assert_eq!(drops.load(Ordering::SeqCst), 0);

        let Outcome::Leaked(leaked) = registry
            .open(Counted(&drops))
            .begin_close(BOUND)
            .poll(Duration::ZERO)
            .into_closed()
            .teardown(|_| false)
        else {
            panic!("the OS has not let go");
        };
        leaked.release();
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }
}

/// The shipped code under `loom`: `cargo test -p tutti-winmm --release
/// --lib loom_model` with the `loom` cfg flag set.
///
/// The state is a `loom` cell standing for what the OS writes and the teardown
/// frees (the headers and buffers). A callback reads it inside an [`Inside`];
/// the teardown writes it, and its drop writes it again, so loom reports any
/// interleaving in which a read and a write are not ordered by the protocol.
/// Over every interleaving:
///
/// - a callback either finds nothing or finishes its read before the teardown
///   runs;
/// - the state is dropped exactly once, by whichever reference goes last;
/// - a timed-out close never runs the teardown, and its [`Leaked`] frees the
///   state once the stuck callback has gone;
/// - a close waits for the driver's `MIM_CLOSE` (the `driver` thread: its last
///   read of the state, then [`Registry::confirm`]) before the state is freed, and
///   a close that looks once (a drop) either sees the confirmation and frees the
///   state, or leaks it and frees it only when the driver has gone.
///
/// `Inside`'s `Release` decrement against `Closing::poll`'s `Acquire` load is
/// what orders a callback's read before the teardown's write: weakening either
/// fails the models over callbacks. The driver's read before `confirm` is ordered
/// before the free by the `confirmed` flag and, redundantly, by the registry lock
/// that `confirm` and the close's removal of the id share.
#[cfg(all(test, loom))]
#[allow(unsafe_code)]
mod loom_model {
    use loom::cell::UnsafeCell;
    use loom::thread;

    use super::*;

    struct Probe {
        cell: UnsafeCell<u32>,
        drops: Arc<AtomicUsize>,
    }

    // SAFETY: the cell is read and written only as the protocol
    // orders them, which is what the model checks.
    unsafe impl Sync for Probe {}

    impl Probe {
        fn new(drops: &Arc<AtomicUsize>) -> Self {
            Self {
                cell: UnsafeCell::new(0),
                drops: Arc::clone(drops),
            }
        }

        fn read(&self) {
            // SAFETY: a shared access loom checks.
            self.cell.with(|p| unsafe { *p });
        }

        fn teardown(&self) {
            // SAFETY: an exclusive access loom checks.
            self.cell.with_mut(|p| unsafe { *p = 1 });
        }
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            self.teardown();
            self.drops.fetch_add(1, Ordering::SeqCst);
        }
    }

    type Shared = Arc<Registry<Probe>>;

    /// A callback: reads the state if it finds it, once more for each of
    /// `nested`, each a fresh entry made while the earlier one is held.
    fn callback(registry: &Shared, id: usize, nested: usize) -> thread::JoinHandle<()> {
        let registry = Arc::clone(registry);
        thread::spawn(move || {
            let mut held = Vec::new();
            for _ in 0..=nested {
                if let Some(inside) = registry.enter(id) {
                    inside.read();
                    held.push(inside);
                }
            }
        })
    }

    /// The OS's own thread: its last read of the state (through the raw pointer the
    /// OS holds, not a reference), then the `MIM_CLOSE` the callback records.
    fn driver(registry: &Shared, id: usize, state: &Probe) -> thread::JoinHandle<()> {
        struct Held(*const Probe);
        // SAFETY: the pointer is read only before `confirm`, which is what lets the
        // state be freed: the model checks that order.
        unsafe impl Send for Held {}
        let held = Held(std::ptr::from_ref(state));
        let registry = Arc::clone(registry);
        thread::spawn(move || {
            let held = held;
            // SAFETY: the state is not freed before this thread's `confirm`.
            unsafe { (*held.0).read() };
            // A close that already gave up has forgotten the id: the word comes late
            // and finds nothing.
            let _ = registry.confirm(id);
        })
    }

    /// Runs the teardown of `closed` (the OS closing the port), after which the
    /// driver confirms.
    fn close_at_the_os<'r>(
        registry: &Shared,
        id: usize,
        closed: Closed<'r, Probe>,
    ) -> (Confirming<'r, Probe>, thread::JoinHandle<()>) {
        let mut driver_thread = None;
        let Outcome::Closed(confirming) = closed.teardown(|state| {
            state.teardown();
            driver_thread = Some(driver(registry, id, state));
            true
        }) else {
            panic!("the OS let go");
        };
        (confirming, driver_thread.expect("the teardown ran"))
    }

    /// Polls with the time frozen until the driver has confirmed.
    fn confirmed(mut confirming: Confirming<'_, Probe>) {
        loop {
            match confirming.poll(Duration::ZERO) {
                Confirm::Confirmed => return,
                Confirm::Waiting(again) => {
                    confirming = again;
                    thread::yield_now();
                }
                Confirm::TimedOut(_) => unreachable!("the bound is endless"),
            }
        }
    }

    /// Polls with the time frozen, so only the count decides.
    fn wait(mut closing: Closing<'_, Probe>) -> Closed<'_, Probe> {
        loop {
            match closing.poll(Duration::ZERO) {
                Poll::Quiesced(closed) => return closed,
                Poll::Waiting(again) => {
                    closing = again;
                    thread::yield_now();
                }
                Poll::TimedOut(_) => unreachable!("the bound is endless"),
            }
        }
    }

    fn run(callbacks: &'static [usize]) {
        loom::model(move || {
            let drops = Arc::new(AtomicUsize::new(0));
            let registry: Shared = Arc::new(Registry::new());
            let owner = registry.open(Probe::new(&drops));
            let id = owner.id();
            let threads: Vec<_> = callbacks
                .iter()
                .map(|&n| callback(&registry, id, n))
                .collect();
            let slot = owner.slot();
            let closed = wait(owner.begin_close(Duration::MAX));
            assert!(slot.closing());
            drop(slot);
            if callbacks.len() > 1 {
                // With several callbacks the model is large already: the driver's
                // word comes from this thread, after the teardown. The driver as
                // a thread of its own is checked with one callback.
                let Outcome::Closed(confirming) = closed.teardown(|state| {
                    state.teardown();
                    true
                }) else {
                    panic!("the OS let go");
                };
                assert!(registry.confirm(id));
                assert!(matches!(
                    confirming.poll(Duration::ZERO),
                    Confirm::Confirmed
                ));
            } else {
                let (confirming, driver) = close_at_the_os(&registry, id, closed);
                confirmed(confirming);
                driver.join().expect("driver");
            }
            for t in threads {
                t.join().expect("callback");
            }
            assert_eq!(drops.load(Ordering::SeqCst), 1);
        });
    }

    #[test]
    fn a_callback_racing_the_close_reads_before_the_teardown_or_finds_nothing() {
        run(&[0]);
    }

    /// A callback that marks the driver's close while inside is seen by the
    /// teardown whenever it entered, and never half-seen.
    #[test]
    fn a_driver_close_marked_inside_a_callback_is_seen_by_the_teardown_that_follows_it() {
        loom::model(|| {
            let drops = Arc::new(AtomicUsize::new(0));
            let registry: Shared = Arc::new(Registry::new());
            let owner = registry.open(Probe::new(&drops));
            let id = owner.id();
            let marker = {
                let registry = Arc::clone(&registry);
                thread::spawn(move || {
                    let inside = registry.enter(id)?;
                    inside.note_driver_closed();
                    Some(())
                })
            };
            let closed = wait(owner.begin_close(Duration::MAX));
            let mut ran = false;
            let mut driver_thread = None;
            let outcome = closed.teardown(|state| {
                ran = true;
                state.teardown();
                driver_thread = Some(driver(&registry, id, state));
                true
            });
            let entered = marker.join().expect("callback").is_some();
            // The teardown ran exactly when no driver close was marked, and a
            // marked close leaves the state leaked, never freed.
            assert_eq!(ran, !entered);
            match outcome {
                Outcome::Closed(confirming) => {
                    assert!(!entered);
                    confirmed(confirming);
                    driver_thread
                        .take()
                        .expect("the teardown ran")
                        .join()
                        .expect("driver");
                }
                Outcome::Leaked(leaked) => {
                    assert!(entered);
                    assert_eq!(drops.load(Ordering::SeqCst), 0);
                    leaked.release();
                }
            }
            assert_eq!(drops.load(Ordering::SeqCst), 1);
        });
    }

    #[test]
    fn two_callbacks_and_a_re_entry_all_leave_before_the_teardown() {
        run(&[1, 0]);
    }

    #[test]
    fn a_timed_out_close_runs_no_teardown_and_its_leak_frees_the_state_after_the_callback() {
        loom::model(|| {
            let drops = Arc::new(AtomicUsize::new(0));
            let registry: Shared = Arc::new(Registry::new());
            let owner = registry.open(Probe::new(&drops));
            let id = owner.id();
            let go = Arc::new(AtomicBool::new(false));
            let stuck = {
                let (registry, go) = (Arc::clone(&registry), Arc::clone(&go));
                thread::spawn(move || {
                    let Some(inside) = registry.enter(id) else {
                        return;
                    };
                    while !go.load(Ordering::Acquire) {
                        thread::yield_now();
                    }
                    inside.read();
                })
            };
            let leaked = match owner.begin_close(Duration::ZERO).poll(Duration::ZERO) {
                // The callback had not entered, and now cannot.
                Poll::Quiesced(closed) => {
                    // The bound is zero, so the confirmation is looked for once,
                    // after the driver has sent it.
                    let (confirming, driver) = close_at_the_os(&registry, id, closed);
                    driver.join().expect("driver");
                    assert!(matches!(
                        confirming.poll(Duration::ZERO),
                        Confirm::Confirmed
                    ));
                    None
                }
                Poll::TimedOut(leaked) => Some(leaked),
                Poll::Waiting(_) => unreachable!("a zero bound does not wait"),
            };
            go.store(true, Ordering::Release);
            stuck.join().expect("callback");
            if let Some(leaked) = leaked {
                // The callback is gone; the leak is the last reference.
                assert_eq!(drops.load(Ordering::SeqCst), 0);
                leaked.release();
            }
            assert_eq!(drops.load(Ordering::SeqCst), 1);
        });
    }

    #[test]
    fn a_leak_taken_without_waiting_frees_the_state_only_after_the_callback_inside_leaves() {
        loom::model(|| {
            let drops = Arc::new(AtomicUsize::new(0));
            let registry: Shared = Arc::new(Registry::new());
            let owner = registry.open(Probe::new(&drops));
            let reader = callback(&registry, owner.id(), 0);
            let leaked = owner.begin_close(Duration::MAX).leak();
            reader.join().expect("callback");
            assert_eq!(drops.load(Ordering::SeqCst), 0);
            leaked.release();
            assert_eq!(drops.load(Ordering::SeqCst), 1);
        });
    }

    #[test]
    fn a_close_the_os_did_not_release_keeps_the_state_until_the_leak_drops() {
        loom::model(|| {
            let drops = Arc::new(AtomicUsize::new(0));
            let registry: Shared = Arc::new(Registry::new());
            let owner = registry.open(Probe::new(&drops));
            let closed = wait(owner.begin_close(Duration::MAX));
            let Outcome::Leaked(leaked) = closed.teardown(|state| {
                state.teardown();
                false
            }) else {
                panic!("the OS did not let go");
            };
            assert_eq!(drops.load(Ordering::SeqCst), 0);
            leaked.release();
            assert_eq!(drops.load(Ordering::SeqCst), 1);
        });
    }

    /// A drop looks once, with no wait: whatever the callbacks and the driver are
    /// doing, the state is freed exactly once, the teardown never overlaps a
    /// callback's read, and it is freed before the driver's word only never.
    #[test]
    fn a_drop_looks_once_and_frees_the_state_exactly_when_it_may() {
        loom::model(|| {
            let drops = Arc::new(AtomicUsize::new(0));
            let registry: Shared = Arc::new(Registry::new());
            let owner = registry.open(Probe::new(&drops));
            let id = owner.id();
            let reader = callback(&registry, id, 0);
            let mut driver_thread = None;
            let mut leaked = None;
            match owner.begin_close(Duration::ZERO).poll(Duration::ZERO) {
                Poll::Quiesced(closed) => {
                    let (confirming, driver) = close_at_the_os(&registry, id, closed);
                    driver_thread = Some(driver);
                    match confirming.poll(Duration::ZERO) {
                        Confirm::Confirmed => {}
                        Confirm::TimedOut(held) => leaked = Some(held),
                        Confirm::Waiting(_) => unreachable!("a zero bound does not wait"),
                    }
                }
                Poll::TimedOut(held) => leaked = Some(held),
                Poll::Waiting(_) => unreachable!("a zero bound does not wait"),
            }
            reader.join().expect("callback");
            if let Some(driver) = driver_thread {
                driver.join().expect("driver");
            }
            match leaked {
                // Looked too early: nothing frees it but the owner's release.
                Some(leaked) => {
                    assert_eq!(drops.load(Ordering::SeqCst), 0);
                    leaked.release();
                }
                None => {}
            }
            assert_eq!(drops.load(Ordering::SeqCst), 1);
        });
    }
}
