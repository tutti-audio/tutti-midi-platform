#![doc = include_str!("../README.md")]
//! Safe bindings to Apple's CoreMIDI and the Mach host clock. Every `unsafe` call
//! into them lives here, behind safe handles; the code above is free of `unsafe`
//! and holds the logic (enumeration, the device watch, placing a packet's time).
//!
//! The crate sits one layer above `tutti-ump` and takes and returns its types for what
//! the UMP spec defines (protocol, Function Block fields); a value CoreMIDI holds
//! that the spec does not define is that field's reserved raw (`MaybeReserved`).
//!
//! The crate makes no policy choice: it retries nothing, waits for nothing and starts
//! no thread. Each function makes the CoreMIDI call it names once and returns the
//! `OSStatus` of a failure.
//!
//! The crate is empty off macOS, except the checks and decisions with no OS call
//! (`Notification`'s mapping, the identity check of a take, the reading of a
//! registration that reports failure without an error), which are tested on every
//! target.
//!
//! ## What is here
//!
//! | | |
//! |---|---|
//! | `UmpSource` | a native-UMP virtual source in the MIDI 1.0 or MIDI 2.0 protocol (a `tutti_ump::stream::Protocol`): it disposes its endpoint on drop, and sends a UMP message as an event list. |
//! | `UmpDestination` | a native-UMP virtual destination: it hands its callback each UMP message of each packet with its time as an `Option<Duration>` since the host clock's origin, and counts a truncated tail it drops |
//! | `UmpEndpoint`, `UmpSender` | a virtual UMP Endpoint that declares Function Blocks (macOS 15's `MIDIUMPMutableEndpoint`), made on a `SharedClient` (the proof that the process has connected to the MIDI server). `UmpEndpoint::new` takes the main thread's marker and makes each CoreMIDI call once, in order: register the blocks as static, enable, read back; a failure returns the call's error with the endpoint taken down, and a refusal with `kMIDINotPermitted`, which CoreMIDI has been seen to give while other processes create endpoints, is `Error::NotPermitted` for the caller to repeat. It sends on its source through an `UmpSender`, hands its callback what is written to its destination as `UmpDestination` does, and disables the endpoint on drop. A block CoreMIDI cannot carry (a MIDI-CI version, a number that is not its position) is `Error::Block`; a registration macOS 15.8.2 reports as failed without an error is accepted once the endpoint holds the registered blocks; before macOS 15 the creation is `Error::UmpEndpointUnsupported`. |
//! | `ump_endpoints` | the UMP Endpoints and Function Blocks CoreMIDI reports (macOS 15's `MIDIUMPEndpoint`, Objective-C classes bound through `objc2-core-midi`), as `tutti-ump` values; `UmpEndpointsError::Unsupported` before macOS 15, where the classes do not exist, and `Exception` for an Objective-C exception CoreMIDI raises (as seen when no MIDI server is reachable) |
//! | `UniqueId`, `OsStatus` | CoreMIDI's `kMIDIPropertyUniqueID` and the `OSStatus` of a failed call |
//! | `SharedClient` | a CoreMIDI client: `SharedClient::new` makes one `MIDIClientCreate` call (a failure is `Error::Call` with the status; CoreMIDI fails it while its server exits, and nothing here tries again) and delivers each `Notification` to its closure, on the run loop of the thread that created the process's first client. `panicked()` counts the closure's contained panics. The client is never disposed. The virtual endpoints and ports are created on it |
//! | `Notification`, `changes_devices` | a client notification by its `messageID`, and whether it changes the device list |
//! | `sources`, `destinations`, `find_source`, `find_destination`, `Endpoint`, `Source`, `Destination`, `EndpointKind` | the sources (`Endpoint<Source>`) and destinations (`Endpoint<Destination>`) CoreMIDI lists now, each owning its object reference privately with its `UniqueId` read from that same object, its name and its protocol; `find_*` takes one by `UniqueId` and checks the object's type and id (`FindError`), so a list that shifted fails and never yields another device |
//! | `InputPort` | a native-UMP input port connected to an `Endpoint<Source>` on the `SharedClient`: it makes a state for each delivered list and hands its callback that state with each UMP message of each packet with its time as an `Option<Duration>` since the host clock's origin, as `UmpDestination` does, counts a truncated tail it drops, and disconnects on drop |
//! | `OutputPort` | an output port on the `SharedClient` that sends a list of `(Option<Duration>, Ump)` to an `Endpoint<Destination>` in one event list in a `tutti_ump::Protocol`; `None` is delivery now, a time is held until then, and a packet that does not fit the list is `Error::EventListFull` |
//! | `run_notifications` | runs the calling thread's run loop (`CFRunLoopRun`), which is where the client created on that thread receives its notifications; it returns at once when the loop has no source |
//! | `Timebase`, `host_ticks` | the Mach host clock CoreMIDI timestamps its packets with, and the ratio from its ticks to nanoseconds |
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

// The OS-free checks and decisions: one seam, since only `os` uses them off tests.
#[cfg(any(target_os = "macos", test))]
// Off macOS only the tests reach them: the `os` half that uses and exports them is absent.
#[cfg_attr(not(target_os = "macos"), allow(dead_code, unreachable_pub))]
mod checks;

// The one platform seam: the macOS half, or nothing.
#[cfg(target_os = "macos")]
mod os;
#[cfg(target_os = "macos")]
pub use os::*;
