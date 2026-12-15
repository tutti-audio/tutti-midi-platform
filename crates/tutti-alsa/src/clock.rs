//! The queue a timestamping port reads its timestamps from, and the clock that says what time
//! it is now.

use std::ptr::NonNull;
use std::time::Duration;

use crate::client::Client;
use crate::error::{Error, Operation, address_byte, check};
use crate::ports::PortId;
use crate::sys;

/// A queue's real-time clock, read through a status record kept for the
/// purpose. Made by [`Client::set_port_timestamping`].
#[derive(Debug)]
pub struct Queue {
    pub(crate) queue: u8,
    status: QueueStatus,
}

impl Queue {
    /// The queue's real time now, as the time since it started. `client` is
    /// any open client: the sequencer looks the queue up by number and does not
    /// check who made it (`SNDRV_SEQ_IOCTL_GET_QUEUE_STATUS`, `-EINVAL` only when
    /// no queue has that number).
    ///
    /// # Errors
    ///
    /// `snd_seq_get_queue_status`'s code, or [`Error::NoRealTime`] when the
    /// sequencer will not say.
    pub fn now(&mut self, client: &Client) -> Result<Duration, Error> {
        // SAFETY: `client.raw()` is open and `status` is a live record.
        let rc = unsafe {
            sys::snd_seq_get_queue_status(client.raw(), i32::from(self.queue), self.status.as_ptr())
        };
        check(rc, Operation::GetQueueStatus)?;
        // SAFETY: `status` was just filled; the pointer is into it and read at
        // once, before the record is used again.
        let time =
            unsafe { sys::snd_seq_queue_status_get_real_time(self.status.as_ptr()).as_ref() }
                .ok_or(Error::NoRealTime)?;
        Ok(Duration::new(u64::from(time.tv_sec), time.tv_nsec))
    }
}

impl Client {
    /// Allocates and starts a queue of this client's own: a real-time clock
    /// that counts from zero now, read with [`Queue::now`] and used to
    /// schedule sends ([`send_to_subscribers_at`](Self::send_to_subscribers_at)).
    /// It closes with this client.
    ///
    /// # Errors
    ///
    /// The code of the call that failed.
    pub fn start_queue(&self) -> Result<Queue, Error> {
        // SAFETY: `self.raw()` is open.
        let rc = unsafe { sys::snd_seq_alloc_queue(self.raw()) };
        let queue = address_byte("queue", check(rc, Operation::AllocQueue)?)?;
        // SAFETY: `self.raw()` is open; a NULL event is the call's documented
        // "send directly".
        let rc = unsafe {
            sys::snd_seq_control_queue(
                self.raw(),
                i32::from(queue),
                i32::from(sys::SND_SEQ_EVENT_START),
                0,
                std::ptr::null_mut(),
            )
        };
        check(rc, Operation::ControlQueue)?;
        // The control event is buffered, not sent, until the buffer is drained.
        // SAFETY: `self.raw()` is open.
        let rc = unsafe { sys::snd_seq_drain_output(self.raw()) };
        check(rc, Operation::DrainOutput)?;
        Ok(Queue {
            queue,
            status: QueueStatus::new()?,
        })
    }

    /// Starts a queue of this client's own and makes `port` timestamp each event it
    /// receives with that queue's real time, at the moment the kernel delivers
    /// it. The returned clock reads that queue, and the queue closes with this
    /// client.
    ///
    /// # Errors
    ///
    /// The code of the call that failed.
    pub fn set_port_timestamping(&self, port: PortId) -> Result<Queue, Error> {
        let clock = self.start_queue()?;
        let queue = clock.queue;
        self.edit_port(port, |info| {
            // SAFETY: `info` is a live record, filled from this client's port.
            unsafe {
                sys::snd_seq_port_info_set_timestamping(info, 1);
                sys::snd_seq_port_info_set_timestamp_real(info, 1);
                sys::snd_seq_port_info_set_timestamp_queue(info, i32::from(queue));
            }
        })?;
        Ok(clock)
    }
}

/// A `snd_seq_queue_status_t`.
pub(crate) struct QueueStatus(NonNull<sys::snd_seq_queue_status_t>);

// SAFETY: the record is plain memory alsa-lib fills on a call; it is owned by
// this value alone and used through `&mut self` or `&self` of its one owner.
unsafe impl Send for QueueStatus {}

impl std::fmt::Debug for QueueStatus {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("QueueStatus").finish_non_exhaustive()
    }
}

impl QueueStatus {
    pub(crate) fn new() -> Result<Self, Error> {
        let mut ptr: *mut sys::snd_seq_queue_status_t = std::ptr::null_mut();
        // SAFETY: `ptr` is a valid out-pointer.
        let rc = unsafe { sys::snd_seq_queue_status_malloc(&mut ptr) };
        check(rc, Operation::QueueStatusMalloc)?;
        NonNull::new(ptr)
            .map(Self)
            .ok_or(crate::Error::NullPointer {
                operation: Operation::QueueStatusMalloc,
            })
    }

    pub(crate) fn as_ptr(&self) -> *mut sys::snd_seq_queue_status_t {
        self.0.as_ptr()
    }
}

impl Drop for QueueStatus {
    fn drop(&mut self) {
        // SAFETY: allocated by `new` and freed here, once.
        unsafe { sys::snd_seq_queue_status_free(self.0.as_ptr()) };
    }
}
