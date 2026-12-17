//! The lifetime of an open input against its callback: who may touch the
//! state, and when it may be torn down.
//!
//! The OS calls a callback on a thread of its own, possibly after the owner has
//! begun to close, and names its input by an id, never a pointer. The state
//! lives in a [`Slot`] that a [`Registry`] holds one `Arc` of per open input:
//!
//! - [`Registry::enter`] looks the id up and counts the callback in, both
//!   under the registry lock; the returned [`CallbackGuard`] keeps the slot allocated
//!   and ends the count when dropped, however the callback leaves;
//! - [`Owner::begin_close`] sets [`Slot::closing`] under the same lock, so after it
//!   no `enter` finds the slot and the count only falls; the flag is also the
//!   early-out for callbacks already inside. The id stays in the registry so the
//!   driver's `MIM_CLOSE` for the close can still be told apart ([`Registry::record_mim_close`]);
//! - [`WaitForCallbacks::poll`] reports [`CallbacksPoll::Ready`] once the count reads 0. The
//!   [`NoCallbacks`] it carries is the proof that no callback is inside or can
//!   enter, and the reset and close that frees what the OS holds (reset, unprepare,
//!   close) runs only through [`NoCallbacks::reset_and_close`], which says whether the OS
//!   let go;
//! - a reset and close whose `midiInClose` succeeded gives a [`WaitForMimClose`]: the OS
//!   closed the port, and the driver says it is done with the state by sending
//!   `MIM_CLOSE`, which a callback records with [`Registry::record_mim_close`]. Only
//!   [`MimClosePoll::Received`] lets the state go;
//! - [`CallbacksPoll::TimedOut`], [`WaitForCallbacks::leak`], a reset and close the OS did not
//!   complete and [`MimClosePoll::TimedOut`] give a [`Leaked`] instead, which owns the
//!   slot and never frees it: the OS may still reach the state, so dropping a
//!   `Leaked` leaks it.
//!
//! A callback that sees the driver close the port records it with
//! [`Slot::set_driver_closed`]. [`NoCallbacks::reset_and_close`] then runs no reset and close,
//! because the OS has declared the handle invalid (and may have reused its
//! value), and gives a [`Leaked`]: the driver may still hold the headers and
//! buffers, so the state is never freed. The mark is made while the callback is
//! inside, so a [`NoCallbacks`] always sees it.
//!
//! No callback that entered holds a reference the reset and close could free, because
//! the count is final (above) before the reset and close starts, and the slot itself
//! is an `Arc`, so a callback that outlives the owner leaves last and frees it.
//!
//! The owner decides what a wait is: [`WaitForCallbacks::poll`] and [`WaitForMimClose::poll`]
//! take the time as a `Duration` from any origin the caller keeps, and read no
//! clock. An explicit close waits up to [`CLOSE_TIMEOUT`] for each; a drop gives
//! both a zero timeout, so each is looked at once and never waited on.
//!
//! The models in `loom_model` and the tests above run this code. They cover the
//! registry, the slot, the closing flag and the two waits. They do not cover the
//! buffer protocol in `input`: the callback's `Buffer::done` hand-back (`MarkDone`)
//! and the worker's `driver_closed()` check followed by `midiInAddBuffer`. That
//! protocol is not modelled, because it is built from the OS's `MIDIHDR`, `Buffer`
//! and `Shared`, which exist only on Windows; its soundness is argued by the close's
//! order (the worker is joined before `midiInClose`) and the `driver_closed()`
//! check before each queueing, not checked by an exhaustive schedule.

#![deny(unsafe_code)]

use std::ops::Deref;
use std::time::Duration;

use sync::{Arc, AtomicBool, AtomicUsize, Mutex, Ordering};

/// How long an explicit close waits for the callbacks inside to leave, and then
/// for the driver's `MIM_CLOSE`: two seconds each. A driver closes its port in
/// milliseconds; the timeout only ends a wait on a driver that never answers.
#[cfg_attr(loom, allow(dead_code))]
#[cfg(test)]
pub(crate) const CLOSE_TIMEOUT: Duration = Duration::from_secs(2);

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
    callbacks_inside: AtomicUsize,
    closing: AtomicBool,
    /// Set by a callback inside when the driver has closed the port.
    driver_closed: AtomicBool,
    /// Set by [`Registry::record_mim_close`] when the driver's `MIM_CLOSE` came after the
    /// close began: the driver is done with the state.
    mim_close_received: AtomicBool,
}

impl<S> Slot<S> {
    /// Whether the owner has begun to close: what a callback already inside
    /// does not start now, and what the worker no longer feeds.
    pub(crate) fn closing(&self) -> bool {
        self.closing.load(Ordering::Acquire)
    }

    /// Records that the driver closed the port (`MIM_CLOSE`): the OS documents
    /// the handle as no longer valid, so a reset and close must not call the OS with
    /// it. A callback calls this while it is [`CallbackGuard`], so the mark is made
    /// before the count a [`NoCallbacks`] proves is 0.
    pub(crate) fn set_driver_closed(&self) {
        self.driver_closed.store(true, Ordering::Release);
    }

    /// Whether a callback has recorded the driver's close. Read by a reset and close,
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
            callbacks_inside: AtomicUsize::new(0),
            closing: AtomicBool::new(false),
            driver_closed: AtomicBool::new(false),
            mim_close_received: AtomicBool::new(false),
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
    pub(crate) fn enter(&self, id: usize) -> Option<CallbackGuard<S>> {
        let slots = self.slots();
        let (_, slot) = slots.iter().find(|(registered, _)| *registered == id)?;
        if slot.closing.load(Ordering::Acquire) {
            return None;
        }
        // Relaxed: the registry lock orders this against the closer's `remove`,
        // so a count the closer's load reads after it is final.
        slot.callbacks_inside.fetch_add(1, Ordering::Relaxed);
        Some(CallbackGuard(Arc::clone(slot)))
    }

    fn remove(&self, id: usize) {
        self.slots().retain(|(registered, _)| *registered != id);
    }

    /// Sets `closing` on the input named `id`, under the lock `enter` takes.
    fn set_closing(&self, id: usize) {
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
    pub(crate) fn record_mim_close(&self, id: usize) -> bool {
        let slots = self.slots();
        let Some((_, slot)) = slots.iter().find(|(registered, _)| *registered == id) else {
            return false;
        };
        if !slot.closing.load(Ordering::Acquire) {
            return false;
        }
        // Release: pairs with the `Acquire` load in `WaitForMimClose::poll`, so what the
        // driver did with the state before it sent `MIM_CLOSE` happens before the
        // free a confirmed close allows.
        slot.mim_close_received.store(true, Ordering::Release);
        true
    }
}

/// A callback inside its body: the count drops when this does.
#[derive(Debug)]
pub(crate) struct CallbackGuard<S>(Arc<Slot<S>>);

impl<S> Deref for CallbackGuard<S> {
    type Target = Slot<S>;
    fn deref(&self) -> &Slot<S> {
        &self.0
    }
}

impl<S> Drop for CallbackGuard<S> {
    fn drop(&mut self) {
        // Release: pairs with the `Acquire` load in `WaitForCallbacks::poll`, so what the
        // callback did with the state happens before a reset and close that follows a
        // count of 0.
        self.0.callbacks_inside.fetch_sub(1, Ordering::Release);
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

    /// Sets `closing`, so no `enter` from here finds the slot. `timeout` is how long
    /// [`WaitForCallbacks::poll`] waits for the callbacks inside, and then
    /// [`WaitForMimClose::poll`] for the driver's `MIM_CLOSE`.
    pub(crate) fn begin_close(mut self, timeout: Duration) -> WaitForCallbacks<'r, S> {
        // The id stays registered, for `Registry::record_mim_close`, until the close
        // ends ([`Registered`]).
        self.registered = false;
        self.registry.set_closing(self.id);
        WaitForCallbacks {
            registered: Registered {
                registry: self.registry,
                id: self.id,
                slot: Arc::clone(&self.slot),
            },
            deadline: Deadline::new(timeout),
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
struct Registered<'r, S> {
    registry: &'r Registry<S>,
    id: usize,
    slot: Arc<Slot<S>>,
}

impl<S> Registered<'_, S> {
    /// A state the OS may still reach: the slot, kept for good.
    fn leak(self) -> Leaked<S> {
        Leaked(Some(Arc::clone(&self.slot)))
    }
}

impl<S> Drop for Registered<'_, S> {
    fn drop(&mut self) {
        self.registry.remove(self.id);
    }
}

/// A wait of up to `timeout`, which the first look starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Deadline {
    timeout: Duration,
    started_at: Option<Duration>,
}

#[cfg_attr(loom, allow(dead_code))]
impl Deadline {
    const fn new(timeout: Duration) -> Self {
        Self {
            timeout,
            started_at: None,
        }
    }

    /// Whether `timeout` has passed since the first look. `now` is a time from any
    /// origin the caller keeps.
    fn passed(&mut self, now: Duration) -> bool {
        let started_at = *self.started_at.get_or_insert(now);
        now.saturating_sub(started_at) >= self.timeout
    }
}

/// A close that waits for the callbacks inside to leave.
#[must_use = "a close that is never polled leaves the port open"]
#[derive(Debug)]
pub(crate) struct WaitForCallbacks<'r, S> {
    registered: Registered<'r, S>,
    deadline: Deadline,
}

/// What one look at a [`WaitForCallbacks`] found.
#[must_use]
#[derive(Debug)]
pub(crate) enum CallbacksPoll<'r, S> {
    /// A callback is inside and the timeout has not passed: look again.
    Pending(WaitForCallbacks<'r, S>),
    /// No callback is inside or can enter.
    Ready(NoCallbacks<'r, S>),
    /// A callback was still inside `timeout` after the first look.
    TimedOut(Leaked<S>),
}

impl<'r, S> WaitForCallbacks<'r, S> {
    /// Looks at the count. `now` is a time from any origin the caller keeps;
    /// the first look starts the wait, so a count that is already 0 never
    /// times out.
    pub(crate) fn poll(mut self, now: Duration) -> CallbacksPoll<'r, S> {
        if self
            .registered
            .slot
            .callbacks_inside
            .load(Ordering::Acquire)
            == 0
        {
            return CallbacksPoll::Ready(NoCallbacks {
                registered: self.registered,
                deadline: self.deadline,
            });
        }
        if self.deadline.passed(now) {
            return CallbacksPoll::TimedOut(self.registered.leak());
        }
        CallbacksPoll::Pending(self)
    }

    /// Gives up without waiting: the OS edge cannot promise it is done with the
    /// state.
    pub(crate) fn leak(self) -> Leaked<S> {
        self.registered.leak()
    }
}

/// A closed input with no callback inside: the reset and close may free what the OS
/// holds of the state.
#[must_use = "a closed input must be torn down"]
#[derive(Debug)]
pub(crate) struct NoCallbacks<'r, S> {
    registered: Registered<'r, S>,
    deadline: Deadline,
}

impl<'r, S> NoCallbacks<'r, S> {
    /// Runs the reset and close, which frees what the OS holds of the state and says
    /// whether it let go (the port closed, or gone); when it did not, the state
    /// is [`Leaked`]. When it did, the state waits for the driver's `MIM_CLOSE`
    /// in a [`WaitForMimClose`].
    ///
    /// After a driver close ([`Slot::set_driver_closed`]) `f` does not run and
    /// the state is [`Leaked`].
    pub(crate) fn reset_and_close(self, f: impl FnOnce(&Slot<S>) -> bool) -> AfterClose<'r, S> {
        if !self.registered.slot.driver_closed() && f(&self.registered.slot) {
            AfterClose::Closed(WaitForMimClose {
                registered: self.registered,
                deadline: self.deadline,
            })
        } else {
            AfterClose::Leaked(self.registered.leak())
        }
    }
}

impl<S> Deref for NoCallbacks<'_, S> {
    type Target = Slot<S>;
    fn deref(&self) -> &Slot<S> {
        &self.registered.slot
    }
}

/// A port the OS closed, whose driver has not yet said it is done with the state.
#[must_use = "a close that is never polled keeps the state allocated"]
#[derive(Debug)]
pub(crate) struct WaitForMimClose<'r, S> {
    registered: Registered<'r, S>,
    deadline: Deadline,
}

/// What one look at a [`WaitForMimClose`] found.
#[must_use]
#[derive(Debug)]
pub(crate) enum MimClosePoll<'r, S> {
    /// The driver has not confirmed and the timeout has not passed: look again.
    Pending(WaitForMimClose<'r, S>),
    /// The driver sent `MIM_CLOSE`: it holds nothing of the state, which is freed
    /// with its last reference.
    Received,
    /// No `MIM_CLOSE` came within `timeout` of the first look.
    TimedOut(Leaked<S>),
}

impl<'r, S> WaitForMimClose<'r, S> {
    /// Looks for the driver's `MIM_CLOSE`. `now` is a time from any origin the
    /// caller keeps; the first look starts the wait, so a confirmation already
    /// there never times out, and a zero timeout looks once.
    pub(crate) fn poll(mut self, now: Duration) -> MimClosePoll<'r, S> {
        if self
            .registered
            .slot
            .mim_close_received
            .load(Ordering::Acquire)
        {
            return MimClosePoll::Received;
        }
        if self.deadline.passed(now) {
            return MimClosePoll::TimedOut(self.registered.leak());
        }
        MimClosePoll::Pending(self)
    }
}

/// A close that waits for the input's worker thread to end, which gives buffers back
/// to winmm and so must be gone before the port is closed.
#[must_use = "a wait that is never polled never ends"]
#[cfg_attr(loom, allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct WaitForWorker {
    deadline: Deadline,
}

/// What one look at a [`WaitForWorker`] found.
#[must_use]
#[cfg_attr(loom, allow(dead_code))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkerPoll {
    /// The worker has not ended and the timeout has not passed: look again.
    Pending(WaitForWorker),
    /// The worker has ended.
    Ended,
    /// The worker had not ended `timeout` after the first look.
    TimedOut,
}

#[cfg_attr(loom, allow(dead_code))]
impl WaitForWorker {
    /// A wait of up to `timeout`.
    pub(crate) const fn new(timeout: Duration) -> Self {
        Self {
            deadline: Deadline::new(timeout),
        }
    }

    /// Looks at the worker: `ended` is whether it has. `now` is a time from any
    /// origin the caller keeps; the first look starts the wait, so a worker that has
    /// already ended never times out.
    pub(crate) fn poll(mut self, now: Duration, ended: bool) -> WorkerPoll {
        if ended {
            return WorkerPoll::Ended;
        }
        if self.deadline.passed(now) {
            return WorkerPoll::TimedOut;
        }
        WorkerPoll::Pending(self)
    }
}

/// How a close ended.
#[must_use]
#[derive(Debug)]
pub(crate) enum AfterClose<'r, S> {
    /// The OS closed the port: the driver's `MIM_CLOSE` is what lets the state go.
    Closed(WaitForMimClose<'r, S>),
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

    const TIMEOUT: Duration = Duration::from_millis(10);

    impl<'r, S> CallbacksPoll<'r, S> {
        fn into_no_callbacks(self) -> NoCallbacks<'r, S> {
            let CallbacksPoll::Ready(closed) = self else {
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
        let _callback_wait = owner.begin_close(TIMEOUT);
        assert!(inside.closing());
    }

    #[test]
    fn enter_after_begin_close_finds_nothing() {
        let registry = Registry::new();
        let owner = registry.open(());
        let id = owner.id();
        assert!(!owner.slot().closing());
        let _callback_wait = owner.begin_close(TIMEOUT);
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
    fn no_callback_inside_has_no_wait_at_the_first_look_even_with_a_zero_timeout() {
        let registry = Registry::new();
        let callback_wait = registry.open(()).begin_close(Duration::ZERO);
        assert!(matches!(
            callback_wait.poll(Duration::ZERO),
            CallbacksPoll::Ready(_)
        ));
    }

    #[test]
    fn a_callback_inside_holds_the_wait_until_the_bound_then_times_out() {
        let registry = Registry::new();
        let owner = registry.open(());
        let _inside = registry.enter(owner.id()).expect("open");
        let t0 = Duration::from_secs(100);
        let CallbacksPoll::Pending(callback_wait) = owner.begin_close(TIMEOUT).poll(t0) else {
            panic!("a callback is inside");
        };
        let CallbacksPoll::Pending(callback_wait) =
            callback_wait.poll(t0 + TIMEOUT - Duration::from_nanos(1))
        else {
            panic!("the timeout has not passed");
        };
        let CallbacksPoll::TimedOut(leaked) = callback_wait.poll(t0 + TIMEOUT) else {
            panic!("the timeout has passed");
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
        let CallbacksPoll::Pending(callback_wait) = owner.begin_close(TIMEOUT).poll(Duration::ZERO)
        else {
            panic!("two callbacks are inside");
        };
        drop(first);
        let CallbacksPoll::Pending(callback_wait) = callback_wait.poll(Duration::ZERO) else {
            panic!("one callback is still inside");
        };
        drop(second);
        assert!(matches!(
            callback_wait.poll(Duration::ZERO),
            CallbacksPoll::Ready(_)
        ));
    }

    #[test]
    fn a_driver_close_noted_inside_a_callback_is_seen_by_the_reset_and_close_and_not_before() {
        let registry = Registry::new();
        let owner = registry.open(());
        let inside = registry.enter(owner.id()).expect("open");
        assert!(!inside.driver_closed());
        inside.set_driver_closed();
        drop(inside);
        let closed = owner
            .begin_close(TIMEOUT)
            .poll(Duration::ZERO)
            .into_no_callbacks();
        assert!(closed.driver_closed());

        let fresh = registry.open(()).begin_close(TIMEOUT);
        assert!(
            !fresh
                .poll(Duration::ZERO)
                .into_no_callbacks()
                .driver_closed()
        );
    }

    #[test]
    fn a_driver_closed_reset_and_close_runs_nothing_and_leaks_the_state() {
        let drops = AtomicUsize::new(0);
        let registry = Registry::new();
        let owner = registry.open(Counted(&drops));
        registry
            .enter(owner.id())
            .expect("open")
            .set_driver_closed();
        let ran = AtomicBool::new(false);
        let AfterClose::Leaked(leaked) = owner
            .begin_close(TIMEOUT)
            .poll(Duration::ZERO)
            .into_no_callbacks()
            .reset_and_close(|_| {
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
    /// inside, reset and close that let go.
    fn closed_at_the_os<S>(
        registry: &Registry<S>,
        state: S,
        timeout: Duration,
    ) -> (usize, WaitForMimClose<'_, S>) {
        let owner = registry.open(state);
        let id = owner.id();
        let AfterClose::Closed(mim_close_wait) = owner
            .begin_close(timeout)
            .poll(Duration::ZERO)
            .into_no_callbacks()
            .reset_and_close(|_| true)
        else {
            panic!("the OS let go");
        };
        (id, mim_close_wait)
    }

    #[test]
    fn a_confirmed_close_frees_the_state_once_and_only_then() {
        let drops = AtomicUsize::new(0);
        let registry = Registry::new();
        let (id, mim_close_wait) = closed_at_the_os(&registry, Counted(&drops), TIMEOUT);
        assert_eq!(
            drops.load(Ordering::SeqCst),
            0,
            "the OS callback_wait is not the driver's word"
        );
        assert!(registry.record_mim_close(id));
        assert!(matches!(
            mim_close_wait.poll(Duration::ZERO),
            MimClosePoll::Received
        ));
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn only_an_input_whose_close_has_begun_is_confirmed() {
        let registry = Registry::new();
        let owner = registry.open(());
        let id = owner.id();
        assert!(
            !registry.record_mim_close(id),
            "an open input is not confirmed"
        );
        assert!(
            !registry.record_mim_close(id + 1),
            "an unknown id is not confirmed"
        );
        let callback_wait = owner.begin_close(TIMEOUT);
        assert!(registry.enter(id).is_none());
        assert!(registry.record_mim_close(id));
        assert!(
            registry.record_mim_close(id),
            "the id stays until the close ends"
        );
        drop(callback_wait);
        assert!(
            !registry.record_mim_close(id),
            "a close that ended forgets the id"
        );
    }

    #[test]
    fn an_unconfirmed_close_waits_until_the_timeout_then_leaks_the_state() {
        let drops = AtomicUsize::new(0);
        let registry = Registry::new();
        let (_, mim_close_wait) = closed_at_the_os(&registry, Counted(&drops), TIMEOUT);
        let t0 = Duration::from_secs(100);
        let MimClosePoll::Pending(mim_close_wait) = mim_close_wait.poll(t0) else {
            panic!("the first look starts the wait");
        };
        let MimClosePoll::Pending(mim_close_wait) =
            mim_close_wait.poll(t0 + TIMEOUT - Duration::from_nanos(1))
        else {
            panic!("the timeout has not passed");
        };
        let MimClosePoll::TimedOut(leaked) = mim_close_wait.poll(t0 + TIMEOUT) else {
            panic!("the timeout has passed");
        };
        drop(leaked);
        assert_eq!(
            drops.load(Ordering::SeqCst),
            0,
            "no word from the driver: never freed"
        );
    }

    #[test]
    fn a_zero_timeout_looks_once_for_each_wait() {
        let drops = AtomicUsize::new(0);
        let registry = Registry::new();

        // Confirmed already: freed at the one look.
        let (id, mim_close_wait) = closed_at_the_os(&registry, Counted(&drops), Duration::ZERO);
        registry.record_mim_close(id);
        assert!(matches!(
            mim_close_wait.poll(Duration::ZERO),
            MimClosePoll::Received
        ));
        assert_eq!(drops.load(Ordering::SeqCst), 1);

        // Not confirmed: leaked at the one look.
        let (_, mim_close_wait) = closed_at_the_os(&registry, Counted(&drops), Duration::ZERO);
        let MimClosePoll::TimedOut(leaked) = mim_close_wait.poll(Duration::ZERO) else {
            panic!("a zero timeout does not wait");
        };
        drop(leaked);
        assert_eq!(drops.load(Ordering::SeqCst), 1);

        // A callback inside: leaked at the one look, nothing torn down.
        let owner = registry.open(Counted(&drops));
        let _inside = registry.enter(owner.id()).expect("open");
        let CallbacksPoll::TimedOut(leaked) =
            owner.begin_close(Duration::ZERO).poll(Duration::ZERO)
        else {
            panic!("a zero timeout does not wait");
        };
        drop(leaked);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    /// An explicit close waits exactly [`CLOSE_TIMEOUT`] for each of the callbacks
    /// inside and the driver's `MIM_CLOSE`, measured by the `now` it is given.
    #[test]
    fn an_explicit_close_waits_the_close_timeout_for_each_wait() {
        assert_eq!(CLOSE_TIMEOUT, Duration::from_secs(2));
        let registry = Registry::new();
        let t0 = Duration::from_secs(7);

        let owner = registry.open(());
        let _inside = registry.enter(owner.id()).expect("open");
        let CallbacksPoll::Pending(callback_wait) = owner.begin_close(CLOSE_TIMEOUT).poll(t0)
        else {
            panic!("a callback is inside");
        };
        let CallbacksPoll::Pending(callback_wait) =
            callback_wait.poll(t0 + CLOSE_TIMEOUT - Duration::from_nanos(1))
        else {
            panic!("the close timeout has not passed");
        };
        assert!(matches!(
            callback_wait.poll(t0 + CLOSE_TIMEOUT),
            CallbacksPoll::TimedOut(_)
        ));

        let (_, mim_close_wait) = closed_at_the_os(&registry, (), CLOSE_TIMEOUT);
        let MimClosePoll::Pending(mim_close_wait) = mim_close_wait.poll(t0) else {
            panic!("the driver has not confirmed");
        };
        let MimClosePoll::Pending(mim_close_wait) =
            mim_close_wait.poll(t0 + CLOSE_TIMEOUT - Duration::from_nanos(1))
        else {
            panic!("the close timeout has not passed");
        };
        assert!(matches!(
            mim_close_wait.poll(t0 + CLOSE_TIMEOUT),
            MimClosePoll::TimedOut(_)
        ));
    }

    /// The wait for the worker is [`CLOSE_TIMEOUT`] from the first look, measured by
    /// the `now` it is given, and a worker that has ended is never timed out.
    #[test]
    fn the_wait_for_the_worker_times_out_exactly_at_the_close_timeout() {
        let t0 = Duration::from_secs(7);
        let WorkerPoll::Pending(wait) = WaitForWorker::new(CLOSE_TIMEOUT).poll(t0, false) else {
            panic!("the worker has not ended");
        };
        let WorkerPoll::Pending(wait) =
            wait.poll(t0 + CLOSE_TIMEOUT - Duration::from_nanos(1), false)
        else {
            panic!("the close timeout has not passed");
        };
        assert_eq!(
            wait.poll(t0 + CLOSE_TIMEOUT, true),
            WorkerPoll::Ended,
            "a worker that ended at the deadline is ended"
        );
        assert_eq!(wait.poll(t0 + CLOSE_TIMEOUT, false), WorkerPoll::TimedOut);
    }

    /// A worker that has ended at the first look is ended, even with a zero timeout;
    /// one that has not is timed out at once.
    #[test]
    fn a_zero_wait_for_the_worker_looks_once() {
        let now = Duration::from_secs(3);
        assert_eq!(
            WaitForWorker::new(Duration::ZERO).poll(now, true),
            WorkerPoll::Ended
        );
        assert_eq!(
            WaitForWorker::new(Duration::ZERO).poll(now, false),
            WorkerPoll::TimedOut
        );
    }

    #[test]
    fn a_leaked_state_stays_allocated_when_the_leak_is_dropped_and_is_freed_only_by_release() {
        let drops = AtomicUsize::new(0);
        let registry = Registry::new();
        let CallbacksPoll::Ready(closed) = registry
            .open(Counted(&drops))
            .begin_close(TIMEOUT)
            .poll(Duration::ZERO)
        else {
            panic!("nothing is inside");
        };
        let AfterClose::Leaked(leaked) = closed.reset_and_close(|_| false) else {
            panic!("the OS has not let go");
        };
        drop(leaked);
        assert_eq!(drops.load(Ordering::SeqCst), 0);

        let registry = Registry::new();
        drop(registry.open(Counted(&drops)).begin_close(TIMEOUT).leak());
        assert_eq!(drops.load(Ordering::SeqCst), 0);

        let AfterClose::Leaked(leaked) = registry
            .open(Counted(&drops))
            .begin_close(TIMEOUT)
            .poll(Duration::ZERO)
            .into_no_callbacks()
            .reset_and_close(|_| false)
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
/// The state is a `loom` cell standing for what the OS writes and the reset and close
/// frees (the headers and buffers). A callback reads it inside an [`CallbackGuard`];
/// the reset and close writes it, and its drop writes it again, so loom reports any
/// interleaving in which a read and a write are not ordered by the protocol.
/// Over every interleaving:
///
/// - a callback either finds nothing or finishes its read before the reset and close
///   runs;
/// - the state is dropped exactly once, by whichever reference goes last;
/// - a timed-out close never runs the reset and close, and its [`Leaked`] frees the
///   state once the stuck callback has gone;
/// - a close waits for the driver's `MIM_CLOSE` (the `driver` thread: its last
///   read of the state, then [`Registry::record_mim_close`]) before the state is freed, and
///   a close that looks once (a drop) either sees the confirmation and frees the
///   state, or leaks it and frees it only when the driver has gone.
///
/// The registry and the drop count are leaked (`&'static`), so no thread counts a
/// reference to them: only the references the protocol keeps are modelled.
///
/// `CallbackGuard`'s `Release` decrement against `WaitForCallbacks::poll`'s `Acquire` load is
/// what orders a callback's read before the reset and close's write: weakening either
/// fails the models over callbacks. The driver's read before `record_mim_close` is ordered
/// before the free by the `mim_close_received` flag and, redundantly, by the registry lock
/// that `record_mim_close` and the close's removal of the id share.
#[cfg(all(test, loom))]
#[allow(unsafe_code)]
mod loom_model {
    use loom::cell::UnsafeCell;
    use loom::thread;

    use super::*;

    struct Probe {
        cell: UnsafeCell<u32>,
        drops: &'static AtomicUsize,
    }

    // SAFETY: the cell is read and written only as the protocol
    // orders them, which is what the model checks.
    unsafe impl Sync for Probe {}

    impl Probe {
        fn new(drops: &'static AtomicUsize) -> Self {
            Self {
                cell: UnsafeCell::new(0),
                drops,
            }
        }

        fn read(&self) {
            // SAFETY: a shared access loom checks.
            self.cell.with(|p| unsafe { *p });
        }

        fn reset_and_close(&self) {
            // SAFETY: an exclusive access loom checks.
            self.cell.with_mut(|p| unsafe { *p = 1 });
        }
    }

    impl Drop for Probe {
        fn drop(&mut self) {
            self.reset_and_close();
            self.drops.fetch_add(1, Ordering::SeqCst);
        }
    }

    type Shared = &'static Registry<Probe>;

    /// A drop count that outlives the model's threads.
    fn counter() -> &'static AtomicUsize {
        Box::leak(Box::new(AtomicUsize::new(0)))
    }

    /// A registry that outlives the model's threads, so no thread counts a reference
    /// to it; the references the protocol keeps (`Slot`'s) stay `Arc`.
    fn shared() -> Shared {
        Box::leak(Box::new(Registry::new()))
    }

    /// A callback: reads the state if it finds it, once more for each of
    /// `nested`, each a fresh entry made while the earlier one is still open.
    fn callback(registry: Shared, id: usize, nested: usize) -> thread::JoinHandle<()> {
        thread::spawn(move || {
            let mut entered = Vec::new();
            for _ in 0..=nested {
                if let Some(inside) = registry.enter(id) {
                    inside.read();
                    entered.push(inside);
                }
            }
        })
    }

    /// The OS's own thread: its last read of the state (through the raw pointer the
    /// OS holds, not a reference), then the `MIM_CLOSE` the callback records.
    fn driver(registry: Shared, id: usize, state: &Probe) -> thread::JoinHandle<()> {
        struct SendPtr(*const Probe);
        // SAFETY: the pointer is read only before `record_mim_close`, which is what lets the
        // state be freed: the model checks that order.
        unsafe impl Send for SendPtr {}
        let ptr = SendPtr(std::ptr::from_ref(state));

        thread::spawn(move || {
            let ptr = ptr;
            // SAFETY: the state is not freed before this thread's `record_mim_close`.
            unsafe { (*ptr.0).read() };
            // A close that already gave up has forgotten the id: the word comes late
            // and finds nothing.
            let _ = registry.record_mim_close(id);
        })
    }

    /// Runs the reset and close of `closed` (the OS closing the port), after which the
    /// driver confirms.
    fn close_at_the_os<'r>(
        registry: Shared,
        id: usize,
        closed: NoCallbacks<'r, Probe>,
    ) -> (WaitForMimClose<'r, Probe>, thread::JoinHandle<()>) {
        let mut driver_thread = None;
        let AfterClose::Closed(mim_close_wait) = closed.reset_and_close(|state| {
            state.reset_and_close();
            driver_thread = Some(driver(registry, id, state));
            true
        }) else {
            panic!("the OS let go");
        };
        (
            mim_close_wait,
            driver_thread.expect("the reset_and_close ran"),
        )
    }

    /// Polls with the time frozen until the driver has confirmed.
    fn mim_close_received(mut mim_close_wait: WaitForMimClose<'_, Probe>) {
        loop {
            match mim_close_wait.poll(Duration::ZERO) {
                MimClosePoll::Received => return,
                MimClosePoll::Pending(again) => {
                    mim_close_wait = again;
                    thread::yield_now();
                }
                MimClosePoll::TimedOut(_) => unreachable!("the timeout is endless"),
            }
        }
    }

    /// Polls with the time frozen, so only the count decides.
    fn wait(mut callback_wait: WaitForCallbacks<'_, Probe>) -> NoCallbacks<'_, Probe> {
        loop {
            match callback_wait.poll(Duration::ZERO) {
                CallbacksPoll::Ready(closed) => return closed,
                CallbacksPoll::Pending(again) => {
                    callback_wait = again;
                    thread::yield_now();
                }
                CallbacksPoll::TimedOut(_) => unreachable!("the timeout is endless"),
            }
        }
    }

    fn run(callbacks: &'static [usize]) {
        loom::model(move || {
            let drops = counter();
            let registry = shared();
            let owner = registry.open(Probe::new(drops));
            let id = owner.id();
            let threads: Vec<_> = callbacks
                .iter()
                .map(|&n| callback(registry, id, n))
                .collect();
            let slot = owner.slot();
            let closed = wait(owner.begin_close(Duration::MAX));
            assert!(slot.closing());
            drop(slot);
            if callbacks.len() > 1 {
                // With several callbacks the model is large already: the driver's
                // word comes from this thread, after the reset and close. The driver as
                // a thread of its own is checked with one callback.
                let AfterClose::Closed(mim_close_wait) = closed.reset_and_close(|state| {
                    state.reset_and_close();
                    true
                }) else {
                    panic!("the OS let go");
                };
                assert!(registry.record_mim_close(id));
                assert!(matches!(
                    mim_close_wait.poll(Duration::ZERO),
                    MimClosePoll::Received
                ));
            } else {
                let (mim_close_wait, driver) = close_at_the_os(registry, id, closed);
                mim_close_received(mim_close_wait);
                driver.join().expect("driver");
            }
            for t in threads {
                t.join().expect("callback");
            }
            assert_eq!(drops.load(Ordering::SeqCst), 1);
        });
    }

    #[test]
    fn a_callback_racing_the_close_reads_before_the_reset_and_close_or_finds_nothing() {
        run(&[0]);
    }

    /// A callback that marks the driver's close while inside is seen by the
    /// reset and close whenever it entered, and never half-seen.
    #[test]
    fn a_driver_close_marked_inside_a_callback_is_seen_by_the_reset_and_close_that_follows_it() {
        loom::model(|| {
            let drops = counter();
            let registry = shared();
            let owner = registry.open(Probe::new(drops));
            let id = owner.id();
            let marker = {
                thread::spawn(move || {
                    let inside = registry.enter(id)?;
                    inside.set_driver_closed();
                    Some(())
                })
            };
            let closed = wait(owner.begin_close(Duration::MAX));
            let mut ran = false;
            let mut driver_thread = None;
            let after = closed.reset_and_close(|state| {
                ran = true;
                state.reset_and_close();
                driver_thread = Some(driver(registry, id, state));
                true
            });
            let entered = marker.join().expect("callback").is_some();
            // The reset and close ran exactly when no driver close was marked, and a
            // marked close leaves the state leaked, never freed.
            assert_eq!(ran, !entered);
            match after {
                AfterClose::Closed(mim_close_wait) => {
                    assert!(!entered);
                    mim_close_received(mim_close_wait);
                    driver_thread
                        .take()
                        .expect("the reset_and_close ran")
                        .join()
                        .expect("driver");
                }
                AfterClose::Leaked(leaked) => {
                    assert!(entered);
                    assert_eq!(drops.load(Ordering::SeqCst), 0);
                    leaked.release();
                }
            }
            assert_eq!(drops.load(Ordering::SeqCst), 1);
        });
    }

    /// One callback that enters again while it holds the first guard: the count goes
    /// 0, 1, 2 and back, and the close waits for all of it.
    #[test]
    fn a_callback_that_enters_again_leaves_before_the_reset_and_close() {
        run(&[1]);
    }

    /// Two callbacks entering at once. The nested entry and the second callback are
    /// separate models: together they are millions of interleavings, and each
    /// alone checks the count's `Release` decrement against the close's `Acquire` load.
    #[test]
    fn two_callbacks_all_leave_before_the_reset_and_close() {
        run(&[0, 0]);
    }

    #[test]
    fn a_timed_out_close_runs_no_reset_and_close_and_its_leak_frees_the_state_after_the_callback() {
        loom::model(|| {
            let drops = counter();
            let registry = shared();
            let owner = registry.open(Probe::new(drops));
            let id = owner.id();
            let go = Arc::new(AtomicBool::new(false));
            let stuck = {
                let go = Arc::clone(&go);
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
                CallbacksPoll::Ready(closed) => {
                    // The timeout is zero, so the confirmation is looked for once,
                    // after the driver has sent it.
                    let (mim_close_wait, driver) = close_at_the_os(registry, id, closed);
                    driver.join().expect("driver");
                    assert!(matches!(
                        mim_close_wait.poll(Duration::ZERO),
                        MimClosePoll::Received
                    ));
                    None
                }
                CallbacksPoll::TimedOut(leaked) => Some(leaked),
                CallbacksPoll::Pending(_) => unreachable!("a zero timeout does not wait"),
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
            let drops = counter();
            let registry = shared();
            let owner = registry.open(Probe::new(drops));
            let reader = callback(registry, owner.id(), 0);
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
            let drops = counter();
            let registry = shared();
            let owner = registry.open(Probe::new(drops));
            let closed = wait(owner.begin_close(Duration::MAX));
            let AfterClose::Leaked(leaked) = closed.reset_and_close(|state| {
                state.reset_and_close();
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
    /// doing, the state is freed exactly once, the reset and close never overlaps a
    /// callback's read, and it is freed before the driver's word only never.
    #[test]
    fn a_drop_looks_once_and_frees_the_state_exactly_when_it_may() {
        loom::model(|| {
            let drops = counter();
            let registry = shared();
            let owner = registry.open(Probe::new(drops));
            let id = owner.id();
            let reader = callback(registry, id, 0);
            let mut driver_thread = None;
            let mut leaked = None;
            match owner.begin_close(Duration::ZERO).poll(Duration::ZERO) {
                CallbacksPoll::Ready(closed) => {
                    let (mim_close_wait, driver) = close_at_the_os(registry, id, closed);
                    driver_thread = Some(driver);
                    match mim_close_wait.poll(Duration::ZERO) {
                        MimClosePoll::Received => {}
                        MimClosePoll::TimedOut(state) => leaked = Some(state),
                        MimClosePoll::Pending(_) => unreachable!("a zero timeout does not wait"),
                    }
                }
                CallbacksPoll::TimedOut(state) => leaked = Some(state),
                CallbacksPoll::Pending(_) => unreachable!("a zero timeout does not wait"),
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
