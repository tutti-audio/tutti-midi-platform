//! A wait that ends at a time or when another thread signals it: a waitable timer and an event
//! object, waited on together.
//!
//! std's `park_timeout` on Windows has the system timer's tick for resolution, too coarse for a
//! caller that sends at a time. The waitable timer is high resolution
//! (`CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`, Windows 10 version 1803 and newer) and a plain
//! timer before that.

use std::sync::Arc;
use std::time::Duration;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateEventW, CreateWaitableTimerExW, INFINITE,
    SetEvent, SetWaitableTimer, TIMER_ALL_ACCESS, WaitForMultipleObjects,
};

use crate::error::{Error, Operation, last_os};

/// Why [`TimerWaiter::wait_for`] returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[must_use]
pub enum Woken {
    /// The time passed: the timer became signaled.
    TimedOut,
    /// A [`TimerWaker`] was woken: the event object became signaled.
    Signaled,
}

/// The kernel objects both halves share.
#[derive(Debug)]
struct Handles {
    timer: HANDLE,
    event: HANDLE,
}

// SAFETY: both handles are kernel objects, valid from any thread for their
// whole life, and nothing here is tied to the thread that made them.
unsafe impl Send for Handles {}
// SAFETY: `event` is only passed to `SetEvent`, which any thread may call at any
// time, and to a wait. `timer` is armed and waited on only through
// `TimerWaiter`'s `&mut self` methods, and there is one `TimerWaiter`, so no two
// threads touch it at once.
unsafe impl Sync for Handles {}

impl Drop for Handles {
    fn drop(&mut self) {
        // SAFETY: both are open handles, each closed once, when the last half
        // is gone.
        unsafe {
            CloseHandle(self.timer);
            CloseHandle(self.event);
        }
    }
}

/// The waking half of [`waitable_timer`]: any thread, through any clone, ends the
/// [`TimerWaiter`]'s current or next wait.
///
/// It is `Clone`, `Send` and `Sync`.
#[derive(Clone, Debug)]
pub struct TimerWaker {
    handles: Arc<Handles>,
}

/// The waiting half of [`waitable_timer`]: a waitable timer, high resolution where Windows
/// has it, and the event object a [`TimerWaker`] signals.
///
/// There is one, and its waits take `&mut self`, so two threads cannot wait on the timer at
/// once. It is `Send` and `Sync`.
#[derive(Debug)]
pub struct TimerWaiter {
    handles: Arc<Handles>,
}

/// Makes a [`TimerWaker`] and the one [`TimerWaiter`] it ends, with nothing signaled.
///
/// The timer is made with `CreateWaitableTimerExW` and `CREATE_WAITABLE_TIMER_HIGH_RESOLUTION`;
/// Windows before 10 version 1803 refuses the flag, and the timer is made without it.
///
/// # Errors
///
/// [`Error::Os`] naming `CreateEventW` or `CreateWaitableTimerExW`, with `GetLastError`'s
/// code.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
/// use tutti_winmm::{Woken, waitable_timer};
///
/// # fn main() -> Result<(), tutti_winmm::Error> {
/// let (waker, mut waiter) = waitable_timer()?;
/// assert_eq!(waiter.wait_for(Duration::from_millis(1))?, Woken::TimedOut);
/// waker.wake()?;
/// assert_eq!(waiter.wait_for(Duration::from_secs(60))?, Woken::Signaled);
/// # Ok(())
/// # }
/// ```
pub fn waitable_timer() -> Result<(TimerWaker, TimerWaiter), Error> {
    // SAFETY: null security attributes and name; an auto-reset event that
    // starts unsignaled.
    let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
    if event.is_null() {
        return Err(last_os(Operation::CreateEvent));
    }
    // High resolution needs Windows 10 1803; the call refuses the flag
    // before that, and the plain timer is the fallback.
    // SAFETY: null attributes and name; the flag and access are constants.
    let mut timer = unsafe {
        CreateWaitableTimerExW(
            std::ptr::null(),
            std::ptr::null(),
            CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            TIMER_ALL_ACCESS,
        )
    };
    if timer.is_null() {
        // SAFETY: as above, without the flag.
        timer = unsafe {
            CreateWaitableTimerExW(std::ptr::null(), std::ptr::null(), 0, TIMER_ALL_ACCESS)
        };
    }
    if timer.is_null() {
        let error = last_os(Operation::CreateWaitableTimer);
        // SAFETY: `event` is the open event made above, closed once.
        unsafe { CloseHandle(event) };
        return Err(error);
    }
    let handles = Arc::new(Handles { timer, event });
    Ok((
        TimerWaker {
            handles: Arc::clone(&handles),
        },
        TimerWaiter { handles },
    ))
}

impl TimerWaker {
    /// Ends the [`TimerWaiter`]'s current or next wait (`SetEvent`). A wake made while
    /// nobody waits ends the next wait at once; wakes made before it are one.
    ///
    /// # Errors
    ///
    /// [`Error::Os`] naming `SetEvent`, with `GetLastError`'s code.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_winmm::waitable_timer;
    ///
    /// # fn main() -> Result<(), tutti_winmm::Error> {
    /// let (waker, mut waiter) = waitable_timer()?;
    /// std::thread::spawn({
    ///     let waker = waker.clone();
    ///     move || waker.wake()
    /// })
    /// .join()
    /// .expect("the thread did not panic")?;
    /// waiter.wait()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn wake(&self) -> Result<(), Error> {
        // SAFETY: `event` is the open event.
        if unsafe { SetEvent(self.handles.event) } == 0 {
            return Err(last_os(Operation::SetEvent));
        }
        Ok(())
    }
}

impl TimerWaiter {
    /// Returns when a [`TimerWaker`] has woken it. A wake made while nobody
    /// waits ends this wait at once, and the wait consumes it.
    ///
    /// **This call waits** with no time bound.
    ///
    /// # Errors
    ///
    /// [`Error::Os`] naming `WaitForMultipleObjects`, with `GetLastError`'s code.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_winmm::waitable_timer;
    ///
    /// # fn main() -> Result<(), tutti_winmm::Error> {
    /// let (waker, mut waiter) = waitable_timer()?;
    /// waker.wake()?;
    /// waiter.wait()?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn wait(&mut self) -> Result<(), Error> {
        self.block(1).map(|_| ())
    }

    /// Returns when `timeout` has passed ([`Woken::TimedOut`]) or a [`TimerWaker`] has woken
    /// it ([`Woken::Signaled`]), which the wait consumes. A `timeout` past what the timer
    /// holds (about 29,000 years) is the longest it holds; a zero `timeout` is the shortest
    /// (100 ns).
    ///
    /// **This call waits** up to `timeout`.
    ///
    /// # Errors
    ///
    /// [`Error::Os`] naming `SetWaitableTimer` or `WaitForMultipleObjects`, with
    /// `GetLastError`'s code.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_winmm::{Woken, waitable_timer};
    ///
    /// # fn main() -> Result<(), tutti_winmm::Error> {
    /// let (_waker, mut waiter) = waitable_timer()?;
    /// assert_eq!(waiter.wait_for(Duration::from_millis(1))?, Woken::TimedOut);
    /// # Ok(())
    /// # }
    /// ```
    pub fn wait_for(&mut self, timeout: Duration) -> Result<Woken, Error> {
        // A negative due time is relative, in 100 ns units; at least one unit,
        // as zero would be absolute time.
        let units = i64::try_from(timeout.as_nanos() / 100).unwrap_or(i64::MAX);
        let due = -units.max(1);
        // SAFETY: `timer` is the open timer and `due` a live i64; no period
        // and no completion routine.
        let armed = unsafe {
            SetWaitableTimer(
                self.handles.timer,
                &raw const due,
                0,
                None,
                std::ptr::null(),
                0,
            )
        };
        if armed == 0 {
            return Err(last_os(Operation::SetWaitableTimer));
        }
        Ok(match self.block(2)? {
            0 => Woken::Signaled,
            _ => Woken::TimedOut,
        })
    }

    /// Waits on the first `count` of the event and the timer; the index of the
    /// one that ended the wait. `block(1)` waits on the event alone, so an
    /// armed or fired timer never ends it.
    fn block(&mut self, count: u32) -> Result<u32, Error> {
        let handles = [self.handles.event, self.handles.timer];
        // SAFETY: `handles` holds open handles, `count` of them are read, and
        // `self.handles` keeps them open for the call.
        let result = unsafe { WaitForMultipleObjects(count, handles.as_ptr(), 0, INFINITE) };
        match result.wrapping_sub(WAIT_OBJECT_0) {
            index if index < count => Ok(index),
            _ => Err(last_os(Operation::WaitForMultipleObjects)),
        }
    }
}
