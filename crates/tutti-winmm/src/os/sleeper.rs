//! The wake signal between winmm's callback thread and the input's worker
//! thread: a Win32 event the callback sets (`SetEvent` is one of the few calls
//! a `MIDIINPROC` may make) and the worker waits on.

use std::sync::Arc;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CreateEventW, INFINITE, SetEvent, WaitForSingleObject,
};

use super::error::{Error, OsOperation, last_os};

/// The kernel event both halves share.
#[derive(Debug)]
struct Event {
    event: HANDLE,
}

// SAFETY: the handle is a kernel object, valid from any thread for its whole
// life, and nothing here is tied to the thread that made it.
unsafe impl Send for Event {}
// SAFETY: the event is only passed to `SetEvent`, which any thread may call at
// any time, and to a wait, which only the one `Waiter` (a `&mut self` method)
// makes.
unsafe impl Sync for Event {}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: an open handle, closed once, when the last half is gone.
        unsafe { CloseHandle(self.event) };
    }
}

/// The waking half: any thread, through any clone, ends the [`Waiter`]'s
/// current or next wait.
#[derive(Clone, Debug)]
pub(super) struct Waker {
    event: Arc<Event>,
}

/// The waiting half. There is one, and its wait takes `&mut self`.
#[derive(Debug)]
pub(super) struct Waiter {
    event: Arc<Event>,
}

/// A [`Waker`] and the one [`Waiter`] it ends, with nothing signalled.
///
/// # Errors
///
/// `CreateEventW`'s, with `GetLastError`'s error.
pub(super) fn wake_event() -> Result<(Waker, Waiter), Error> {
    // SAFETY: null security attributes and name; an auto-reset event that
    // starts unsignalled.
    let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
    if event.is_null() {
        return Err(last_os(OsOperation::CreateEvent));
    }
    let event = Arc::new(Event { event });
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
    pub(super) fn wake(&self) -> Result<(), Error> {
        // SAFETY: `event` is the open event.
        if unsafe { SetEvent(self.event.event) } == 0 {
            return Err(last_os(OsOperation::SetEvent));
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
    pub(super) fn wait(&mut self) -> Result<(), Error> {
        // SAFETY: `event` is the open event, kept open by `self.event` for the
        // call.
        let result = unsafe { WaitForSingleObject(self.event.event, INFINITE) };
        if result == WAIT_OBJECT_0 {
            Ok(())
        } else {
            Err(last_os(OsOperation::WaitForSingleObject))
        }
    }
}

#[cfg(test)]
mod tests {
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
