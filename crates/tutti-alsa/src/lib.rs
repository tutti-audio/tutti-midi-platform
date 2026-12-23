//! Safe bindings to alsa-lib's sequencer (`alsa/seq.h`) and its UMP interface
//! (`alsa/ump.h`): clients, ports and connections, and sending and receiving MIDI 1.0 and
//! MIDI 2.0 messages through them.
//!
//! The crate exists only on Linux, and only where alsa-lib is 1.2.10 or newer: the build script
//! probes it with `pkg-config` and sets `cfg(alsa_ump)`. On other targets, and with an older or
//! missing alsa-lib, the crate is empty and the build warns. Creating the client's own UMP
//! Endpoint needs alsa-lib 1.2.13 or newer (`Client::create_ump_endpoint`).
//!
//! # Units
//!
//! A message is a `tutti_ump::Ump`, or for a legacy client a `LegacyEvent` over
//! `tutti_midi1` types. A time is a `Duration` on a queue's real-time clock. An address is a
//! client number and a port number (`ClientId`, `PortId`, `Address`). The sequencer's own
//! words keep their C names in a private `sys` module, so they can be searched for in the
//! headers.
//!
//! # Threads
//!
//! The sequencer calls back on no thread, and the crate starts none. A `Client` is `Send` and
//! not `Sync`, and it is non-blocking: `Client::read_event` answers `None` when nothing
//! is queued, and a caller waits with `poll(2)` on `Client::input_descriptors`.
//!
//! # What is here
//!
//! - `Client` is an open sequencer client, closed on drop. It is opened in UMP mode with
//!   `Client::open`, or as a legacy (MIDI 1.0 byte event) client with `Client::open_legacy`.
//! - `Client::clients` and `Client::ports` list what the sequencer has (`ClientInfo`,
//!   `PortInfo`), and `Client::client_info` and `Client::port_info` look one up;
//!   `Client::open_port`, `Client::connect_from` and `Client::connect_to` make and
//!   subscribe ports.
//! - `Client::read_event` reads an `Event`: a UMP message, a `Notification` from the system
//!   announce port, or another sequencer event. `Client::send_to_subscribers` and
//!   `Client::send_to_subscribers_at` send a UMP message.
//! - `Queue` is the queue a timestamping port reads its timestamps from.
//! - `EndpointInfo` is what the sequencer records of a client's UMP
//!   Endpoint, as `tutti_ump` values.
//! - `Error` names the alsa-lib call that failed (`Operation`) and its code.
//!
//! # Examples
//!
//! Listing the clients, then reading what a port receives:
//!
//! ```no_run
//! use tutti_alsa::{Client, Event, MidiVersion, PortCaps, PortType};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let client = Client::open("example", MidiVersion::Midi2)?;
//! for info in client.clients()? {
//!     let info = info?;
//!     println!("{} {}", info.id.get(), info.name);
//! }
//!
//! let port = client.open_port(
//!     "in",
//!     PortCaps::WRITE | PortCaps::SUBS_WRITE,
//!     PortType::MIDI_UMP | PortType::APPLICATION,
//! )?;
//! println!("listening on port {}", port.get());
//! while let Some(event) = client.read_event()? {
//!     if let Event::Ump { ump, timestamp, source, .. } = event {
//!         println!("{source} {timestamp:?} {ump:?}");
//!     }
//! }
//! # Ok(())
//! # }
//! ```
//!
//! # Linking
//!
//! `alsa-sys` (through `cpal`) declares `links = "alsa"`, so this crate declares
//! `links = "asound"` and the two coexist; both link `libasound`. The build script passes its
//! probe to the crates that depend on this one as `DEP_ASOUND_ALSA_UMP` (alsa-lib 1.2.10 or
//! newer) and `DEP_ASOUND_ALSA_UMP_CREATE` (1.2.13 or newer), each `1` when present.
//!
//! # Features
//!
//! - `sequencer-tests`: the test suite that sends between a legacy client and a UMP client
//!   through the kernel's sequencer. It needs `snd-seq` loaded (and `snd-ump`, for kernel 6.5
//!   or newer) and `/dev/snd/seq` open to the user. Off by default.
// The whole crate binds ALSA's UMP API: `build.rs` sets `alsa_ump` on
// Linux when alsa-lib is 1.2.10 or newer, and otherwise there is nothing to link.
#![cfg(all(target_os = "linux", alsa_ump))]
// Every `unsafe` block says why it is sound, and every `unsafe fn` what it
// asks of its caller.
#![deny(clippy::undocumented_unsafe_blocks, clippy::missing_safety_doc)]
#![warn(unsafe_op_in_unsafe_fn)]

mod client;
mod clock;
mod endpoint_info;
mod error;
mod input;
mod legacy;
mod notification;
mod output;
mod ports;
mod record;
mod sys;
#[cfg(alsa_ump_create)]
mod ump_endpoint;

pub use client::{Client, ClientId, MAX_CLIENT_NAME, MidiVersion};
pub use clock::Queue;
pub use endpoint_info::EndpointInfo;
pub use error::{Error, Operation};
pub use input::Event;
pub use legacy::LegacyEvent;
pub use notification::Notification;
pub use ports::{
    Address, ClientInfo, Clients, PortCaps, PortId, PortInfo, PortType, Ports, TryFromU64Error,
};

// The README's example compiles where the crate has its API.
#[cfg(all(doctest, alsa_ump))]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

#[cfg(test)]
mod tests {
    use super::*;

    fn send<T: Send>() {}
    fn send_sync<T: Send + Sync>() {}

    /// `Client` and `Queue` move between threads and are not shared; every value type and
    /// the error are both.
    #[test]
    fn handles_are_send_and_values_are_send_and_sync() {
        send::<Client>();
        send::<Queue>();
        send_sync::<Error>();
        send_sync::<Operation>();
        send_sync::<Event>();
        send_sync::<LegacyEvent>();
        send_sync::<Notification>();
        send_sync::<Address>();
        send_sync::<TryFromU64Error>();
        send_sync::<PortCaps>();
        send_sync::<PortType>();
        send_sync::<ClientInfo>();
        send_sync::<PortInfo>();
        send_sync::<EndpointInfo>();
    }
}
