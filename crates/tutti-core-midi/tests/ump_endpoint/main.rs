//! `VirtualEndpoint` publishes the Function Blocks it is created with.
//!
//! An `VirtualEndpoint` is a main-thread object (Apple documents every use of a
//! `MIDIUMPMutableEndpoint` as main-thread only), so this target sets
//! `harness = false` and owns `main`, which is the process's main thread; the
//! default harness would run each case on a worker thread. nextest runs each case
//! in its own process, which the cases rely on: the process has one CoreMIDI client
//! and the manager's list is read first after the endpoint exists. The client's
//! notifications arrive on a thread of the test's own that runs its loop, and a case
//! that reads the list first waits for the manager's `UmpEndpointAdded`, as the
//! manager's cache takes an endpoint a moment after it is enabled.
//!
//! Each case that reads CoreMIDI's own listing of UMP Endpoints (`endpoints`)
//! reads it as another app would. The class exists from macOS 15: a case creates
//! the endpoint on 15 or later and asserts the refusal by name before it.

#[path = "../support/mod.rs"]
mod support;

#[cfg_attr(target_os = "macos", path = "macos.rs")]
#[cfg_attr(not(target_os = "macos"), path = "other.rs")]
mod platform;

fn main() {
    platform::cases();
}
