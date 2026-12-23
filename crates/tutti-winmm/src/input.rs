//! An open winmm input.
//!
//! # Who may touch what, and when
//!
//! winmm calls the input's callback on a thread of its own and documents no
//! wait for a callback in flight when a port is reset or closed. So the
//! callback is handed an *id*, not a pointer, and the open-callback-close
//! protocol (the registry, the count of callbacks inside, the closing flag and
//! the give-up on a stuck callback) is `lifetime`'s, which has no OS call and
//! is modelled under `loom`. This file is its edge:
//!
//! - closing the input marks it closing first, so no callback that has not yet
//!   looked it up finds anything. [`Input::close`] then waits (bounded by
//!   its `timeout`) for the callbacks already inside to leave; only a `NoCallbacks` it
//!   gets back from that lets it reset, unprepare and close the port, and it
//!   then waits (bounded) for the driver's `MIM_CLOSE`, which says the driver
//!   holds nothing of the state. Dropping the input is the same without a wait: it
//!   looks once, and a callback still inside or a `MIM_CLOSE` not yet seen is a
//!   `Leaked`, which keeps the state allocated (and the port open, if the callbacks
//!   were never waited out);
//! - the callback is not confined to what a `MIDIINPROC` may call. It takes two
//!   user-mode locks, which are outside that list: the registry's, taken only for
//!   a scan of the open inputs' slots, and the handler's `Mutex` in `dispatch`,
//!   taken for the handler's call, inside a `Fuse` that contains a panic of the
//!   handler. It also calls `SetEvent` (through
//!   `MarkDone::drop` and the worker's wake), which is on the list. It calls no
//!   other function of the system's, and the buffers go back to winmm only from
//!   the worker;
//! - the callback only hands the recorded bytes to the handler and marks the
//!   buffer done; a worker thread gives the buffer back to winmm, because
//!   `midiInAddBuffer` is not one of the calls a `MIDIINPROC` may make.

use std::time::Duration;

use tutti_midi1::data_format::parse_exact;
use tutti_midi1::{Message, MidiChannel, channel_voice, system};

/// The message of a packed short message. `None` for a status that is not a
/// message (a stray data byte, or a SysEx status, which winmm sends as a buffer).
pub(crate) fn unpack(packed: u32) -> Option<Message> {
    let [status, d1, d2, _] = packed.to_le_bytes();
    parse_exact(&[status, d1, d2])
}

/// What winmm delivered, with its timestamp.
///
/// The timestamp is a `DWORD` of milliseconds that wraps after 49.7 days. A
/// message that follows the one before it by more than 49.7 days aliases: its
/// `timestamp` is short by a whole number of wraps, because a wrap is not seen. A
/// timestamp up to ten seconds before the last (a SysEx buffer that finishes
/// after a short message that came later) keeps the time where it was.
#[cfg_attr(
    not(windows),
    expect(
        unreachable_pub,
        dead_code,
        reason = "exported and constructed by the callback on Windows; other targets build it for the tests"
    )
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Event<'a> {
    /// A channel voice short message (`MIM_DATA`). Running status is already
    /// expanded.
    ChannelVoice {
        /// The channel.
        channel: MidiChannel,
        /// The message.
        message: channel_voice::Message,
        /// The time since the input started ([`Input::start`]).
        timestamp: Duration,
    },
    /// A system common or real time short message (`MIM_DATA`). A status that is
    /// not a message is an [`Event::Error`].
    System {
        /// The message.
        message: system::Message,
        /// The time since the input started.
        timestamp: Duration,
    },
    /// A short message the driver reports invalid (`MIM_ERROR`: "an invalid MIDI
    /// message is received"), as winmm gives it: the packed `DWORD`, status byte
    /// first, low byte first. A `MIM_DATA` word that is not a message (a stray data
    /// byte, or a SysEx status, which winmm sends as a buffer) is delivered the
    /// same way: both are a short message that is not valid, and a handler that
    /// logs or counts one reads them alike.
    Error {
        /// The invalid message.
        message: u32,
        /// The time since the input started.
        timestamp: Duration,
    },
    /// Bytes of a System Exclusive message (`MIM_LONGDATA`): a message that
    /// fills a buffer continues in the next event, with no `0xF7` between.
    Long {
        /// The bytes winmm recorded, valid for the call only.
        data: &'a [u8],
        /// The time since the input started.
        timestamp: Duration,
    },
    /// An invalid or incomplete System Exclusive message (`MIM_LONGERROR`): the bytes
    /// winmm recorded of it, which may be none.
    LongError {
        /// The bytes winmm recorded, valid for the call only.
        data: &'a [u8],
        /// The time since the input started.
        timestamp: Duration,
    },
    /// The port was closed (`MIM_CLOSE`, "sent ... when a MIDI input device is closed"). The
    /// handle is no longer valid after this message. Nothing is delivered after it. Closing or
    /// dropping the input then makes no call on the handle, which may be reused, and leaks the
    /// input's state (the buffers and the handler) for the life of the process, because the
    /// driver may still hold them. Not sent for the close that [`Input::close`] or a drop makes.
    Closed,
}

/// The event of a `MIM_DATA` word `packed` at `timestamp`: its message, or [`Event::Error`]
/// when the word is not one.
pub(crate) fn data_event(packed: u32, timestamp: Duration) -> Event<'static> {
    match unpack(packed) {
        Some(Message::ChannelVoice(channel, message)) => Event::ChannelVoice {
            channel,
            message,
            timestamp,
        },
        Some(Message::System(message)) => Event::System { message, timestamp },
        Some(Message::SysEx(_)) | None => error_event(packed, timestamp),
    }
}

/// The event of a `MIM_ERROR` word `packed` at `timestamp`.
pub(crate) fn error_event(packed: u32, timestamp: Duration) -> Event<'static> {
    Event::Error {
        message: packed,
        timestamp,
    }
}

/// The event of a `MIM_LONGDATA` buffer, or of a `MIM_LONGERROR` one when `error`.
pub(crate) fn long_event(data: &[u8], error: bool, timestamp: Duration) -> Event<'_> {
    if error {
        Event::LongError { data, timestamp }
    } else {
        Event::Long { data, timestamp }
    }
}

/// Whether a buffer with `recorded` bytes is an event: a `MIM_LONGERROR` one always
/// is, a `MIM_LONGDATA` one when it holds bytes.
pub(crate) fn is_long_event(error: bool, recorded: usize) -> bool {
    error || recorded > 0
}

#[cfg(windows)]
pub use call::{Input, InputPort};

#[cfg(windows)]
mod call {

    use std::cell::{Cell, UnsafeCell};
    use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use tutti_rt_lock::Mutex;
    use tutti_rt_metrics::SharedCounter;
    use tutti_rt_panic::Fuse;
    use tutti_units::Losses;

    use windows_sys::Win32::Media::Audio::{
        CALLBACK_FUNCTION, HMIDIIN, MIDIHDR, midiInAddBuffer, midiInClose, midiInOpen,
        midiInPrepareHeader, midiInReset, midiInStart, midiInUnprepareHeader,
    };
    use windows_sys::Win32::Media::{
        MM_MIM_CLOSE, MM_MIM_DATA, MM_MIM_ERROR, MM_MIM_LONGDATA, MM_MIM_LONGERROR,
        MMSYSERR_INVALHANDLE,
    };

    use super::{Event, data_event, error_event, is_long_event, long_event};
    use crate::clock::Timestamps;
    use crate::error::{Error, Operation, check, last_os_error_of};
    use crate::lifetime::{
        AfterClose, CallbacksPoll, MimClosePoll, Owner, Registry, Slot, WaitForWorker, WorkerPoll,
    };
    use crate::ports::{Caps, Direction, Port, input_caps, interface, sealed::Sealed};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::sync::Arc;
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::Media::Audio::{midiInGetNumDevs, midiInMessage};
    use windows_sys::Win32::System::Threading::{
        CreateEventW, INFINITE, SetEvent, WaitForSingleObject,
    };

    /// A listed input port.
    pub type InputPort = Port<Input>;

    impl Direction for Input {}

    impl Sealed for Input {
        const OPEN: Operation = Operation::MidiInOpen;

        fn count() -> u32 {
            // SAFETY: takes no arguments and touches no memory of ours.
            unsafe { midiInGetNumDevs() }
        }

        fn caps(index: u32) -> Result<Caps, Error> {
            input_caps(index)
        }

        fn interface(index: u32) -> Option<String> {
            interface(|message, dw1, dw2| {
                // SAFETY: the position stands for the device id in these two
                // driver messages, which winmm answers itself (a handle is
                // refused). `dw1` and `dw2` are the pointer and the byte count
                // that `interface` builds for `message`: a live `u32`, or a live
                // buffer of that many bytes, for the call.
                unsafe {
                    midiInMessage(
                        std::ptr::without_provenance_mut(index as usize),
                        message,
                        dw1,
                        dw2,
                    )
                }
            })
        }
    }

    /// How many SysEx buffers an input keeps with winmm, and how long each is:
    /// a message longer than one buffer arrives as consecutive [`Event::Long`]s.
    const BUFFERS: usize = 4;
    const BUFFER_BYTES: usize = 4096;

    /// How often [`Input::close`] looks while it waits, each wait bounded by
    /// the close's timeout.
    const CLOSE_POLL: Duration = Duration::from_millis(1);

    thread_local! {
        /// The input whose callback this thread is inside (0 when none): a close of
        /// that input from here would wait for itself.
        static INSIDE_CALLBACK_OF: Cell<usize> = const { Cell::new(0) };
    }

    /// Marks the thread as inside the callback of the input `id` until dropped.
    struct InsideCallback;

    impl InsideCallback {
        fn enter(id: usize) -> Self {
            INSIDE_CALLBACK_OF.with(|inside| inside.set(id));
            Self
        }
    }

    impl Drop for InsideCallback {
        fn drop(&mut self) {
            INSIDE_CALLBACK_OF.with(|inside| inside.set(0));
        }
    }

    /// The handler, and the widening of the timestamps winmm gives it: both are used
    /// under the one lock, one callback at a time.
    struct HandlerState {
        handler: Box<dyn FnMut(Event<'_>) + Send>,
        timestamps: Timestamps,
    }

    /// One SysEx buffer. winmm holds the header's address while it is prepared and
    /// writes the header and the bytes while the buffer is queued, so both are
    /// behind `UnsafeCell`s and the buffer sits in the `Shared` allocation, which
    /// never moves.
    struct Buffer {
        header: UnsafeCell<MIDIHDR>,
        data: UnsafeCell<[u8; BUFFER_BYTES]>,
        /// Set by the callback when winmm has returned the buffer; cleared by the
        /// worker when it hands the buffer back.
        done: AtomicBool,
    }

    // SAFETY: `header` and `data` are written by winmm only while the buffer is
    // queued with it, and read by this crate only in the callback that winmm makes
    // when it returns the buffer, before the worker queues it again; the queued and
    // returned states alternate, so no read overlaps a write. `done` is atomic.
    unsafe impl Sync for Buffer {}
    // SAFETY: the one pointer a buffer holds (the header's `lpData`) points into the
    // buffer itself, and nothing is tied to the thread that made it.
    unsafe impl Send for Buffer {}

    impl Buffer {
        fn new() -> Self {
            Self {
                header: UnsafeCell::new(MIDIHDR::default()),
                data: UnsafeCell::new([0; BUFFER_BYTES]),
                done: AtomicBool::new(false),
            }
        }

        /// The header, pointing at this buffer's bytes. Every use goes through
        /// this one pointer.
        fn header(&self) -> *mut MIDIHDR {
            self.header.get()
        }
    }

    /// What the callback, the worker and the owner share.
    struct Shared {
        handler: Mutex<HandlerState>,
        /// Contains a panic of the handler: the first one ends the delivery, since the
        /// handler's captured state may be half-updated. The buffers are still given back.
        fuse: Fuse,
        /// The events the handler did not receive: the one whose handler panicked, and
        /// each after it. Each counts one [`lost`](Losses::lost).
        losses: SharedCounter<Losses>,
        buffers: [Buffer; BUFFERS],
        /// The open port, set once `midiInOpen` has returned; the worker queues
        /// buffers on it.
        handle: AtomicPtr<core::ffi::c_void>,
        /// Set when the worker can no longer give buffers back: the input then
        /// records until its buffers run out and no longer.
        dead: AtomicBool,
        /// Wakes the worker: a buffer is done, or the input is closing.
        worker: Waker,
    }

    /// The inputs that are open, by the id their callback is given.
    static REGISTRY: Registry<Shared> = Registry::new();

    /// An open MIDI input: winmm's `HMIDIIN`, from `midiInOpen`, receiving once
    /// [`start`](Self::start) has called `midiInStart`. [`close`](Self::close) stops it and
    /// waits for the driver's `MIM_CLOSE`; dropping it does the same without waiting.
    ///
    /// An `Input` exists only once its port is open, and the port is closed by
    /// `close` or `Drop` and nowhere else, so every path out of `open` after the
    /// port opened closes it exactly once.
    ///
    /// After the driver closes the port (`Event::Closed`) the close makes no call on
    /// the handle, which winmm may have reused, and leaks the input's state (the
    /// buffers and the handler) for the life of the process: the driver may still
    /// hold the headers. That costs one state per unplug of an open port.
    ///
    /// Closing or dropping an `Input` on the handler's own thread (inside the
    /// callback) cannot finish: the handler's own call is one of the callbacks the
    /// close waits for. [`close`](Self::close) returns [`Error::CloseInHandler`];
    /// a drop leaks the port, which stays open with its buffers allocated for the
    /// life of the process. Close it from another thread.
    ///
    /// The handler is dropped with the input's state, which can be on winmm's
    /// thread after the `Input` is gone, so it must be fit to run there.
    #[must_use = "dropping an input closes the port"]
    pub struct Input {
        /// Taken by `close` or `Drop`.
        owner: Option<Owner<'static, Shared>>,
        handle: HMIDIIN,
        worker: Option<JoinHandle<()>>,
        /// Whether `midiInStart` has succeeded.
        started: bool,
    }

    impl std::fmt::Debug for Input {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Input").finish_non_exhaustive()
        }
    }

    // SAFETY: the `HMIDIIN` is a token for a driver object; winmm takes it from any
    // thread, and `Input` uses it only in `Drop`, once. The rest of `Input` is
    // `Send` (an `Arc` of `Sync` state and the worker's join handle).
    unsafe impl Send for Input {}

    fn header_size() -> u32 {
        size_of::<MIDIHDR>() as u32
    }

    impl Input {
        /// Opens `port` with `handler` and its buffers, without starting it: no message is
        /// received until [`start`](Self::start). `handler` runs on winmm's thread, for each
        /// message from then on. An input that is never started closes like any other.
        ///
        /// The handler is called from a thread winmm owns, one call at a time, and
        /// must return quickly and call no winmm function. Buffers are handed back
        /// to winmm by a worker thread the input starts and joins when it drops,
        /// never by the callback. A panic out of the handler is contained at the
        /// callback's `extern` boundary: it ends the delivery to the handler, and
        /// [`has_panicked`](Self::has_panicked) reports it.
        ///
        /// `handler` is dropped when the last reference to the input's state goes,
        /// which can be on winmm's thread after the `Input` has been dropped (a
        /// callback that was inside when the drop finished leaves last), so its
        /// destructor must be fit to run there.
        ///
        /// winmm answers the device interface query for a device id and refuses a
        /// handle, so the open cannot ask the open handle which device it is. It
        /// reads the port's position before `midiInOpen`, and opens only if the
        /// device there is the one listed, then reads it again once open and
        /// closes the port (with no reset) unless it still is. Only a shift
        /// between those two reads that puts the listed device back at the position
        /// goes unseen.
        ///
        /// # Errors
        ///
        /// [`Error::PortMoved`] when the device at the position is not the one
        /// listed (checked before and after the open); otherwise the failing call: `midiInOpen`
        /// (`MMSYSERR_ALLOCATED` when another
        /// application holds the port exclusively,
        /// `MMSYSERR_BADDEVICEID` when it is
        /// gone), a buffer's preparation, or the worker's or its wake event's creation.
        pub fn open(
            port: &InputPort,
            handler: impl FnMut(Event<'_>) + Send + 'static,
        ) -> Result<Self, Error> {
            port.verify()?;
            let (wake, wait) = wake_event()?;
            let shared = Shared {
                handler: Mutex::new(HandlerState {
                    handler: Box::new(handler),
                    timestamps: Timestamps::default(),
                }),
                fuse: Fuse::new(),
                losses: SharedCounter::new(),
                buffers: std::array::from_fn(|_| Buffer::new()),
                handle: AtomicPtr::new(std::ptr::null_mut()),
                dead: AtomicBool::new(false),
                worker: wake,
            };
            let owner = REGISTRY.open(shared);
            let id = owner.id();
            // The buffers point at their own bytes, so this is done where the state
            // now lives: `open` moved it into the registry's allocation, which never
            // moves again, and a pointer taken before the move would address the
            // moved-from copy.
            for buffer in &owner.slot().buffers {
                // SAFETY: winmm has not been given the id yet, so no callback reads
                // the header, and winmm gets the header only at `midiInPrepareHeader` below.
                unsafe {
                    (*buffer.header()).lpData = buffer.data.get().cast();
                    (*buffer.header()).dwBufferLength = BUFFER_BYTES as u32;
                }
            }
            let mut handle: HMIDIIN = std::ptr::null_mut();
            // SAFETY: `handle` is a live out-pointer. The callback has the
            // `MIDIINPROC` signature, and the instance value is an id, which names
            // no memory.
            let code = unsafe {
                midiInOpen(
                    &raw mut handle,
                    port.index(),
                    callback as *const () as usize,
                    id,
                    CALLBACK_FUNCTION,
                )
            };
            // A failed open leaves nothing registered: the owner's drop removes it.
            check(Operation::MidiInOpen, code)?;
            // Until confirmed the open is a registration and a port: a refusal
            // unregisters and only closes, as nothing was queued or started, so no
            // reset is sent.
            if let Err(e) = port.verify() {
                drop(owner);
                // SAFETY: `handle` is the input just opened, closed once.
                unsafe { midiInClose(handle) };
                return Err(e);
            }
            let shared = owner.slot();
            shared.handle.store(handle, Ordering::Release);
            // The port is open: from here `input` owns it, and a failure drops
            // `input`, which closes the port (once, in `Drop`).
            let mut input = Self {
                owner: Some(owner),
                handle,
                worker: None,
                started: false,
            };
            let worker = {
                let shared = Arc::clone(&shared);
                // The worker stops by the input's own wake and closing flag, and
                // `Drop` waits for it to end before it closes the port.
                std::thread::Builder::new()
                    .name("tutti-winmm-in".to_owned())
                    .spawn(move || add_buffers(&shared, wait))
                    .map_err(Error::Thread)?
            };
            input.worker = Some(worker);
            for buffer in &shared.buffers {
                // SAFETY: `header` is this buffer's header, whose `lpData` is its
                // bytes; both live in `Shared`, which this input and the registry
                // keep allocated, unmoved, until the port is closed.
                let code =
                    unsafe { midiInPrepareHeader(input.handle, buffer.header(), header_size()) };
                check(Operation::MidiInPrepareHeader, code)?;
                // SAFETY: the header was prepared just above.
                let code = unsafe { midiInAddBuffer(input.handle, buffer.header(), header_size()) };
                check(Operation::MidiInAddBuffer, code)?;
            }
            Ok(input)
        }

        /// Starts receiving (`midiInStart`). The time of each [`Event`] counts from this call,
        /// so a caller that places those times on its own clock reads that clock right before
        /// it. A call after one that succeeded does nothing.
        ///
        /// # Errors
        ///
        /// [`Error::PortClosed`] when the port is not yet started and the driver has closed it
        /// (`Event::Closed`), so that winmm may have reused its handle; otherwise
        /// `midiInStart`'s. A call on a started input is `Ok`, whether or not the port has
        /// been closed since.
        pub fn start(&mut self) -> Result<(), Error> {
            if self.started {
                return Ok(());
            }
            if self
                .owner
                .as_ref()
                .is_none_or(|owner| owner.slot().is_driver_closed())
            {
                return Err(Error::PortClosed);
            }
            // SAFETY: `handle` is the open input.
            let code = unsafe { midiInStart(self.handle) };
            check(Operation::MidiInStart, code)?;
            self.started = true;
            Ok(())
        }

        /// Whether the input still delivers: `false` once its worker could not
        /// give a buffer back to winmm, after which it goes quiet as its buffers
        /// fill.
        #[must_use]
        pub fn is_alive(&self) -> bool {
            self.owner
                .as_ref()
                .is_some_and(|owner| !owner.dead.load(Ordering::Acquire))
        }

        /// The events the handler did not receive: the one whose handler panicked and each
        /// after it, which count one [`lost`](Losses::lost) each.
        #[must_use]
        pub fn losses(&self) -> Losses {
            self.owner
                .as_ref()
                .map_or(Losses::ZERO, |owner| owner.losses.get())
        }

        /// Whether the handler panicked. The panic was contained, and the handler is
        /// not called again.
        #[must_use]
        pub fn has_panicked(&self) -> bool {
            self.owner
                .as_ref()
                .is_some_and(|owner| owner.fuse.is_blown())
        }
    }

    impl Input {
        /// Resets and closes the port, then waits for the driver's `MIM_CLOSE`: the
        /// driver saying it holds nothing of the input's buffers. Unlike a drop, it reports
        /// what went wrong, as [`File::sync_all`](std::fs::File::sync_all) does for a write that
        /// failed.
        ///
        /// The wait is bounded, because winmm documents no timeout and a driver that
        /// never answers must not hang the caller: it waits up to `timeout` for the
        /// callbacks already running to return, then, after `midiInClose`, up to `timeout`
        /// for `MIM_CLOSE`; the worker thread that gives buffers back gets up to `timeout`
        /// to end before either. A driver closes its port in milliseconds, so a few
        /// seconds is generous. A zero `timeout` looks at each wait once and never waits.
        /// A drop joins the worker without a limit.
        ///
        /// A close that does not end in `Ok` leaves the state allocated for the life
        /// of the process, because the OS may still reach it: the same leak a drop
        /// makes when it cannot finish. A close after the driver closed the port
        /// (`Event::Closed`) makes no call on the handle, which may be reused, leaks
        /// the state likewise, and is `Ok`: the driver has closed it.
        ///
        /// # Errors
        ///
        /// [`Error::CloseInHandler`] when called inside the handler (the input is
        /// then left to a drop, which leaks it); [`Error::HandlerBusy`] when a
        /// callback has not returned within the timeout (the port stays open);
        /// [`Error::WorkerBusy`] when the worker thread has not ended within the
        /// timeout (the port stays open);
        /// [`Error::Os`] with the code of the first of `midiInReset`,
        /// `midiInUnprepareHeader` and `midiInClose` that failed (the close
        /// is still tried), or
        /// `SetEvent`'s when the worker could not be woken (the port stays open);
        /// [`Error::CloseNotConfirmed`] when the driver sent no `MIM_CLOSE` within the
        /// timeout.
        pub fn close(mut self, timeout: Duration) -> Result<(), Error> {
            if self
                .owner
                .as_ref()
                .is_some_and(|owner| INSIDE_CALLBACK_OF.with(Cell::get) == owner.id())
            {
                return Err(Error::CloseInHandler);
            }
            self.close_with_timeout(timeout, Some(timeout))
        }

        /// Ends the input: marks it closing, stops the worker, waits up to `timeout`
        /// for the callbacks inside, resets and closes the port, and waits up to
        /// `timeout` for the driver's `MIM_CLOSE`. A zero `timeout` never waits: each
        /// wait is looked at once, and a state not freed by then is leaked. The worker
        /// is waited for up to `worker_timeout`, or without a limit for `None` (a
        /// drop, which has nowhere to report a worker that does not end).
        fn close_with_timeout(
            &mut self,
            timeout: Duration,
            worker_timeout: Option<Duration>,
        ) -> Result<(), Error> {
            let Some(owner) = self.owner.take() else {
                return Ok(());
            };
            let shared = owner.slot();
            // No callback that looks the id up from here on finds the input.
            let callback_wait = owner.begin_close(timeout);
            // `midiInClose` runs only after the worker has ended, because a closed
            // handle may be reused by another port and the worker queues buffers on
            // it. A wake that failed would leave that wait for ever, so the task is
            // detached, the worker is left running and, with the port still open,
            // nothing is freed.
            if let Err(error) = shared.worker.wake() {
                // Dropping the join handle detaches the worker.
                drop(self.worker.take());
                drop(callback_wait.leak());
                return Err(error);
            }
            if let Some(worker) = self.worker.take() {
                // The wake above is what ends the worker. With a limit, the worker
                // is looked at until it has ended or the limit passes; one that has
                // not ended may still queue buffers on the port, so the port stays
                // open, the worker is detached and nothing is freed.
                if let Some(limit) = worker_timeout {
                    let origin = Instant::now();
                    let mut wait = WaitForWorker::new(limit);
                    loop {
                        match wait.poll(origin.elapsed(), worker.is_finished()) {
                            WorkerPoll::Ended => break,
                            WorkerPoll::Pending(again) => {
                                wait = again;
                                std::thread::sleep(CLOSE_POLL);
                            }
                            WorkerPoll::TimedOut => {
                                drop(worker);
                                drop(callback_wait.leak());
                                return Err(Error::WorkerBusy);
                            }
                        }
                    }
                }
                // An `Err` means it panicked; either way it no longer touches the
                // handle.
                let _ = worker.join();
            }
            // Callbacks that found the input before it was marked finish. This is
            // the only place that reads the clock.
            let origin = Instant::now();
            let mut callback_wait = callback_wait;
            let closed = loop {
                match callback_wait.poll(origin.elapsed()) {
                    CallbacksPoll::Ready(closed) => break closed,
                    CallbacksPoll::Pending(again) => {
                        callback_wait = again;
                        std::thread::sleep(CLOSE_POLL);
                    }
                    CallbacksPoll::TimedOut(leaked) => {
                        // A callback has not left: it may be in the handler, or
                        // winmm may call it again. The port is left open and the
                        // allocation kept.
                        drop(leaked);
                        return Err(Error::HandlerBusy);
                    }
                }
            };
            // The driver's own close (`Event::Closed`) is its confirmation: the
            // handle is invalid and `reset_and_close` skips the calls.
            let driver_closed = closed.is_driver_closed();
            let mut failed = None;
            // A close winmm did not complete may leave it holding the buffers: the
            // `Leaked` keeps the allocation for ever.
            let mim_close_wait =
                match closed.reset_and_close(|slot| self.reset_and_close(slot, &mut failed)) {
                    AfterClose::Closed(mim_close_wait) => mim_close_wait,
                    AfterClose::Leaked(leaked) => {
                        drop(leaked);
                        return match failed {
                            Some(error) => Err(error),
                            None if driver_closed => Ok(()),
                            None => Err(Error::CloseNotConfirmed),
                        };
                    }
                };
            let origin = Instant::now();
            let mut mim_close_wait = mim_close_wait;
            loop {
                match mim_close_wait.poll(origin.elapsed()) {
                    MimClosePoll::Received => return failed.map_or(Ok(()), Err),
                    MimClosePoll::Pending(again) => {
                        mim_close_wait = again;
                        std::thread::sleep(CLOSE_POLL);
                    }
                    MimClosePoll::TimedOut(leaked) => {
                        // The port is closed but the driver has not said it holds
                        // nothing of the buffers: the allocation is kept.
                        drop(leaked);
                        return Err(failed.unwrap_or(Error::CloseNotConfirmed));
                    }
                }
            }
        }
    }

    impl Drop for Input {
        /// Stops the worker and callbacks, returns the buffers and closes the
        /// port, without waiting: the callbacks and the driver's `MIM_CLOSE` are
        /// looked at once, and the state is leaked if a callback is still inside or
        /// the driver has not yet confirmed.
        fn drop(&mut self) {
            // The error of a drop has nowhere to go: the leak is its answer.
            let _ = self.close_with_timeout(Duration::ZERO, None);
        }
    }

    impl Input {
        /// Resets and closes the port, once no callback is inside. The first failure
        /// of `midiInReset`, `midiInUnprepareHeader` or `midiInClose` is left in
        /// `failed`; `true` when winmm holds nothing of the buffers.
        fn reset_and_close(&self, closed: &Slot<Shared>, failed: &mut Option<Error>) -> bool {
            // `NoCallbacks::reset_and_close` skips this closure after a driver `MIM_CLOSE`: the
            // handle is then invalid (Microsoft's `MIM_CLOSE` page) and the state is
            // leaked.
            // SAFETY: `handle` is the open input. A reset stops recording and
            // returns every queued buffer to its owner.
            let code = unsafe { midiInReset(self.handle) };
            record_failure(failed, Operation::MidiInReset, code);
            for buffer in &closed.buffers {
                // SAFETY: the header was prepared by `open`; a header that was
                // never prepared is accepted, and one still queued is refused.
                let code =
                    unsafe { midiInUnprepareHeader(self.handle, buffer.header(), header_size()) };
                record_failure(failed, Operation::MidiInUnprepareHeader, code);
            }
            // SAFETY: `handle` is the open input, closed once.
            let code = unsafe { midiInClose(self.handle) };
            // A close that succeeded means winmm queues nothing of ours; one that
            // found the port already gone (the device was removed) means the same.
            // Any other result may leave winmm holding the buffers.
            match check(Operation::MidiInClose, code) {
                Ok(()) => true,
                Err(_) if code == MMSYSERR_INVALHANDLE => true,
                Err(error) => {
                    failed.get_or_insert(error);
                    false
                }
            }
        }
    }

    /// Keeps the first failure of the close in `failed`. A port already gone
    /// (`MMSYSERR_INVALHANDLE`, the device was removed) is not one.
    fn record_failure(failed: &mut Option<Error>, operation: Operation, code: u32) {
        if code == MMSYSERR_INVALHANDLE {
            return;
        }
        if let Err(error) = check(operation, code) {
            failed.get_or_insert(error);
        }
    }

    /// Gives each done buffer back to winmm until the input closes.
    fn add_buffers(shared: &Slot<Shared>, mut wait: Waiter) {
        loop {
            if wait.wait().is_err() {
                shared.dead.store(true, Ordering::Release);
                return;
            }
            if shared.is_closing() {
                return;
            }
            for buffer in &shared.buffers {
                // Checked before each queueing: a handle the driver closed may be
                // another input's. No lock is taken, so a close in the driver's
                // thread is never waited on.
                if shared.is_driver_closed() {
                    return;
                }
                if buffer.done.swap(false, Ordering::AcqRel) {
                    let handle = shared.handle.load(Ordering::Acquire);
                    // SAFETY: the header is prepared and has been returned to us
                    // by the callback that set `done`; `handle` is the open port,
                    // which is not closed until this thread has ended.
                    let code = unsafe { midiInAddBuffer(handle, buffer.header(), header_size()) };
                    if code != 0 {
                        shared.dead.store(true, Ordering::Release);
                    }
                }
            }
        }
    }

    /// Hands a buffer back to the worker when dropped, whichever way `dispatch`
    /// leaves.
    struct MarkDone<'a> {
        shared: &'a Slot<Shared>,
        buffer: &'a Buffer,
    }

    impl Drop for MarkDone<'_> {
        fn drop(&mut self) {
            if !self.shared.is_closing() {
                self.buffer.done.store(true, Ordering::Release);
                let _ = self.shared.worker.wake();
            }
        }
    }

    /// winmm's `MIDIINPROC`: runs on the driver's thread. `instance` is the id
    /// `Input::open` passed; `param1` and `param2` are the message's.
    extern "system" fn callback(
        _handle: HMIDIIN,
        message: u32,
        instance: usize,
        param1: usize,
        param2: usize,
    ) {
        let Some(inside) = REGISTRY.enter(instance) else {
            // The driver's `MIM_CLOSE` for a close that has begun: it holds nothing
            // of the input from here.
            if message == MM_MIM_CLOSE {
                REGISTRY.record_mim_close(instance);
            }
            return;
        };
        let _inside_callback = InsideCallback::enter(instance);
        let shared: &Slot<Shared> = &inside;
        // The OS documents the handle as invalid from `MIM_CLOSE` on; recorded
        // before the closing early-out so a close in that window is not lost.
        if message == MM_MIM_CLOSE {
            shared.set_driver_closed();
        }
        if shared.is_closing() {
            return;
        }
        dispatch(shared, message, param1, param2);
    }

    /// Hands the handler `event(timestamp)`, `timestamp` being the time since the input started
    /// of the timestamp `millis`.
    fn deliver<'a>(shared: &Slot<Shared>, millis: u32, event: &dyn Fn(Duration) -> Event<'a>) {
        let mut state = shared.handler.lock();
        let timestamp = state.timestamps.since_start(millis);
        // A panic of the handler is read off the fuse (`Input::has_panicked`); the buffer
        // still goes back to the worker. The event a blown fuse does not hand over is
        // counted (`Input::losses`).
        if !shared
            .fuse
            .run(|| (state.handler)(event(timestamp)))
            .is_ran()
        {
            shared.losses.add(Losses::lost(1));
        }
    }

    fn dispatch(shared: &Slot<Shared>, message: u32, param1: usize, param2: usize) {
        match message {
            MM_MIM_DATA => {
                deliver(shared, param2 as u32, &|timestamp| {
                    data_event(param1 as u32, timestamp)
                });
            }
            MM_MIM_ERROR => {
                deliver(shared, param2 as u32, &|timestamp| {
                    error_event(param1 as u32, timestamp)
                });
            }
            // A bad SysEx message (`MIM_LONGERROR`) comes back with its buffer too:
            // it is delivered as an error, and the buffer is given back like any.
            MM_MIM_LONGDATA | MM_MIM_LONGERROR => {
                // The header winmm names is matched against this input's own and
                // never dereferenced as given.
                let Some(buffer) = shared
                    .buffers
                    .iter()
                    .find(|b| b.header() as usize == param1)
                else {
                    return;
                };
                let _mark_done = MarkDone { shared, buffer };
                // SAFETY: winmm has returned the buffer (this is the message that
                // says so) and the worker has not queued it again, so nothing
                // writes the header; it is packed, so the field is read unaligned.
                let recorded =
                    unsafe { (&raw const (*buffer.header()).dwBytesRecorded).read_unaligned() };
                let recorded = (recorded as usize).min(BUFFER_BYTES);
                // SAFETY: as above, for the bytes: `recorded` of them are
                // initialised and nothing writes them until the buffer is
                // queued again, after this call.
                let bytes =
                    unsafe { std::slice::from_raw_parts(buffer.data.get().cast::<u8>(), recorded) };
                let error = message == MM_MIM_LONGERROR;
                if is_long_event(error, recorded) {
                    deliver(shared, param2 as u32, &|timestamp| {
                        long_event(bytes, error, timestamp)
                    });
                }
            }
            MM_MIM_CLOSE => {
                let mut state = shared.handler.lock();
                let _ = shared.fuse.run(|| (state.handler)(Event::Closed));
            }
            _ => {}
        }
    }

    // The wake signal between winmm's callback thread and the worker: a Win32
    // event the callback sets (`SetEvent` is one of the few calls a `MIDIINPROC`
    // may make) and the worker waits on.

    /// The waking half: any thread, through any clone, ends the [`Waiter`]'s
    /// current or next wait.
    #[derive(Clone, Debug)]
    struct Waker {
        event: Arc<OwnedHandle>,
    }

    /// The waiting half. There is one, and its wait takes `&mut self`.
    #[derive(Debug)]
    struct Waiter {
        event: Arc<OwnedHandle>,
    }

    /// A [`Waker`] and the one [`Waiter`] it ends, with nothing signalled.
    ///
    /// # Errors
    ///
    /// `CreateEventW`'s, with `GetLastError`'s error.
    fn wake_event() -> Result<(Waker, Waiter), Error> {
        // SAFETY: null security attributes and name; an auto-reset event that
        // starts unsignalled.
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if event.is_null() {
            return Err(last_os_error_of(Operation::CreateEvent));
        }
        // SAFETY: `event` is an open handle that nothing else owns or closes; the
        // `OwnedHandle` closes it once, when the last half is gone.
        let event = Arc::new(unsafe { OwnedHandle::from_raw_handle(event) });
        Ok((
            Waker {
                event: Arc::clone(&event),
            },
            Waiter { event },
        ))
    }

    impl Waker {
        /// Ends the [`Waiter`]'s current or next wait. A wake made while nobody
        /// waits ends the next wait at once.
        ///
        /// # Errors
        ///
        /// `SetEvent`'s, with `GetLastError`'s error.
        fn wake(&self) -> Result<(), Error> {
            // SAFETY: `event` is the open event.
            if unsafe { SetEvent(self.event.as_raw_handle()) } == 0 {
                return Err(last_os_error_of(Operation::SetEvent));
            }
            Ok(())
        }
    }

    impl Waiter {
        /// Returns when a [`Waker`] has woken it, consuming the wake. A wake made
        /// while nobody waits ends this wait at once.
        ///
        /// # Errors
        ///
        /// `WaitForSingleObject`'s, with `GetLastError`'s error.
        fn wait(&mut self) -> Result<(), Error> {
            // SAFETY: `event` is the open event, kept open by `self.event` for the
            // call.
            let result = unsafe { WaitForSingleObject(self.event.as_raw_handle(), INFINITE) };
            if result == WAIT_OBJECT_0 {
                Ok(())
            } else {
                Err(last_os_error_of(Operation::WaitForSingleObject))
            }
        }
    }

    #[cfg(test)]
    mod wake_tests {
        use super::wake_event;

        #[test]
        fn a_wake_made_before_the_wait_ends_it_at_once() {
            let (wake, mut wait) = wake_event().unwrap();
            wake.wake().unwrap();
            wait.wait().unwrap();
        }

        #[test]
        fn a_wake_from_a_clone_on_another_thread_ends_a_wait() {
            let (wake, mut wait) = wake_event().unwrap();
            let waker = wake.clone();
            let thread = std::thread::spawn(move || {
                waker.wake().unwrap();
            });
            wait.wait().unwrap();
            thread.join().unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;
    use tutti_midi1::Message;

    use tutti_midi1::data_format::parse_exact;

    use super::{Event, data_event, error_event, is_long_event, long_event, unpack};
    use crate::output::{pack_channel_voice, pack_system};

    /// The short message of MIDI 1.0 `bytes`, which the tests state as the wire gives them.
    fn short(bytes: &[u8]) -> Message {
        match parse_exact(bytes).expect("a whole MIDI 1.0 message") {
            Message::SysEx(_) => panic!("a short message"),
            message => message,
        }
    }

    /// The packed word of `short`, by the method that sends its kind.
    fn pack(short: &Message) -> u32 {
        match short {
            Message::ChannelVoice(channel, message) => pack_channel_voice(*channel, message),
            Message::System(message) => pack_system(message),
            Message::SysEx(_) => panic!("a short message"),
        }
    }

    /// `0x90 0x3C 0x64` is a Note On; winmm packs it low byte first.
    #[test]
    fn a_note_on_packs_to_status_low() {
        let note_on = short(&[0x90, 0x3C, 0x64]);
        assert_eq!(pack(&note_on), 0x0064_3C90);
        assert_eq!(unpack(0x0064_3C90), Some(note_on));
    }

    /// A Program Change has one data byte: the packed `DWORD`'s last byte is zero,
    /// and a nonzero padding byte in the `DWORD` is ignored.
    #[test]
    fn a_program_change_has_one_data_byte() {
        let change = short(&[0xC3, 0x0A]);
        assert_eq!(pack(&change), 0x0000_0AC3);
        assert_eq!(unpack(0x7F00_0AC3), Some(change));
    }

    /// System Real Time is the status byte alone.
    #[test]
    fn a_timing_clock_is_a_one_byte_system_message() {
        let clock = short(&[0xF8]);
        assert_eq!(pack(&clock), 0xF8);
        assert_eq!(unpack(0xF8), Some(clock));
    }

    /// A Song Position Pointer is two data bytes, least significant first.
    #[test]
    fn a_song_position_has_two_data_bytes() {
        let position = short(&[0xF2, 0x01, 0x02]);
        assert_eq!(pack(&position), 0x0002_01F2);
        assert_eq!(unpack(0x0002_01F2), Some(position));
    }

    #[test]
    fn a_data_byte_with_no_status_is_not_a_message() {
        assert_eq!(unpack(0x0000_0040), None);
    }

    /// A System Exclusive status is sent as a buffer, so it is not a short message.
    #[test]
    fn a_sysex_status_is_not_a_short_message() {
        assert_eq!(unpack(0x0000_00F0), None);
    }

    /// The packed word holds a message's own bytes only: the unused bytes are zero.
    #[test]
    fn bytes_a_message_does_not_use_pack_as_zero() {
        assert_eq!(pack(&short(&[0xC3, 0x0A, 0x7F])), 0x0000_0AC3);
        assert_eq!(pack(&short(&[0xF8, 0xFF, 0xFF])), 0xF8);
    }

    const AT: Duration = Duration::from_millis(7);

    /// A `MIM_DATA` word that is a message is that message's event.
    #[test]
    fn a_valid_data_word_is_its_message() {
        let Event::ChannelVoice { timestamp, .. } = data_event(0x0064_3C90, AT) else {
            panic!("a Note On is a channel voice event");
        };
        assert_eq!(timestamp, AT);
        assert!(matches!(
            data_event(0x0000_00F8, AT),
            Event::System { timestamp: AT, .. }
        ));
    }

    /// A `MIM_DATA` word that is not a message (a stray data byte, a SysEx status)
    /// is an `Error` carrying the word as it came.
    #[test]
    fn an_unparsable_data_word_is_an_error_with_the_word() {
        for word in [0x0000_0040_u32, 0x0000_00F0, 0x7F7F_7F7F, 0] {
            assert_eq!(
                data_event(word, AT),
                Event::Error {
                    message: word,
                    timestamp: AT
                },
                "{word:#010x}"
            );
        }
    }

    /// A `MIM_ERROR` word is an `Error` even when its bytes would parse.
    #[test]
    fn a_mim_error_word_is_an_error_even_if_it_parses() {
        assert_eq!(
            error_event(0x0064_3C90, AT),
            Event::Error {
                message: 0x0064_3C90,
                timestamp: AT
            }
        );
    }

    /// A `MIM_LONGERROR` buffer is delivered with its bytes, none included; a
    /// `MIM_LONGDATA` buffer with no bytes is not an event.
    #[test]
    fn a_long_error_is_always_an_event_and_empty_long_data_never() {
        assert!(is_long_event(true, 0));
        assert!(is_long_event(true, 5));
        assert!(is_long_event(false, 5));
        assert!(!is_long_event(false, 0));
        assert_eq!(
            long_event(&[0xF0, 0x01], true, AT),
            Event::LongError {
                data: &[0xF0, 0x01],
                timestamp: AT
            }
        );
        assert_eq!(
            long_event(&[0xF0, 0x01], false, AT),
            Event::Long {
                data: &[0xF0, 0x01],
                timestamp: AT
            }
        );
    }
}
