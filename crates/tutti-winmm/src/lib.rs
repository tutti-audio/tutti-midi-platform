//! Safe bindings to the Windows Multimedia MIDI functions (`midiIn*` and `midiOut*`, in
//! `winmm.dll`): listing MIDI ports and reading and writing MIDI 1.0 messages through them.
//!
//! The crate is empty off Windows, except for the parts that make no OS call. Every `unsafe`
//! call into winmm is inside the crate, behind safe handles.
//!
//! # Units
//!
//! A message crosses the crate as a `tutti_midi1` type. winmm's own forms stay inside: a short
//! message is a `DWORD` with the status byte in the low byte, a port is a device index, and a
//! timestamp is the `DWORD` of milliseconds since [`midiInStart`] that wraps after 49.7 days. An
//! `Event`'s `timestamp` is that time as a [`Duration`](std::time::Duration), with the wraps counted.
//!
//! # Threads
//!
//! winmm calls an open input's callback on a thread of its own, and `Input` runs its handler
//! there: the handler may call no winmm function (`MIDIINPROC`: "Applications should not call any
//! multimedia functions from inside the callback function, as doing so can cause a deadlock"). Each
//! `Input` also starts one worker thread, which gives its buffers back to winmm with
//! `midiInAddBuffer`, a call the callback may not make; `Input::close` and dropping the input
//! end it. An `Output` has no callback and starts no thread. An `Input` and an `Output` are `Send`
//! and not `Sync`: one thread uses each at a time. A listed port, its `Caps`, an `Event` and the
//! `Error` are `Send` and `Sync`.
//!
//! # What is here
//!
//! - `ports` lists the ports winmm reports now, as `InputPort`s or `OutputPort`s, each
//!   with the driver's `Caps`, its device interface path, which names the device across a
//!   replug, and its friendly name.
//! - `Input` is an open input (`HMIDIIN`). Once `Input::start` is called it delivers short messages, System Exclusive
//!   buffers and the driver's notices of invalid messages to a closure, each as an `Event`.
//! - `Output` is an open output (`HMIDIOUT`). It sends short messages and whole System
//!   Exclusive messages.
//! - `Error` names the winmm or Win32 function that failed (`Operation`) and its code.
//!
//! # Examples
//!
//! Listing the input ports and printing what the first one receives:
//!
//! ```no_run
//! # #[cfg(windows)]
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use tutti_winmm::{Event, Input, InputPort, ports};
//!
//! let ports: Vec<InputPort> = ports();
//! let Some(port) = ports.first() else {
//!     return Ok(());
//! };
//! println!("opening {}", port.name());
//! let mut input = Input::open(port, |event: Event<'_>| println!("{event:?}"))?;
//! input.start()?;
//! std::thread::sleep(std::time::Duration::from_secs(10));
//! input.close(std::time::Duration::from_secs(2))?;
//! # Ok(())
//! # }
//! # #[cfg(not(windows))]
//! # fn main() {}
//! ```
//!
//! Sending a note to the first output port:
//!
//! ```no_run
//! # #[cfg(windows)]
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use tutti_midi1::channel_voice::{Message, NoteNumber};
//! use tutti_midi1::{MidiChannel, U7};
//! use tutti_winmm::{Output, OutputPort, ports};
//!
//! let ports: Vec<OutputPort> = ports();
//! let Some(port) = ports.first() else {
//!     return Ok(());
//! };
//! let mut output = Output::open(port)?;
//! let channel = MidiChannel::new(1).unwrap();
//! let note = NoteNumber::new(60).unwrap();
//! output.send_channel_voice(channel, &Message::note_on(note, U7::new(100).unwrap()))?;
//! output.close()?;
//! # Ok(())
//! # }
//! # #[cfg(not(windows))]
//! # fn main() {}
//! ```
//!
//! # Features
//!
//! - `synth-tests`: the test suite that opens the GS Wavetable Synth, which needs an audio
//!   endpoint. Off by default.
//! - `loopback-tests`: the test suite that creates a Windows MIDI Services loopback pair with
//!   the service's `midi` tool and opens it through winmm. It needs the service running. Off
//!   by default.
//!
//! [`midiInStart`]: https://learn.microsoft.com/en-us/windows/win32/api/mmeapi/nf-mmeapi-midiinstart
// Every `unsafe` block says why it is sound, and every `unsafe fn` what it
// asks of its caller.
#![deny(clippy::undocumented_unsafe_blocks, clippy::missing_safety_doc)]
#![warn(unsafe_op_in_unsafe_fn)]

#[cfg(not(target_has_atomic = "64"))]
compile_error!(
    "tutti-winmm needs native 64-bit atomics: it counts what the winmm callbacks lose. \
     The pure form of MIDI is tutti-midi-spec, whose messages and machines need no \
     atomics."
);

// The open-callback-close protocol: no OS call, tested and modelled everywhere.
#[cfg(any(windows, test))]
mod lifetime;

// The wrap of winmm's timestamp: no OS call, tested everywhere.
#[cfg(any(windows, test))]
mod clock;

// Each of these holds an OS-free part, tested everywhere, and the winmm calls
// behind `cfg(windows)` in the same file.
#[cfg(any(windows, test))]
mod input;
#[cfg(any(windows, test))]
mod output;

#[cfg(windows)]
mod error;
#[cfg(windows)]
mod ports;

#[cfg(windows)]
pub use error::{Error, Operation};
#[cfg(windows)]
pub use input::{Event, Input, InputPort};
#[cfg(windows)]
pub use output::{Output, OutputPort};
#[cfg(windows)]
pub use ports::{Caps, Direction, Port, Support, Technology, ports};

// The README's example compiles where the crate has its API.
#[cfg(all(doctest, windows))]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    fn send<T: Send>() {}
    fn send_sync<T: Send + Sync>() {}

    /// An open port moves between threads and is not shared; a listed port, its
    /// description, an event and the error are shared freely.
    #[test]
    fn handles_are_send_and_values_are_send_and_sync() {
        send::<Input>();
        send::<Output>();
        send_sync::<InputPort>();
        send_sync::<OutputPort>();
        send_sync::<Caps>();
        send_sync::<Event<'static>>();
        send_sync::<Error>();
        send_sync::<Operation>();
    }
}
