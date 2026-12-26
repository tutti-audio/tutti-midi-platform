//! Safe bindings to winmm, the Windows Multimedia MIDI functions (`midiIn*` and `midiOut*`).
//!
//! Most programs want
//! [`tutti-midi-os`](https://github.com/tutti-audio/tutti-midi/tree/main/crates/tutti-midi-os)
//! instead: one API on Linux, macOS, Windows and the web, which also picks between this and
//! Windows MIDI Services. Use this crate when you write for Windows only and MIDI 1.0 is enough.
//! For MIDI 2.0 on Windows, see `tutti-midi-services` in the same repository.
//!
//! With it you can list the MIDI ports, read what a keyboard plays and send notes and System
//! Exclusive messages.
//!
//! # Quick start
//!
//! This prints what the first input port receives for ten seconds:
//!
//! ```no_run
//! # #[cfg(windows)]
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! use std::{thread, time::Duration};
//! use tutti_winmm::{Event, Input, InputPort, ports};
//!
//! let ports: Vec<InputPort> = ports();
//! let Some(port) = ports.first() else {
//!     return Ok(());
//! };
//! println!("opening {}", port.name());
//!
//! // The closure runs on winmm's thread, once per message.
//! let mut input = Input::open(port, |event: Event<'_>| println!("{event:?}"))?;
//! input.start()?;
//! thread::sleep(Duration::from_secs(10));
//! // Waits up to two seconds for the driver to let go.
//! input.close(Duration::from_secs(2))?;
//! # Ok(())
//! # }
//! # #[cfg(not(windows))]
//! # fn main() {}
//! ```
//!
//! This sends a note to the first output port:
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
//! // Middle C, velocity 100, on the first channel.
//! let channel = MidiChannel::new(0).unwrap();
//! let note = NoteNumber::new(60).unwrap();
//! output.send_channel_voice(channel, &Message::note_on(note, U7::new(100).unwrap()))?;
//! output.close()?;
//! # Ok(())
//! # }
//! # #[cfg(not(windows))]
//! # fn main() {}
//! ```
//!
//! # Which item do you need?
//!
//! **To find a port**, call `ports`. It returns `InputPort`s or `OutputPort`s, each with its
//! name and what the driver reports of it (`Caps`).
//!
//! **To receive**, open an `Input` and `start` it. Your closure gets each
//! `Event`.
//!
//! **To send**, open an `Output`.
//!
//! A failure is an `Error`, which names the Windows function and its code.
//!
//! # Ports that move
//!
//! winmm opens a port by its position in a list, and the list shifts when a device is plugged in
//! or out. A listed `Port` therefore remembers its device, and opening it fails with
//! `Error::PortMoved` if another is there now. List again then. To find the same device later,
//! store `Port::interface`.
//!
//! # Threads
//!
//! winmm calls an input's closure on a thread of its own. **The closure must not call winmm
//! or any other multimedia function**: Microsoft's `MidiInProc` page says that can deadlock.
//! Send what you receive to another thread.
//!
//! Each `Input` also starts one worker thread, which gives buffers back to winmm, and closing
//! or dropping the input ends it. An `Output` starts none. Both may move between threads (`Send`) but are not shared (not `Sync`). Ports,
//! `Caps`, events and `Error` may be shared.
//!
//! # Units
//!
//! Messages are `tutti_midi1` types. An `Event`'s `timestamp` is the
//! `Duration` since the input started. winmm counts it in a 32-bit number
//! of milliseconds that wraps after 49.7 days, and the crate counts the wraps.
//!
//! # Platform support
//!
//! Windows only, with native 64-bit atomics. The crate is empty on other systems.
//!
//! # Crate features
//!
//! Both are off by default and only add tests:
//!
//! - `synth-tests`: opens the GS Wavetable Synth, which needs an audio device.
//! - `loopback-tests`: makes a Windows MIDI Services loopback pair with the `midi` tool, which
//!   needs the service running.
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
