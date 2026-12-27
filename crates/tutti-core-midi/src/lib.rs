//! Safe bindings to Core MIDI, the part of macOS that carries MIDI between programs and devices.
//!
//! Most programs want
//! [`tutti-midi-os`](https://github.com/tutti-audio/tutti-midi/tree/main/crates/tutti-midi-os)
//! instead: one API on Linux, macOS, Windows and the web. Use this crate when you write for macOS
//! only, or need something that is Core MIDI's own, such as changing a Function Block while your
//! virtual device is up.
//!
//! With it you can list the MIDI devices, send and receive MIDI 1.0 and MIDI 2.0 messages, learn
//! when a device comes or goes, and publish your program as a device that other apps see.
//!
//! # Quick start
//!
//! This prints what the first source sends for ten seconds, and sends a note to the first
//! destination:
//!
//! ```no_run
//! # #[cfg(target_os = "macos")]
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use std::{thread, time::Duration};
//! use tutti_core_midi::{Client, Input, Output, destinations, sources};
//! use tutti_ump::Ump;
//! use tutti_ump::stream::Protocol;
//!
//! let client = Client::new("example", |notification| println!("{notification:?}"))?;
//!
//! // A source is something you read from. The input stops when it is dropped.
//! let _input = match sources().first() {
//!     Some(source) => Some(Input::connect(
//!         client,
//!         "in",
//!         Protocol::Midi2,
//!         source,
//!         || (),
//!         |(), event| println!("{event:?}"),
//!     )?),
//!     None => None,
//! };
//!
//! // A destination is something you send to.
//! if let Some(destination) = destinations().first() {
//!     let mut output = Output::new(client, "out")?;
//!     // A MIDI 2.0 Note On for middle C.
//!     let note_on = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
//!     output.send(destination, Protocol::Midi2, &[note_on])?;
//! }
//! thread::sleep(Duration::from_secs(10));
//! # Ok(())
//! # }
//! # #[cfg(not(target_os = "macos"))]
//! # fn main() {}
//! ```
//!
//! # The words Core MIDI uses
//!
//! A *source* sends MIDI to your program and a *destination* receives from it. A *virtual* one is
//! made by a program instead of a device.
//!
//! Messages are *UMP* (Universal MIDI Packets), the format of MIDI 2.0, which also carries
//! MIDI 1.0. A *UMP Endpoint* is a MIDI 2.0 device as a whole, and a *Function Block* is one part
//! of it, such as a keyboard.
//!
//! # Which item do you need?
//!
//! **To begin**, make the process's `Client`. There is one per process, and it delivers each
//! `Notification`.
//!
//! **To find a device**, call `sources` or `destinations`. `find_source` and
//! `find_destination` take one by its `UniqueId`.
//!
//! **To receive**, connect an `Input` to a source. **To send**, use an `Output`.
//!
//! **To be a device yourself**, make a `VirtualSource`, a `VirtualDestination`, or a whole UMP
//! Endpoint with `VirtualEndpoint`.
//!
//! **To read what MIDI 2.0 devices say of themselves**, call `endpoints`.
//!
//! **To time messages**, use `HostTime`, Core MIDI's clock, and `Timebase` to turn it into
//! nanoseconds.
//!
//! A failure is an `Error`, which names the Core MIDI function and its status.
//!
//! # Threads
//!
//! The crate starts no thread and retries nothing. Core MIDI calls your closures on threads of
//! its own.
//!
//! Input callbacks run on Core MIDI's delivery thread. The notification closure of the `Client`
//! runs on a `RunLoop`, so a thread has to run that loop: see `Client::new`.
//!
//! | Types | May be |
//! |---|---|
//! | `Client`, `Output`, `VirtualSource`, `UmpSender`, values and `Error` | moved and shared |
//! | `Input`, `VirtualDestination` | moved, not shared |
//! | `VirtualEndpoint`, `FunctionBlock` | neither: they stay on the main thread |
//!
//! Dropping an `Input`, a `VirtualDestination` or a `VirtualEndpoint` waits for a callback in
//! progress. So dropping one inside its own callback deadlocks.
//!
//! # Platform support
//!
//! macOS 15 or later. A program that uses the crate does not start on an older macOS, because the
//! crate links the UMP classes and notification constants directly. The build's deployment target
//! is 15.0.
//!
//! The crate is empty on other systems. It needs native 64-bit atomics.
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
pub use input::{Event, Input, Message};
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
        send_sync::<Event>();
        send_sync::<Message>();
        send_sync::<EndpointInfo>();
        send_sync::<Notification>();
        send_sync::<ObjectType>();
        send_sync::<Operation>();
        send_sync::<Error>();
    }
}
