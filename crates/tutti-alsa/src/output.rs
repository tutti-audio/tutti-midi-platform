//! Sending UMP packets to a port's subscribers, now or at a queue's time.

use std::time::Duration;

use crate::client::Client;
use crate::clock::Queue;
use crate::error::{Error, Operation, check};
use crate::ports::PortId;
use crate::record::Record;
use crate::sys;
use tutti_ump::Ump;

impl Client {
    /// Sends one message now to everything subscribed to `port`.
    ///
    /// Subscribe a destination with [`connect_to`](Self::connect_to), which has an example. To send
    /// later, use [`send_to_subscribers_at`](Self::send_to_subscribers_at).
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_ump_event_output_direct`'s code, which is `-EAGAIN` when the destination has
    /// no room.
    pub fn send_to_subscribers(&self, port: PortId, ump: &Ump) -> Result<(), Error> {
        self.send_ump_event(port, ump, None)
    }

    /// Sends one message to everything subscribed to `port` when `queue`'s clock reaches `at`.
    ///
    /// `at` is a time since the queue started ([`Queue::now`]). A time already past is delivered at
    /// once.
    ///
    /// The queue must be one this client uses, such as one from [`start_queue`](Self::start_queue). A
    /// send on any other is refused with `-EINVAL`.
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_ump_event_output_direct`'s code, which is `-EAGAIN` when the destination has
    /// no room.
    ///
    /// # Examples
    ///
    /// A note that lasts half a second, both ends scheduled at once:
    ///
    /// ```no_run
    /// use std::time::Duration;
    /// use tutti_alsa::{Client, PortId};
    /// use tutti_ump::Ump;
    ///
    /// fn beep(client: &Client, out: PortId) -> Result<(), tutti_alsa::Error> {
    ///     let mut queue = client.start_queue()?;
    ///     let now = queue.now(client)?;
    ///     let on = Ump::masked([0x4090_3C00, 0xFFFF_0000, 0, 0]);
    ///     let off = Ump::masked([0x4080_3C00, 0, 0, 0]);
    ///     client.send_to_subscribers_at(out, &on, &queue, now)?;
    ///     client.send_to_subscribers_at(out, &off, &queue, now + Duration::from_millis(500))
    /// }
    /// ```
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

        // SAFETY: `self.as_ptr()` is open; `ev` is a fully initialised event of the
        // measured layout (the compile-time asserts in `sys`), which alsa-lib
        // reads and does not retain. `output_direct` hands it to the kernel
        // without buffering, and the kernel holds it until `ev.time` on the
        // queue named in `ev.queue`.
        let rc = unsafe { sys::snd_seq_ump_event_output_direct(self.as_ptr(), &mut ev) };
        check(rc, operation).map(drop)
    }

    /// Returns how many more events this client's output pool can take.
    ///
    /// A scheduled send takes one place until the queue delivers it, and a send into a full pool is
    /// refused. Check before scheduling many.
    ///
    /// Each call allocates and frees the record it reads, so do not call it from a thread that must
    /// not allocate.
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_get_client_pool`'s code.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, MidiVersion};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// let room = client.output_free()?;
    /// println!("room for {room} scheduled events");
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn output_free(&self) -> Result<usize, Error> {
        let pool = Record::<sys::snd_seq_client_pool_t>::new()?;
        // SAFETY: `self.as_ptr()` is open and `pool` is a live record.
        let rc = unsafe { sys::snd_seq_get_client_pool(self.as_ptr(), pool.as_ptr()) };
        check(rc, Operation::GetClientPool)?;
        // SAFETY: `pool` was just filled and is live.
        Ok(unsafe { sys::snd_seq_client_pool_get_output_free(pool.as_ptr()) })
    }
}
