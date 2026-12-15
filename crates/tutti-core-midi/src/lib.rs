//! Safe bindings to Apple's CoreMIDI and the Mach host clock: MIDI 1.0 and MIDI 2.0 (UMP)
//! ports, virtual endpoints and the UMP Endpoints CoreMIDI reports.
//!
//! The crate is empty off macOS, except for the parts that make no OS call. Every `unsafe`
//! call into CoreMIDI is inside the crate, behind safe handles.
//!
//! # The OS API and its units
//!
//! The API is CoreMIDI (`MIDIServices.h`: the `MIDIEventList` calls of macOS 11 and the
//! `MIDIUMPMutableEndpoint` class of macOS 15) and the Mach host clock. Messages cross the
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
//! `run_notifications` runs the calling thread's loop.
//!
//! Dropping an `Input`, a `VirtualDestination` or a `VirtualEndpoint` waits for a callback
//! in progress on CoreMIDI's thread, so a drop inside that callback deadlocks. A
//! `UmpSender::send` waits for a drop of its endpoint in progress, and `run_notifications`
//! waits until its run loop is stopped.
//!
//! # What is here
//!
//! - `Client` is the process's CoreMIDI client. It delivers each `Notification` to a closure.
//!   The ports and virtual endpoints are made on it.
//! - `sources` and `destinations` list the endpoints CoreMIDI reports, as `Endpoint`s;
//!   `find_source` and `find_destination` take one by `UniqueId`.
//! - `Input` receives UMP from a source; `Output` sends UMP to a destination.
//! - `VirtualSource` and `VirtualDestination` are endpoints the process makes, with a
//!   protocol of its choice.
//! - `VirtualEndpoint` is a UMP Endpoint the process makes, with Function Blocks
//!   (`FunctionBlock`) and an `UmpSender`. It needs macOS 15, and its creation is
//!   `Error::UmpEndpointUnsupported` before that.
//! - `endpoints` lists the UMP Endpoints and Function Blocks CoreMIDI reports, as
//!   `EndpointInfo` and `FunctionBlockInfo`.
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
//!         |(), time, ump| println!("{time:?} {ump:?}"),
//!     )?),
//!     None => None,
//! };
//!
//! if let Some(destination) = destinations().first() {
//!     let mut output = Output::new(client, "out")?;
//!     let note_on = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
//!     output.send(destination, Protocol::Midi2, &[(None, note_on)])?;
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
#[cfg(any(target_os = "macos", test))]
#[cfg_attr(not(target_os = "macos"), allow(dead_code, unreachable_pub))]
mod virtual_endpoint;

#[cfg(target_os = "macos")]
pub use client::{Client, run_notifications};
#[cfg(target_os = "macos")]
pub use clock::{HostTime, Timebase};
#[cfg(target_os = "macos")]
pub use endpoint_info::{EndpointInfo, FunctionBlockInfo, endpoints};
#[cfg(target_os = "macos")]
pub use error::{Error, Operation};
#[cfg(target_os = "macos")]
pub use input::Input;
#[cfg(target_os = "macos")]
pub use notification::Notification;
#[cfg(target_os = "macos")]
pub use output::Output;
#[cfg(target_os = "macos")]
pub use ports::{
    Destination, Endpoint, EndpointKind, Source, UniqueId, destinations, find_destination,
    find_source, sources,
};
#[cfg(target_os = "macos")]
pub use virtual_endpoint::{
    BlockField, BlockRefusal, FunctionBlock, UmpSender, VirtualDestination, VirtualEndpoint,
    VirtualSource,
};
