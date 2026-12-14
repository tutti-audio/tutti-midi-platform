//! The run loop that delivers the client's notifications.

use core_foundation::runloop::CFRunLoop;

/// Runs the calling thread's run loop (`CFRunLoopRun`), in which a client's
/// notifications arrive.
///
/// CoreMIDI sends a client's notifications to the run loop of the thread that
/// created the process's first client ([`SharedClient::new`](crate::SharedClient::new)),
/// and only while that thread runs the loop. The call returns when the loop is
/// stopped, which nothing here does, and at once when the loop has no source or
/// timer: a thread that did not create the process's first client has none.
pub fn run_notifications() {
    CFRunLoop::run_current();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A thread whose run loop has no source or timer returns from the call at once.
    #[test]
    fn a_loop_with_no_source_returns_at_once() {
        std::thread::spawn(run_notifications)
            .join()
            .expect("the thread returns");
    }
}
