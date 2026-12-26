//! The queue a timestamping port reads its timestamps from, and the clock that says what time
//! it is now.

use std::time::Duration;

use crate::client::Client;
use crate::error::{Error, Operation, address_byte, check};
use crate::ports::PortId;
use crate::record::Record;
use crate::sys;

/// A sequencer queue: a clock that counts from when it started.
///
/// It stamps what a port receives ([`Client::set_port_timestamping`]) and times what you send
/// later ([`Client::send_to_subscribers_at`]). It closes with its client, or earlier with
/// [`Client::free_queue`].
#[derive(Debug)]
pub struct Queue {
    pub(crate) queue: u8,
    status: Record<sys::snd_seq_queue_status_t>,
}

impl Queue {
    /// Returns the time since the queue started.
    ///
    /// `client` may be any open client: the sequencer finds the queue by its number.
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_get_queue_status`'s code (`-EINVAL` when no queue has its number), or
    /// [`Error::NoRealTime`] when the sequencer gives no
    /// time.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use std::time::Duration;
    /// use tutti_alsa::{Client, MidiVersion};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// let mut queue = client.start_queue()?;
    /// // Half a second from now, on the queue's clock.
    /// let at = queue.now(&client)? + Duration::from_millis(500);
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn now(&mut self, client: &Client) -> Result<Duration, Error> {
        // SAFETY: `client.as_ptr()` is open and `status` is a live record.
        let rc = unsafe {
            sys::snd_seq_get_queue_status(
                client.as_ptr(),
                i32::from(self.queue),
                self.status.as_ptr(),
            )
        };
        check(rc, Operation::GetQueueStatus)?;
        // SAFETY: `status` was just filled; the pointer is into it and read at
        // once, before the record is used again.
        let time =
            unsafe { sys::snd_seq_queue_status_get_real_time(self.status.as_ptr()).as_ref() }
                .ok_or(Error::NoRealTime)?;
        Ok(Duration::new(u64::from(time.tv_sec), time.tv_nsec))
    }

    /// Returns how many events are waiting on the queue for their time.
    ///
    /// `client` may be any open client, as for [`now`](Self::now).
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_get_queue_status`'s code.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, MidiVersion};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// let mut queue = client.start_queue()?;
    /// // Nothing has been scheduled yet.
    /// assert_eq!(queue.events(&client)?, 0);
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn events(&mut self, client: &Client) -> Result<usize, Error> {
        // SAFETY: `client.as_ptr()` is open and `status` is a live record.
        let rc = unsafe {
            sys::snd_seq_get_queue_status(
                client.as_ptr(),
                i32::from(self.queue),
                self.status.as_ptr(),
            )
        };
        check(rc, Operation::GetQueueStatus)?;
        // SAFETY: `status` was just filled and is live.
        let events = unsafe { sys::snd_seq_queue_status_get_events(self.status.as_ptr()) };
        Ok(usize::try_from(events).unwrap_or(0))
    }
}

impl Client {
    /// Creates and starts a queue of this client's own, counting from zero now.
    ///
    /// Use it to send later with
    /// [`send_to_subscribers_at`](Self::send_to_subscribers_at), which has an example. To stamp what a
    /// port receives, use [`set_port_timestamping`](Self::set_port_timestamping) instead.
    ///
    /// # Errors
    ///
    /// Returns the code of the call that failed. A queue already allocated is freed.
    pub fn start_queue(&self) -> Result<Queue, Error> {
        // SAFETY: `self.as_ptr()` is open.
        let rc = unsafe { sys::snd_seq_alloc_queue(self.as_ptr()) };
        let id = check(rc, Operation::AllocQueue)?;
        let started = address_byte("queue", id).and_then(|queue| self.start_allocated(queue));
        if started.is_err() {
            // The queue is the sequencer's (the kernel frees it at close at the latest);
            // freeing it now keeps one failed call from taking a slot of the 32.
            // SAFETY: `self.as_ptr()` is open; `id` is the queue just allocated.
            let _ = unsafe { sys::snd_seq_free_queue(self.as_ptr(), id) };
        }
        started
    }

    /// Starts the allocated queue `queue` and wraps it.
    fn start_allocated(&self, queue: u8) -> Result<Queue, Error> {
        // SAFETY: `self.as_ptr()` is open; the call takes a NULL event, and then builds a
        // direct one of its own (`snd_seq_control_queue`, alsa-lib).
        let rc = unsafe {
            sys::snd_seq_control_queue(
                self.as_ptr(),
                i32::from(queue),
                i32::from(sys::SND_SEQ_EVENT_START),
                0,
                std::ptr::null_mut(),
            )
        };
        check(rc, Operation::ControlQueue)?;
        // The control event is buffered, not sent, until the buffer is drained.
        // SAFETY: `self.as_ptr()` is open.
        let rc = unsafe { sys::snd_seq_drain_output(self.as_ptr()) };
        check(rc, Operation::DrainOutput)?;
        Ok(Queue {
            queue,
            status: Record::new()?,
        })
    }

    /// Makes `port` stamp each event it receives with the time of a new queue.
    ///
    /// The kernel stamps an event when it delivers it. The returned [`Queue`] reads the same clock.
    ///
    /// # Errors
    ///
    /// Returns the code of the call that failed. A queue already started is freed.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, MidiVersion, PortCaps, PortType};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// let port = client.open_port(
    ///     "in",
    ///     PortCaps::WRITE | PortCaps::SUBS_WRITE,
    ///     PortType::MIDI_UMP,
    /// )?;
    /// // From now on, `Event::Ump`'s `timestamp` is `Some`.
    /// let _clock = client.set_port_timestamping(port)?;
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn set_port_timestamping(&self, port: PortId) -> Result<Queue, Error> {
        let clock = self.start_queue()?;
        let queue = clock.queue;
        let edited = self.edit_port(port, |info| {
            // SAFETY: `info` is a live record, filled from this client's port.
            unsafe {
                sys::snd_seq_port_info_set_timestamping(info, 1);
                sys::snd_seq_port_info_set_timestamp_real(info, 1);
                sys::snd_seq_port_info_set_timestamp_queue(info, i32::from(queue));
            }
        });
        match edited {
            Ok(()) => Ok(clock),
            Err(error) => {
                // The port still names no queue; the one made for it goes.
                // The edit's failure is the one reported; a failure to free it adds
                // nothing a caller can act on.
                let _ = self.free_queue(clock);
                Err(error)
            }
        }
    }

    /// Deletes a queue of this client's, freeing its slot.
    ///
    /// The sequencer has 32 queues in all.
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_free_queue`'s code, such as `-EPERM` for a queue another client owns. The
    /// queue is consumed either way.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, MidiVersion};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// let queue = client.start_queue()?;
    /// client.free_queue(queue)?;
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn free_queue(&self, queue: Queue) -> Result<(), Error> {
        // SAFETY: `self.as_ptr()` is open; the queue is a plain integer the sequencer
        // validates.
        let rc = unsafe { sys::snd_seq_free_queue(self.as_ptr(), i32::from(queue.queue)) };
        check(rc, Operation::FreeQueue).map(drop)
    }
}
