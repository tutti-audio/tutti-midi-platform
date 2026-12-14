//! A sequencer client's poll descriptors.
//!
//! A non-blocking client is read until it is empty. Its descriptors are level-triggered,
//! so an event that arrives between the last read and a `poll(2)` wakes the poll.

use std::os::raw::c_uint;

use crate::client::Client;
use crate::error::{Operation, Result, check};
use crate::sys;

impl Client {
    /// The client's input descriptors (`snd_seq_poll_descriptors` for `POLLIN`), as
    /// `pollfd`s with `revents` zero.
    ///
    /// The descriptors belong to the client: they stay open until it drops, and a
    /// caller never closes them.
    ///
    /// # Errors
    ///
    /// The code of the descriptor query that failed.
    pub fn poll_descriptors(&self) -> Result<Vec<libc::pollfd>> {
        let events = libc::POLLIN;
        // SAFETY: `self` is open.
        let rc = unsafe { sys::snd_seq_poll_descriptors_count(self.raw(), events) };
        let count = check(rc, Operation::PollDescriptorsCount)?;
        let space = count as usize;
        let mut polls = vec![
            libc::pollfd {
                fd: -1,
                events: 0,
                revents: 0
            };
            space
        ];
        // SAFETY: `polls` is `space` `pollfd`s, which is `count` of them, and
        // alsa-lib writes at most that many.
        let rc = unsafe {
            sys::snd_seq_poll_descriptors(
                self.raw(),
                polls.as_mut_ptr().cast(),
                c_uint::try_from(space).unwrap_or(c_uint::MAX),
                events,
            )
        };
        check(rc, Operation::PollDescriptors)?;
        Ok(polls)
    }
}
