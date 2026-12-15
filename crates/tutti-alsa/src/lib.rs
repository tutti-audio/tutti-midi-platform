#![doc = include_str!("../README.md")]
//! Safe bindings to alsa-lib's sequencer and UMP API. Every `unsafe` call into
//! it lives here, behind safe handles. Units are the sequencer's: `Duration` for a
//! queue's real time, addresses as client and port numbers, UMP words as `u32`.
//! The sequencer calls back on no thread and this crate starts none: a client is
//! read with non-blocking calls and waited on through `poll_descriptors`.
//!
//! The crate sits one layer above `tutti-ump` and returns its types for what the
//! UMP spec defines (protocol, Function Block fields); a value the sequencer holds
//! that the spec does not define is that field's `Reserved`.
//!
//! Linux only, and only where alsa-lib is 1.2.10 or newer (the build script probes
//! it and sets `cfg(alsa_ump)`); on other targets, or with an older or missing
//! alsa-lib, the crate is empty.
//!
//! ## What is here
//!
//! | File | Holds |
//! |---|---|
//! | `client.rs` | `Client`: an open sequencer client in UMP MIDI-2.0 mode (or a legacy one), closed on drop; `UmpVersion`; `poll_descriptors`, the client's input descriptors as `libc::pollfd`s for the caller's own `poll(2)` |
//! | `ports.rs` | `Address`, `ClientId`, `PortId`, `PortCaps`, `PortType` (a port's client and number, what it allows, what it is); `open_port`, `connect_from`, `connect_to`; `clients` and `ports`, iterators over `snd_seq_query_next_client` and `snd_seq_query_next_port` (`Clients`, `Ports`, `ClientInfo`, `PortInfo`) |
//! | `input.rs` | `read_event` and `Read`; `Event`, an event copied out of alsa-lib's buffer (a UMP message, a `Notification` or `Other`) |
//! | `output.rs` | `send_to_subscribers`, `send_to_subscribers_at` and `output_free` |
//! | `clock.rs` | `Queue`: the queue a timestamping port reads its timestamps from, and the clock that says what time it is now (`start_queue`, `set_port_timestamping`) |
//! | `endpoint_info.rs` | `EndpointInfo`, `FunctionBlockInfo`: what the sequencer records of a client's UMP Endpoint (the protocol in use as a `MaybeReserved<tutti_ump::stream::Protocol>`, the protocols offered as a `tutti_ump::stream::EndpointInfo`) and its Function Blocks (a `tutti_ump::function_block::Info` and a name), from `Client::endpoint_info` |
//! | `notification.rs` | `Notification`, what an announce-port event says, and `connect_from_announce` |
//! | `ump_endpoint.rs` | with alsa-lib 1.2.13 or newer (`cfg(alsa_ump_create)`), `Client::create_ump_endpoint` creates the client's own Endpoint, its Endpoint and Group ports and its blocks |
//! | `legacy.rs` | `LegacyEvent`, what a legacy (MIDI 1.0 byte-event) client reads from `Client::open_legacy`'s `read_legacy_event`: `tutti_midi1` channel voice and system messages, SysEx bytes, and the events ALSA bundles (`SND_SEQ_EVENT_NOTE`, `CONTROL14`, `NONREGPARAM`, `REGPARAM`); it sends with `send_channel_voice`, `send_system` and `send_sysex` |
//! | `error.rs` | `Error`, `Operation`: the alsa-lib call that failed and its code, from `Error::raw_os_error` |
//!
//! The raw declarations are a private module (`sys`), with alsa-lib's C names so a
//! reader can grep its headers. `snd_seq_ump_event_t` mirrors a C struct whose last
//! member is a union, so its size and field offsets are measured against the real
//! header and re-checked by compile-time asserts.
//!
//! Each `unsafe` block carries one `// SAFETY:` argument where it is introduced;
//! `undocumented_unsafe_blocks` and `missing_safety_doc` are denied.
//!
//! ## Linking and `links`
//!
//! `alsa-sys` (through `cpal`) declares `links = "alsa"`, so this crate declares
//! `links = "asound"` and the two coexist. Both link `libasound`, which is
//! harmless. The key also carries the build script's probe result to dependents as
//! `DEP_ASOUND_ALSA_UMP` (alsa-lib >= 1.2.10) and `DEP_ASOUND_ALSA_UMP_CREATE`
//! (>= 1.2.13). With an older or missing alsa-lib the build warns and sets neither;
//! nothing is linked.
//!
// The whole crate is the ALSA UMP backend's FFI: `build.rs` sets `alsa_ump` on
// Linux when alsa-lib is 1.2.10 or newer, and otherwise there is nothing to link.
#![cfg(all(target_os = "linux", alsa_ump))]
#![cfg_attr(docsrs, feature(doc_cfg))]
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
mod sys;
#[cfg(alsa_ump_create)]
mod ump_endpoint;

pub use client::{Client, UmpVersion};
pub use clock::Queue;
pub use endpoint_info::{EndpointInfo, FunctionBlockInfo};
pub use error::{Error, Operation};
pub use input::{Event, Read};
pub use legacy::LegacyEvent;
pub use notification::Notification;
pub use ports::{
    Address, ClientId, ClientInfo, Clients, PortCaps, PortId, PortInfo, PortType, Ports,
};
