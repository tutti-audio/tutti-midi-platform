//! A run loop that has a source runs until another thread stops it.
#![cfg(target_os = "macos")]

use std::sync::mpsc;
use std::time::Duration;

use tutti_core_midi::{Client, RunLoop};

/// A bound that only guards a hang.
const HANG_GUARD: Duration = Duration::from_secs(30);

/// The thread that creates the process's client has a run loop with a source, so `run` waits;
/// `stop` from another thread makes it return.
#[test]
fn stop_from_another_thread_ends_run() {
    let (loop_sender, loop_receiver) = mpsc::channel();
    let (done_sender, done_receiver) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let _client = Client::new("tutti-core-midi-run-loop-test", |_| {}).expect("a client");
        let run_loop = RunLoop::current();
        loop_sender.send(run_loop.clone()).expect("the test waits");
        run_loop.run();
        done_sender.send(()).expect("the test waits");
    });
    let run_loop = loop_receiver.recv_timeout(HANG_GUARD).expect("the loop");
    // A stop before the loop runs has no effect, so repeat it until `run` returns.
    let mut returned = false;
    for _ in 0..HANG_GUARD.as_millis() / 10 {
        run_loop.stop();
        if done_receiver
            .recv_timeout(Duration::from_millis(10))
            .is_ok()
        {
            returned = true;
            break;
        }
    }
    assert!(returned, "run did not return after stop");
    thread.join().expect("the thread ends");
}
