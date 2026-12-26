//! Safe bindings to ALSA's sequencer, the part of Linux that carries MIDI between programs and
//! devices.
//!
//! Most programs want
//! [`tutti-midi-os`](https://github.com/tutti-audio/tutti-midi/tree/main/crates/tutti-midi-os)
//! instead: one API on Linux, macOS, Windows and the web. Use this crate when you write for Linux
//! only, or need something that is ALSA's own, such as scheduling on a queue or a MIDI 1.0 byte
//! client.
//!
//! With it you can list the programs and devices on the sequencer, connect to them, send and
//! receive MIDI 1.0 and MIDI 2.0 messages, and learn when something is plugged in or leaves.
//!
//! # Quick start
//!
//! This lists what is on the sequencer, opens a port and prints what is sent to it
//! until you stop it. It waits with the `rustix` crate:
//!
//! ```no_run
//! use rustix::event::{PollFd, PollFlags, poll};
//! use tutti_alsa::{Client, Event, MidiVersion, PortCaps, PortType};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let client = Client::open("example", MidiVersion::Midi2)?;
//! for info in client.clients()? {
//!     let info = info?;
//!     println!("{} {}", info.id.get(), info.name);
//! }
//!
//! // A port that others may write to, and subscribe to for that purpose.
//! let port = client.open_port(
//!     "in",
//!     PortCaps::WRITE | PortCaps::SUBS_WRITE,
//!     PortType::MIDI_UMP | PortType::APPLICATION,
//! )?;
//! // Connect a keyboard to it with `aconnect`.
//! println!("listening on {}:{}", client.id(), port);
//!
//! let descriptors = client.input_descriptors()?;
//! let mut polls: Vec<_> = descriptors
//!     .iter()
//!     .map(|fd| PollFd::new(fd, PollFlags::IN))
//!     .collect();
//! loop {
//!     // Sleep until something arrives, then read all of it.
//!     poll(&mut polls, None)?;
//!     while let Some(event) = client.read_event()? {
//!         if let Event::Ump { ump, source, .. } = event {
//!             println!("{source} {ump:?}");
//!         }
//!     }
//! }
//! # }
//! ```
//!
//! # The words ALSA uses
//!
//! A *client* is one program or device on the sequencer. Each has numbered *ports*, and an
//! [`Address`] is a client number and a port number, written `130:0`. A port receives from another
//! once it is *subscribed* to it.
//!
//! A *UMP* (Universal MIDI Packet) is the message format of MIDI 2.0, and also carries MIDI 1.0.
//! A *UMP Endpoint* is a device's description of itself in that format.
//!
//! # Which item do you need?
//!
//! **To begin**, open a [`Client`]: [`Client::open`] for UMP, or [`Client::open_legacy`] for a
//! client that reads and writes MIDI 1.0 events ([`LegacyEvent`]).
//!
//! **To find a device**, walk [`Client::clients`] and [`Client::ports`], or look one up with
//! [`Client::client_info`] and [`Client::port_info`].
//!
//! **To receive**, make a port with [`Client::open_port`], subscribe it with
//! [`Client::connect_from`] and call [`Client::read_event`], which returns an [`Event`].
//!
//! **To send**, subscribe a destination with [`Client::connect_to`] and call
//! [`Client::send_to_subscribers`].
//!
//! **To time messages**, use a [`Queue`]: [`Client::set_port_timestamping`] stamps what arrives,
//! and [`Client::send_to_subscribers_at`] sends later.
//!
//! **To learn of changes**, subscribe to [`Address::ANNOUNCE`] and read [`Notification`]s.
//!
//! **To read what a device says of itself**, use [`Client::endpoint_info`].
//!
//! A failure is an [`Error`], which names the alsa-lib function and its code.
//!
//! # Waiting
//!
//! The crate starts no thread and ALSA calls nothing back. A [`Client`] is non-blocking:
//! [`read_event`](Client::read_event) returns `None` when nothing is queued. To wait, call
//! `poll(2)` on [`Client::input_descriptors`].
//!
//! A `Client` may move between threads (it is `Send`) but is not shared (it is not `Sync`).
//!
//! # Units
//!
//! A message is a [`tutti_ump::Ump`], or for a legacy client a [`LegacyEvent`] made of
//! [`tutti_midi1`] types. A time is a [`Duration`](std::time::Duration) since a queue started.
//!
//! # Platform support
//!
//! The crate exists only on Linux with alsa-lib 1.2.10 or newer at build time. Elsewhere, and with
//! an older or missing alsa-lib, it is empty and the build prints a warning.
//! `Client::create_ump_endpoint` needs alsa-lib 1.2.13 or newer.
//!
//! Building needs the ALSA headers and `pkg-config` (`libasound2-dev pkg-config` on Debian and
//! Ubuntu).
//!
//! ## Linking
//!
//! The crate declares `links = "asound"`, so it coexists with `alsa-sys` (used by `cpal`), which
//! declares `links = "alsa"`; both link `libasound`. A crate that depends on this one directly
//! reads the build script's finding as `DEP_ASOUND_ALSA_UMP` (alsa-lib 1.2.10 or newer) and
//! `DEP_ASOUND_ALSA_UMP_CREATE` (1.2.13 or newer), each `1` when present.
//!
//! # Crate features
//!
//! - `sequencer-tests` (off by default): the tests that send through the kernel's sequencer. See
//!   [CONTRIBUTING.md](https://github.com/tutti-audio/tutti-midi-platform/blob/main/CONTRIBUTING.md).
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
