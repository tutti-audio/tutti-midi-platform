//! Safe bindings to Windows MIDI Services, the `Windows.Devices.Midi2` WinRT API: listing
//! MIDI endpoints, reporting their arrivals and removals, and sending and receiving UMP through a
//! connection, also as a virtual device that other apps connect to.
//!
//! The crate is empty off Windows, except for the parts that make no OS call: the timestamp
//! arithmetic (`TimestampFrequency`) and the reading of an endpoint's Endpoint Info and
//! Function Block Info numbers. Every `unsafe` call into the API is inside the crate, behind
//! safe handles; the bindings are generated from the API's metadata.
//!
//! # Units
//!
//! A message is a `tutti_ump::Ump`: the service carries UMP words as they are. A time is the
//! service's own tick, `QueryPerformanceCounter`'s, whose rate is
//! `Session::timestamp_frequency` and which `TimestampFrequency` converts to and from a
//! `Duration`. Pairing them with another clock is the caller's.
//!
//! # Threads
//!
//! The crate starts no thread. The API calls back on a thread it owns: the message handler of a
//! `Connection` ("a thread to process messages", in Microsoft's words, one per connection) and
//! the change handler of an `EndpointDeviceMonitor` each run one call at a time, because the API
//! waits for a handler to finish before it calls it again. Which thread a call runs on is the
//! API's to choose and may differ from one call to the next. A `Session`, a `Connection` and an
//! `EndpointDeviceMonitor` are `Send` and `Sync`, as are the value types and the `Error`.
//!
//! The first call into the API on a thread that has not initialised COM joins the process's
//! multithreaded apartment (`windows-core` calls `CoIncrementMTAUsage`).
//!
//! # What is here
//!
//! - `ensure_service_available` starts the MIDI service if it is stopped and says whether it
//!   is running.
//! - `endpoints` lists the endpoints the service reports that match
//!   `MidiEndpointDeviceInformationFilters`, and `endpoint` looks one up by its id, as
//!   `Endpoint`s with what each declares (`EndpointInfo`).
//! - `Session` is the app's session with the service. `Session::connect` opens a
//!   `Connection` to an endpoint, which sends and receives UMP.
//! - `Session::create_virtual_device` creates a `VirtualDevice`, an endpoint that other apps
//!   connect to, from a `VirtualDeviceCreationConfig`.
//! - `EndpointDeviceMonitor` reports the endpoints added, removed and updated as
//!   `Notification`s.
//! - `Error` names the cause, and `Operation` the WinRT member that failed.
//!
//! # Examples
//!
//! Opening a connection to the first endpoint, receiving from it and sending a Note On:
//!
//! ```no_run
//! # #[cfg(windows)]
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use tutti_midi_services::{
//!     MidiEndpointDeviceInformationFilters, Session, endpoints, ensure_service_available,
//! };
//! use tutti_ump::Ump;
//!
//! ensure_service_available()?;
//! let session = Session::create("example")?;
//! let filters = MidiEndpointDeviceInformationFilters::AllStandardEndpoints;
//! let Some(endpoint) = endpoints(filters)?.into_iter().next() else {
//!     return Ok(());
//! };
//! let connection = session.connect(&endpoint.id, |message| println!("{message:?}"))?;
//! connection.send(&Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]))?;
//! connection.close()?;
//! session.close()?;
//! # Ok(())
//! # }
//! # #[cfg(not(windows))]
//! # fn main() {}
//! ```
//!
//! # The API's DLL
//!
//! The crate calls the `Windows.Devices.Midi2` runtime classes, which Windows activates from
//! `Windows.Devices.Midi2.dll`. A Windows build that has the API in-box supplies it; on any
//! other the app ships the DLL beside its executable (the `Windows.Devices.Midi2` NuGet package
//! puts it there), because the runtime finds it only in the application's directory and the
//! system directories, never on `PATH`. Microsoft's `MidiApi.IsSystemProvided` page says it
//! "Returns true when your app is using the copy of the API that comes with Windows, in the
//! Windows system folder. Returns false when it's using its own copy, such as the one the
//! Windows.Devices.Midi2 NuGet package puts next to your app." A call without either fails with
//! `Error::ApiMissing`.
//!
//! No initialization call stands in for the copy at this API version: the C++ sample of
//! Microsoft's repository (`samples/cpp-winrt/basics`, against `Windows.Devices.Midi2`
//! 0.99.111-preview.17) calls only `init_apartment` and `MidiApi::EnsureServiceAvailable`, the
//! installed runtime's DLL (in `Windows MIDI Services\Tools`) has no initializer class, and
//! `MidiDesktopAppSdkInitializer.InitializeSdkRuntime` is of the 1.0 packages'
//! `Microsoft.Windows.Devices.Midi2` namespace, a different API.
//!
//! # Features
//!
//! - `services-tests`: the test suites that open the diagnostic loopback endpoints. They need
//!   the MIDI service running and `Windows.Devices.Midi2.dll` beside the test binaries. Off by
//!   default.
// Every `unsafe` block says why it is sound, and every `unsafe fn` what it
// asks of its caller.
#![deny(clippy::undocumented_unsafe_blocks, clippy::missing_safety_doc)]
#![warn(unsafe_op_in_unsafe_fn)]

#[cfg(not(target_has_atomic = "64"))]
compile_error!(
    "tutti-midi-services needs native 64-bit atomics: it counts what its Windows MIDI \
     Services threads lose. The pure form of MIDI is tutti-midi-spec, whose messages and \
     machines need no atomics."
);

// The generated bindings of `Windows.Devices.Midi2`.
#[cfg(windows)]
#[allow(
    unreachable_pub,
    missing_docs,
    missing_debug_implementations,
    clippy::all,
    clippy::undocumented_unsafe_blocks,
    clippy::missing_safety_doc,
    reason = "generated by windows-bindgen"
)]
mod sys;

#[cfg(windows)]
mod call;
#[cfg(windows)]
mod client;
// The OS-free parts of these two build on every target, for their tests; off Windows only
// the tests reach them.
#[cfg_attr(not(windows), allow(dead_code, unreachable_pub))]
mod clock;
#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code, unreachable_pub))]
mod endpoint_info;
#[cfg(windows)]
mod error;
#[cfg(windows)]
mod input;
#[cfg(windows)]
mod notification;
#[cfg(windows)]
mod ports;
#[cfg(any(windows, test))]
#[cfg_attr(not(windows), allow(dead_code, unreachable_pub))]
mod transmission;
#[cfg(windows)]
mod virtual_device;

#[cfg(windows)]
pub use client::{ConnectionBuilder, Session, ensure_service_available};
#[cfg(windows)]
pub use clock::TimestampFrequency;
#[cfg(windows)]
pub use endpoint_info::{
    EndpointInfo, GroupTerminalBlock, GroupTerminalBlockDirection, GroupTerminalBlockProtocol,
};
#[cfg(windows)]
pub use error::{Error, Operation};
#[cfg(windows)]
pub use input::{Connection, ConnectionSettings, EndpointDeviceEvent, Message};
#[cfg(windows)]
pub use notification::{EndpointDeviceMonitor, Notification};
#[cfg(windows)]
pub use ports::{Endpoint, endpoint, endpoints};
#[cfg(windows)]
pub use sys::Windows::Devices::Midi2::Enumeration::MidiEndpointDeviceInformationFilters;
#[cfg(windows)]
pub use virtual_device::{VirtualDevice, VirtualDeviceCreationConfig};

// The README's example compiles where the crate has its API.
#[cfg(all(doctest, windows))]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn send_sync<T: Send + Sync>() {}

    /// The handles are agile WinRT objects, so they move between threads and are shared; so
    /// is every value type and the error.
    #[test]
    fn handles_and_values_are_send_and_sync() {
        send_sync::<Session>();
        send_sync::<Connection>();
        send_sync::<EndpointDeviceMonitor>();
        send_sync::<VirtualDevice>();
        send_sync::<Endpoint>();
        send_sync::<EndpointInfo>();
        send_sync::<GroupTerminalBlock>();
        send_sync::<Notification>();
        send_sync::<Message>();
        send_sync::<Error>();
        send_sync::<Operation>();
    }
}
