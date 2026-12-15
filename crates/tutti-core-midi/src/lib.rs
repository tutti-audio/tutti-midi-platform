#![doc = include_str!("../README.md")]
//! Safe bindings to Apple's CoreMIDI and the Mach host clock. Every `unsafe` call
//! into them lives here, behind safe handles; the code above is free of `unsafe`
//! and holds the logic (listing the endpoints, converting a packet's time).
//!
//! The crate sits one layer above `tutti-ump` and takes and returns its types for what
//! the UMP spec defines (protocol, Function Block fields); a value CoreMIDI holds
//! that the spec does not define is that field's reserved raw (`MaybeReserved`).
//!
//! The OS API is CoreMIDI (`MIDIServices.h`, the `MIDIEventList` calls of macOS 11 and
//! the `MIDIUMPMutableEndpoint` class of macOS 15) and the Mach host clock. The units
//! are CoreMIDI's: `MIDITimeStamp` host ticks, as `HostTime` (nanoseconds through `Timebase`, which rounds down both ways),
//! `OSStatus` codes, `MIDIUniqueID`, and UMP words. There is no `sys.rs`: the
//! raw declarations are the `coremidi-sys` and `objc2-core-midi` crates'.
//!
//! The crate makes no policy choice: it retries nothing and starts no thread. Each
//! function makes the CoreMIDI call it names once and returns the `OSStatus` of a
//! failure. It waits in three places, each named in the docs of what waits: dropping an
//! `Input`, a `VirtualDestination` or a `VirtualEndpoint` waits for a callback in
//! progress on CoreMIDI's thread (the app's own closure, so a drop inside that closure
//! deadlocks); an `UmpSender::send` waits for a drop of its endpoint in progress; and
//! `run_notifications` waits until its run loop is stopped. CoreMIDI calls back on threads of its own: an input
//! port's, a virtual destination's and an endpoint's receive callbacks and a
//! virtual endpoint's block on its delivery thread, and a client's notification
//! closure on the run loop where `MIDIClientCreate` was first called in the process
//! (`MIDIServices.h`: the thread of `Client::new`, unless another library in the
//! process created a client before it). `run_notifications` runs the calling
//! thread's loop.
//!
//! One file holds one concept (`client`, `clock`, `error`, `endpoint_info`, `input`,
//! `notification`, `output`, `ports`, `virtual_endpoint`): its OS-free part and that
//! part's tests build on every host, and its CoreMIDI calls sit in a `coremidi`
//! module behind `target_os = "macos"` in the same file.
//!
//! The crate is empty off macOS, except the decisions with no OS call
//! (`Notification`'s mapping, the identity check of a find, the reading of a
//! registration that reports failure without an error), which are tested on every
//! target.
//!
//! ## What is here
//!
//! | | |
//! |---|---|
//! | `VirtualSource` | CoreMIDI's "virtual source" (`MIDISourceCreateWithProtocol`): a native-UMP source in the MIDI 1.0 or MIDI 2.0 protocol (a `tutti_ump::stream::Protocol`): it disposes its endpoint on drop, and sends a UMP message as an event list stamped with a `HostTime` (0 is not "now" for a source). |
//! | `VirtualDestination` | CoreMIDI's "virtual destination" (`MIDIDestinationCreateWithProtocol`), a type of its own because it receives where the source sends: a native-UMP destination: it hands its callback each UMP message of each packet with its packet's `HostTime` as stamped, and counts a truncated tail it drops |
//! | `VirtualEndpoint`, `FunctionBlock`, `UmpSender` | the UMP Endpoint a process creates, with a source, a destination and Function Blocks (M2-104): a virtual UMP Endpoint (macOS 15's `MIDIUMPMutableEndpoint`), made on a `Client` (the proof that the process has connected to the MIDI server). It exposes the OS's own steps, each one CoreMIDI call made once that returns that call's error: `VirtualEndpoint::new` makes it disabled (the main thread's marker is the proof of Apple's main-thread rule; the type holds it and is `!Send`), `register_function_blocks(blocks, is_static)` registers the blocks and returns a `FunctionBlock` handle for each, `set_enabled` publishes or hides the endpoint and `set_name` renames it; a handle has `set_enabled`, `set_name`, `reconfigure(first_group, direction, midi1, ui_hint)` and `number()`, the number other apps read. The caller composes the steps and retries a refusal with `kMIDINotPermitted`, which arrives as `Error::Objc` with `raw_os_error()` -10844 and which CoreMIDI has been seen to give while other processes create endpoints. The endpoint sends on its source through an `UmpSender`, hands its callback what is written to its destination as `VirtualDestination` does, and disables the endpoint on drop. A block CoreMIDI cannot carry (a MIDI-CI version, a number that is not its position) is `Error::Block`; a registration macOS 15.8.2 reports as failed without an error is accepted once the endpoint holds the registered blocks; before macOS 15 the creation is `Error::UmpEndpointUnsupported`. |
//! | `endpoints` | the UMP Endpoints and Function Blocks CoreMIDI reports (macOS 15's `MIDIUMPEndpoint`, Objective-C classes bound through `objc2-core-midi`), as `tutti-ump` values; as `EndpointInfo` (M2-104's Endpoint Info Notification and the notifications that go with it) and `FunctionBlockInfo` (its Function Block Info Notification); `Error::UmpEndpointUnsupported` before macOS 15, where the classes do not exist, and `Error::Exception` for an Objective-C exception CoreMIDI raises (as seen when no MIDI server is reachable) |
//! | `Error`, `Operation` | the failure of a CoreMIDI call: `Error::Os` (an `OSStatus`) or `Error::Objc` (an `NSError`) with the `Operation`, the CoreMIDI function by its own name, and `raw_os_error()`, the `OSStatus` when the failure carries one; a named variant only for a failure this crate finds itself (`EventListFull`, `EndpointGone`, `UmpEndpointUnsupported`, `Block`, `BlockNumber`, `WrongObjectType`, `ObjectChanged`, `NoObject`) or an Objective-C `Exception`, which has no code |
//! | `UniqueId` | CoreMIDI's `kMIDIPropertyUniqueID` |
//! | `Client` | a CoreMIDI client: `Client::new` makes one `MIDIClientCreate` call (a failure is `Error::Os` with the status; CoreMIDI fails it while its server exits, and nothing here tries again) and delivers each `Notification` to its closure, on the run loop where `MIDIClientCreate` was first called in the process. `panic_count()` counts the closure's contained panics. The client is never disposed. The virtual endpoints and ports are created on it |
//! | `Notification`, `changes_devices` | a client notification by its `messageID`, and whether it changes the device list |
//! | `sources`, `destinations`, `find_source`, `find_destination`, `Endpoint`, `Source`, `Destination`, `EndpointKind` | the sources (`Endpoint<Source>`) and destinations (`Endpoint<Destination>`) CoreMIDI lists now, each owning its object reference privately with its `UniqueId` read from that same object, its name and its protocol; `find_*` takes one by `UniqueId` and checks the object's type and id (`Error::WrongObjectType`, `Error::ObjectChanged`), so a list that shifted fails and never yields another device |
//! | `Input` | a CoreMIDI input port (`MIDIPortRef` from `MIDIInputPortCreateWithProtocol`): a native-UMP input port connected to an `Endpoint<Source>` on the `Client`: it makes a state for each delivered list and hands its callback that state with each UMP message of each packet with its packet's `HostTime` as stamped, as `VirtualDestination` does, counts a truncated tail it drops, and disconnects its source and disposes the port on drop |
//! | `Output` | a CoreMIDI output port (`MIDIPortRef` from `MIDIOutputPortCreate`): an output port on the `Client` that sends a list of `(Option<HostTime>, Ump)` to an `Endpoint<Destination>` in one event list in a `tutti_ump::Protocol`; `None` is delivery now, a time is held until then, the times must ascend, and a list past CoreMIDI's 65 536 bytes is `Error::EventListFull` |
//! | `run_notifications` | runs the calling thread's run loop (`CFRunLoopRun`), where the process's client receives its notifications when it is this thread's loop that `MIDIClientCreate` first ran on; it waits until the loop is stopped, which nothing here does, and returns at once when the loop has no source |
//! | `HostTime`, `Timebase` | the Mach host clock's ticks CoreMIDI timestamps its packets with (`HostTime::now` reads the clock), and the ratio from its ticks to nanoseconds; both conversions round down |
//!
//! Each `unsafe` block carries one `// SAFETY:` argument where it is introduced;
//! `undocumented_unsafe_blocks` and `missing_safety_doc` are denied. An event list
//! is built over a zeroed word buffer and passed to CoreMIDI by pointer, never as a
//! reference to a partly written `MIDIEventList`.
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
