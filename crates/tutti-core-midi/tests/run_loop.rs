//! A run loop that has a source runs until another thread stops it, and delivers the client's
//! notifications.
#![cfg(target_os = "macos")]

use std::sync::mpsc;
use std::time::Duration;

use tutti_core_midi::{Client, Notification, ObjectType, RunLoop, VirtualSource};
use tutti_ump::stream::Protocol;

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

/// **A notification reaches the closure of the client, on the thread that runs the loop**
/// (`MIDINotifyProc`: the run loop `MIDIClientCreate` was first called on): a virtual source
/// made on another thread is announced as an added source, and the closure that is given it ran
/// on the loop's thread.
#[test]
fn a_notification_is_delivered_to_the_closure_on_the_run_loop_thread() {
    let (notice_sender, notice_receiver) = mpsc::channel();
    let (loop_sender, loop_receiver) = mpsc::channel();
    let thread = std::thread::spawn(move || {
        let client = Client::new("tutti-core-midi-notification-test", move |notification| {
            let _ = notice_sender.send((std::thread::current().id(), notification));
        })
        .expect("a client");
        let run_loop = RunLoop::current();
        loop_sender
            .send((client, run_loop.clone(), std::thread::current().id()))
            .expect("the test waits");
        run_loop.run();
    });
    let (client, run_loop, loop_thread) = loop_receiver.recv_timeout(HANG_GUARD).expect("the loop");
    let _source = VirtualSource::new(
        client,
        "tutti-core-midi-notification-test-source",
        Protocol::Midi2,
    )
    .expect("a virtual source");
    let delivered_on = loop {
        let (thread, notification) = notice_receiver
            .recv_timeout(HANG_GUARD)
            .expect("the added source is announced");
        if let Notification::ObjectAdded(added) = notification
            && added.child.object_type == ObjectType::Source
        {
            break thread;
        }
    };
    assert_eq!(delivered_on, loop_thread);
    // A stop before the loop runs has no effect, so repeat it until the thread ends.
    while !thread.is_finished() {
        run_loop.stop();
        std::thread::sleep(Duration::from_millis(10));
    }
    thread.join().expect("the thread ends");
}
