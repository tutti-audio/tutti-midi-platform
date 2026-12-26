//! A thread's run loop, in which a client's notifications arrive.

use core_foundation::runloop::CFRunLoop;

/// A thread's run loop (Core Foundation's `CFRunLoop`), which delivers the client's
/// notifications.
///
/// Core MIDI sends notifications to the run loop that was current where `MIDIClientCreate` was
/// first called, and only while a thread runs that loop. That is the thread of [`Client::new`]
/// unless another library in the process made a Core MIDI client first.
///
/// A `RunLoop` is a reference to the loop, so it can be cloned and sent to another thread, which
/// can then [`stop`](Self::stop) it.
///
/// [`Client::new`]: crate::Client::new
///
/// # Examples
///
/// Running the loop on a thread of its own, and stopping it from another:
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
    /// Returns the calling thread's run loop (`CFRunLoopGetCurrent`), which Core Foundation makes on
    /// the first call from a thread.
    ///
    /// See [`RunLoop`] for an example.
    #[must_use]
    pub fn current() -> Self {
        Self(CFRunLoop::get_current())
    }

    /// Runs the loop on the calling thread until it is stopped (`CFRunLoopRun`).
    ///
    /// It returns when [`stop`](Self::stop) ends the loop, or at once when the loop has no source or
    /// timer, as on a thread that did not create the process's client. It runs the calling thread's
    /// loop, so call it on the `RunLoop` that [`current`](Self::current) returned on this thread.
    ///
    /// A [`stop`](Self::stop) made before the loop is running has no effect. A caller on another thread
    /// repeats the stop until this returns.
    ///
    /// See [`RunLoop`] for an example.
    pub fn run(&self) {
        CFRunLoop::run_current();
    }

    /// Stops the loop, so that the [`run`](Self::run) in progress returns (`CFRunLoopStop`).
    ///
    /// It may be called from any thread, the notification closure included. It stops the innermost
    /// run in progress and does nothing when the loop is not running.
    ///
    /// See [`RunLoop`] for an example.
    pub fn stop(&self) {
        self.0.stop();
    }
}

impl std::fmt::Debug for RunLoop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunLoop").finish_non_exhaustive()
    }
}
