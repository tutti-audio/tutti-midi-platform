//! Sending UMP packets to a port's subscribers, now or at a queue's time.

use std::ptr::NonNull;
use std::time::Duration;

use crate::client::Client;
use crate::clock::Queue;
use crate::error::{Error, Operation, check};
use crate::ports::PortId;
use crate::sys;
use tutti_ump::Ump;

/// A `snd_seq_client_pool_t`.
pub(crate) struct ClientPool(NonNull<sys::snd_seq_client_pool_t>);

impl ClientPool {
    pub(crate) fn new() -> Result<Self, Error> {
        let mut ptr: *mut sys::snd_seq_client_pool_t = std::ptr::null_mut();
        // SAFETY: `ptr` is a valid out-pointer.
        let rc = unsafe { sys::snd_seq_client_pool_malloc(&mut ptr) };
        check(rc, Operation::ClientPoolMalloc)?;
        NonNull::new(ptr)
            .map(Self)
            .ok_or(crate::Error::NullPointer {
                operation: Operation::ClientPoolMalloc,
            })
    }

    pub(crate) fn as_ptr(&self) -> *mut sys::snd_seq_client_pool_t {
        self.0.as_ptr()
    }
}

impl Drop for ClientPool {
    fn drop(&mut self) {
        // SAFETY: allocated by `new` and freed here, once.
        unsafe { sys::snd_seq_client_pool_free(self.0.as_ptr()) };
    }
}

impl Client {
    /// Sends one UMP message to everything subscribed to `port` (see
    /// [`connect_to`](Self::connect_to)), immediately, bypassing any queue.
    ///
    /// # Errors
    ///
    /// `snd_seq_ump_event_output_direct`'s code; `-EAGAIN` when the
    /// destination has no room.
    pub fn send_to_subscribers(&self, port: PortId, ump: &Ump) -> Result<(), Error> {
        self.send_ump_event(port, ump, None)
    }

    /// Sends one UMP message to everything subscribed to `port`, held by
    /// `queue` until the queue's real time reaches `at` (a time since the
    /// queue started: [`Queue::now`]); an `at` already past is delivered
    /// at once. The queue must be one this client uses, as the one it made with
    /// [`start_queue`](Self::start_queue) is: a send on a queue the client does not use
    /// is refused with `-EINVAL` (kernel `snd_seq_client_enqueue_event`).
    ///
    /// # Errors
    ///
    /// `snd_seq_ump_event_output_direct`'s code; `-EAGAIN` when the
    /// destination has no room.
    pub fn send_to_subscribers_at(
        &self,
        port: PortId,
        ump: &Ump,
        queue: &Queue,
        at: Duration,
    ) -> Result<(), Error> {
        self.send_ump_event(port, ump, Some((queue.queue, at)))
    }

    /// The one send: direct, or scheduled on a queue of this client's.
    fn send_ump_event(
        &self,
        port: PortId,
        ump: &Ump,
        on: Option<(u8, Duration)>,
    ) -> Result<(), Error> {
        let operation = Operation::UmpEventOutputDirect;
        let mut ev = sys::snd_seq_ump_event_t {
            // For a UMP event the type field is unused (`snd_seq_ev_set_ump` sets 0, which is
            // `SND_SEQ_EVENT_SYSTEM`; `SND_SEQ_EVENT_NONE` is 255): the message type lives
            // in the first word's top nibble.
            type_: 0,
            flags: sys::SND_SEQ_EVENT_UMP,
            source: sys::snd_seq_addr_t {
                client: self.id.get(),
                port: port.get(),
            },
            // **Not** the destination's own address, even though it is known.
            //
            // The port is already subscribed (`connect_to`), and an explicit
            // `dest` on top of a subscription is rejected outright:
            // `snd_seq_ump_event_output_direct` returns an error, not a partial
            // send. `SUBSCRIBERS` means "everyone connected to my port", which
            // is exactly the set `connect_to` established.
            dest: sys::snd_seq_addr_t {
                client: sys::SND_SEQ_ADDRESS_SUBSCRIBERS,
                port: 0,
            },
            // Dispatch now rather than through a queue. Zero here is queue 0, a
            // real queue this client never created, which is the other half of
            // that same `-EINVAL`.
            queue: sys::SND_SEQ_QUEUE_DIRECT,
            ..Default::default()
        };
        if let Some((queue, at)) = on {
            ev.queue = queue;
            // Absolute (`SND_SEQ_TIME_MODE_ABS` is the clear bit), real time.
            ev.flags |= sys::SND_SEQ_TIME_STAMP_REAL;
            // A queue's real time counts seconds in a `c_uint`: saturate at
            // its end rather than wrap to the past.
            let secs = u32::try_from(at.as_secs()).unwrap_or(u32::MAX);
            ev.time[..4].copy_from_slice(&secs.to_ne_bytes());
            ev.time[4..].copy_from_slice(&at.subsec_nanos().to_ne_bytes());
        }
        // The message's own words, the rest of the event's fixed field zero.
        let words = ump.words();
        ev.ump[..words.len()].copy_from_slice(words);

        // SAFETY: `self.raw()` is open; `ev` is a fully initialised event of the
        // measured layout (the compile-time asserts in `sys`), which alsa-lib
        // reads and does not retain. `output_direct` hands it to the kernel
        // without buffering, and the kernel holds it until `ev.time` on the
        // queue named in `ev.queue`.
        let rc = unsafe { sys::snd_seq_ump_event_output_direct(self.raw(), &mut ev) };
        check(rc, operation).map(drop)
    }

    /// How many more events this client can hold in its own output pool: what
    /// a scheduled send needs a cell of, until the queue delivers it. A send
    /// that finds the pool full is refused.
    ///
    /// # Errors
    ///
    /// `snd_seq_get_client_pool`'s code.
    pub fn output_free(&self) -> Result<usize, Error> {
        let pool = ClientPool::new()?;
        // SAFETY: `self.raw()` is open and `pool` is a live record.
        let rc = unsafe { sys::snd_seq_get_client_pool(self.raw(), pool.as_ptr()) };
        check(rc, Operation::GetClientPool)?;
        // SAFETY: `pool` was just filled and is live.
        Ok(unsafe { sys::snd_seq_client_pool_get_output_free(pool.as_ptr()) })
    }
}
