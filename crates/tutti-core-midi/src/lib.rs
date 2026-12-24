//! Safe bindings to Apple's CoreMIDI and the Mach host clock: MIDI 1.0 and MIDI 2.0 (UMP)
//! ports, virtual endpoints and the UMP Endpoints CoreMIDI reports.
//!
//! The crate is empty off macOS, except for the parts that make no OS call. Every `unsafe`
//! call into CoreMIDI is inside the crate, behind safe handles.
//!
//! # Minimum macOS
//!
//! macOS 15 is the minimum. The crate links the UMP classes (`MIDIUMPEndpointManager`,
//! `MIDIUMPMutableEndpoint`) and the notification constants directly, so a binary that
//! uses it does not start on an older macOS. The build's deployment target is 15.0
//! (`.cargo/config.toml`).
//!
//! # The OS API and its units
//!
//! The API is CoreMIDI (`MIDIServices.h`: the `MIDIEventList` calls of macOS 11 and the
//! `MIDIUMPMutableEndpoint` class) and the Mach host clock. Messages cross the
//! crate as `tutti_ump` types. CoreMIDI's own forms stay: a `MIDITimeStamp` is `HostTime`, host
//! ticks that `Timebase` converts to nanoseconds, rounding down both ways; a failure is an
//! `OSStatus`; an object is named by its `MIDIUniqueID` (`UniqueId`).
//!
//! # Threads
//!
//! The crate starts no thread and retries nothing: each function makes the CoreMIDI call it
//! names once and returns the `OSStatus` of a failure. CoreMIDI calls back on threads of its own:
//! the receive callbacks of an `Input`, a `VirtualDestination` and a `VirtualEndpoint`,
//! and the notification closure of the `Client`, which runs on the run loop where
//! `MIDIClientCreate` was first called in the process (`MIDINotifyProc`: the thread of
//! `Client::new`, unless another library in the process created a client before it).
//! The same closure receives the four notifications of `MIDIUMPEndpointManager`, delivered on
//! the thread that posts them (macOS 26.6: the client's own notification thread); see `Client::new`.
//! `RunLoop::current` names the calling thread's loop, `RunLoop::run` runs it and `RunLoop::stop` ends it.
//!
//! `Client`, `Output`, `VirtualSource` and `UmpSender` are `Send` and `Sync`, as are the value
//! types and the `Error`: a CoreMIDI object is an opaque reference, and CoreMIDI synchronises
//! its own objects. `Input` and `VirtualDestination` are `Send` and not `Sync`: each owns the
//! block CoreMIDI calls. `VirtualEndpoint` and `FunctionBlock` hold the `MainThreadMarker`
//! they were made with, so they are neither.
//!
//! Dropping an `Input`, a `VirtualDestination` or a `VirtualEndpoint` waits for a callback
//! in progress on CoreMIDI's thread, so a drop inside that callback deadlocks. A
//! `UmpSender::send` waits for a drop of its endpoint in progress, and `RunLoop::run`
//! waits until its loop is stopped.
//!
//! # What is here
//!
//! - `Client` is the process's CoreMIDI client. It delivers each `Notification` to a closure.
//!   The ports and virtual endpoints are made on it.
//! - `sources` and `destinations` list the endpoints CoreMIDI reports, as `Endpoint`s;
//!   `find_source` and `find_destination` take one by `UniqueId`.
//! - `Input` receives UMP from a source; `Output` sends UMP to a destination.
//!   `Endpoint::flush_output` and `flush_all_output` (`MIDIFlushOutput`) unschedule what
//!   an `Output` sent for a future host time.
//! - `VirtualSource` and `VirtualDestination` are endpoints the process makes, with a
//!   protocol of its choice.
//! - `VirtualEndpoint` is a UMP Endpoint the process makes, with Function Blocks
//!   (`FunctionBlock`) and an `UmpSender`.
//! - `endpoints` lists the UMP Endpoints and Function Blocks CoreMIDI reports, as
//!   `EndpointInfo` and `tutti-ump`'s `FunctionBlockInfo`.
//! - `Error` names the CoreMIDI function that failed (`Operation`) and its status.
//!
//! # Examples
//!
//! Receiving from the first source and sending a Note On to the first destination:
//!
//! ```no_run
//! # #[cfg(target_os = "macos")]
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use tutti_core_midi::{Client, Input, Output, destinations, sources};
//! use tutti_ump::Ump;
//! use tutti_ump::stream::Protocol;
//!
//! let client = Client::new("example", |notification| println!("{notification:?}"))?;
//!
//! let sources = sources();
//! let _input = match sources.first() {
//!     Some(source) => Some(Input::connect(
//!         client,
//!         "in",
//!         Protocol::Midi2,
//!         source,
//!         || (),
//!         |(), message| println!("{message:?}"),
//!     )?),
//!     None => None,
//! };
//!
//! if let Some(destination) = destinations().first() {
//!     let mut output = Output::new(client, "out")?;
//!     let note_on = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
//!     output.send(destination, Protocol::Midi2, &[note_on])?;
//! }
//! # Ok(())
//! # }
//! # #[cfg(not(target_os = "macos"))]
//! # fn main() {}
//! ```
//!
// Every `unsafe` block says why it is sound, and every `unsafe fn` what it
// asks of its caller.
#![deny(clippy::undocumented_unsafe_blocks, clippy::missing_safety_doc)]
#![warn(unsafe_op_in_unsafe_fn)]

#[cfg(not(target_has_atomic = "64"))]
compile_error!(
    "tutti-core-midi needs native 64-bit atomics: it counts what its CoreMIDI threads \
     lose. The pure form of MIDI is tutti-midi-spec, whose messages and machines need no \
     atomics."
);

// The README's example compiles where the crate has its API.
#[cfg(all(doctest, target_os = "macos"))]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

#[cfg(test)]
#[path = "../tests/support/mod.rs"]
mod test_support;

// Each file holds the OS-free part of its concept (and its tests) at the top level,
// and its CoreMIDI calls in a `coremidi` module behind `target_os = "macos"`. Off
// macOS only the tests reach the OS-free part.
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, unreachable_pub))]
mod client;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, unreachable_pub))]
mod clock;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, unreachable_pub))]
mod endpoint_info;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, unreachable_pub))]
mod error;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, unreachable_pub))]
mod input;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, unreachable_pub))]
mod notification;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, unreachable_pub))]
mod output;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, unreachable_pub))]
mod ports;
#[cfg(target_os = "macos")]
mod run_loop;
#[cfg(target_os = "macos")]
mod ump_observer;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, unreachable_pub))]
mod unique_id;
#[cfg(target_os = "macos")]
mod virtual_destination;
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, unreachable_pub))]
mod virtual_endpoint;
#[cfg(target_os = "macos")]
mod virtual_source;

#[cfg(target_os = "macos")]
pub use client::Client;
#[cfg(target_os = "macos")]
pub use clock::{HostTime, Timebase};
#[cfg(target_os = "macos")]
pub use endpoint_info::{EndpointInfo, endpoints};
#[cfg(target_os = "macos")]
pub use error::{BlockField, BlockRefusal, Error, Operation};
#[cfg(target_os = "macos")]
pub use input::{Input, Message};
#[cfg(target_os = "macos")]
pub use notification::{
    Notification, Object, ObjectAddRemove, ObjectPropertyChange, ObjectType, UmpEndpoint,
    UmpFunctionBlockUpdate,
};
#[cfg(target_os = "macos")]
pub use output::{EVENT_LIST_MAX_WORDS, Output, event_list_words, flush_all_output};
#[cfg(target_os = "macos")]
pub use ports::{
    Destination, Endpoint, EndpointKind, Source, destinations, find_destination, find_source,
    sources,
};
#[cfg(target_os = "macos")]
pub use run_loop::RunLoop;
#[cfg(target_os = "macos")]
pub use unique_id::UniqueId;
#[cfg(target_os = "macos")]
pub use virtual_destination::VirtualDestination;
#[cfg(target_os = "macos")]
pub use virtual_endpoint::{FunctionBlock, UmpSender, VirtualEndpoint, VirtualEndpointBuilder};
#[cfg(target_os = "macos")]
pub use virtual_source::VirtualSource;

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    fn send<T: Send>() {}
    fn send_sync<T: Send + Sync>() {}

    /// The handles on CoreMIDI's synchronised objects move between threads, and so do the
    /// ports that own a receive block; every value type and the error is shared as well.
    #[test]
    fn handles_and_values_are_send_and_sync_as_documented() {
        send_sync::<Client>();
        send_sync::<Output>();
        send_sync::<VirtualSource>();
        send_sync::<UmpSender>();
        send::<Input>();
        send::<VirtualDestination>();
        send_sync::<Endpoint<Source>>();
        send_sync::<Endpoint<Destination>>();
        send_sync::<UniqueId>();
        send_sync::<HostTime>();
        send_sync::<Timebase>();
        send_sync::<Message>();
        send_sync::<EndpointInfo>();
        send_sync::<Notification>();
        send_sync::<ObjectType>();
        send_sync::<Operation>();
        send_sync::<Error>();
    }
}
