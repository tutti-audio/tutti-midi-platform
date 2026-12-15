//! A thread's run loop, in which a client's notifications arrive.

use core_foundation::runloop::CFRunLoop;

/// A thread's run loop (Core Foundation's `CFRunLoop`).
///
/// Core MIDI sends a client's notifications to the run loop that was current where
/// `MIDIClientCreate` was first called in the process (`MIDIServices.h`, `MIDINotifyProc`),
/// and only while a thread runs that loop. That is the thread of [`Client::new`] unless
/// another library in the process created a Core MIDI client first.
///
/// A `RunLoop` is a reference to the loop, not the loop: it is `Clone`, `Send` and `Sync`,
/// and another thread stops the loop through it ([`stop`](Self::stop)).
///
/// [`Client::new`]: crate::Client::new
///
/// # Examples
///
/// Running the notification loop on a thread of its own and stopping it:
///
/// ```no_run
/// use tutti_core_midi::{Client, RunLoop};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let (sender, receiver) = std::sync::mpsc::channel();
/// let thread = std::thread::spawn(move || -> Result<(), tutti_core_midi::Error> {
///     let _client = Client::new("example", |notification| println!("{notification:?}"))?;
///     let run_loop = RunLoop::current();
///     sender.send(run_loop.clone()).expect("the receiver is alive");
///     run_loop.run();
///     Ok(())
/// });
/// let run_loop = receiver.recv()?;
/// // ... later, from any thread:
/// run_loop.stop();
/// thread.join().expect("the thread did not panic")?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct RunLoop(CFRunLoop);

impl RunLoop {
    /// The calling thread's run loop (`CFRunLoopGetCurrent`).
    ///
    /// Core Foundation makes the loop on the first call from a thread.
    #[must_use]
    pub fn current() -> Self {
        Self(CFRunLoop::get_current())
    }

    /// Runs the loop on the calling thread until it is stopped (`CFRunLoopRun`).
    ///
    /// **This call waits.** It returns when [`stop`](Self::stop) ends the loop, or at once
    /// when the loop has no source or timer: a thread that did not create the process's
    /// client has none. The loop must be the calling thread's: a `RunLoop` from another
    /// thread's [`current`](Self::current) is not run by this call, which runs this thread's.
    ///
    /// A [`stop`](Self::stop) before this call runs the loop has no effect (Core Foundation
    /// stops only a loop that is running), so a caller that stops it from another thread
    /// repeats the stop until this call returns.
    pub fn run(&self) {
        CFRunLoop::run_current();
    }

    /// Stops the loop, so the [`run`](Self::run) in progress returns (`CFRunLoopStop`).
    ///
    /// Callable from any thread, including the notification closure. It stops the
    /// innermost run of the loop that is in progress, and has no effect when the loop is
    /// not running.
    pub fn stop(&self) {
        self.0.stop();
    }
}

impl std::fmt::Debug for RunLoop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunLoop").finish_non_exhaustive()
    }
}
