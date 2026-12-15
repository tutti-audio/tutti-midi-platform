#![doc = include_str!("../README.md")]
//! Safe bindings to the Windows Multimedia MIDI functions (winmm). Every `unsafe`
//! call into winmm lives here, behind safe handles; the code above is free of
//! `unsafe` and holds the logic (enumeration identity, SysEx reassembly, timestamp
//! placement).
//!
//! The crate starts one thread, on each `Input`: the worker that gives buffers
//! back to winmm, which its callback may not do. winmm calls the open input's
//! callback on a thread of its own; an output has no callback.
//!
//! Units are winmm's own: a short message is a `DWORD` (status byte first, low
//! byte first), a timestamp is milliseconds since the input started in a `u32` that
//! wraps after 49.7 days, a port is a device index.
//!
//! The crate is empty off Windows, except the parts with no OS call, which are
//! tested on every target: `lifetime` (the open-callback-close protocol, also
//! modelled under loom), `clock` (the timestamp's wrap), and the packing of a short
//! message in `input` and `output`. Each file holds one concept, with its winmm
//! calls behind `cfg(windows)`: `ports`, `input`, `output`, `clock`, `error`.
//!
//! ## What is here
//!
//! | | |
//! |---|---|
//! | `ports::<Input>()`, `ports::<Output>()`, `Port`, `InputPort`, `OutputPort` | the ports winmm lists now, each owning its list position privately, with what the driver reports of it, the device interface path that names it across a replug, and its friendly name (which the ports of one multi-port device share, so the caller tells them apart by the driver's name) |
//! | `Input` | an open input (`HMIDIIN`), opened from an `InputPort`: short messages (`Event::ChannelVoice` and `Event::System`, in `tutti_midi1`'s types), SysEx buffers, and the driver's notices of an invalid short message (`Event::Error`, `MIM_ERROR`, also an unparsable `MIM_DATA` word) and an invalid or incomplete SysEx message (`Event::LongError`, `MIM_LONGERROR`) delivered to a closure on the driver's thread, each with its time since the input started; a panic of the closure is contained and ends the delivery (`panicked`). `close(self) -> Result<(), Error>` is std's `File` shape: it resets, closes the port and waits up to two seconds (each for the worker thread, the callbacks inside, then for the driver's `MIM_CLOSE`) for the driver to confirm, and names a failure (`CloseInHandler`, `HandlerBusy`, `WorkerBusy`, `CloseNotConfirmed`, or `Os` with `midiInClose`'s code), leaking the state to stay sound when the driver may still hold it. `Drop` resets and closes without waiting, and leaks only a state a callback is still inside or the driver has not yet confirmed |
//! | `Error`, `Operation` | one error: the winmm or Win32 function that failed (`Operation`, named as winmm names it) and its code (`raw_os_error`, an `MMRESULT` or a `GetLastError` value cast to `i32` as std does), plus the two checks the binding makes itself: a listed port whose position now holds another device (`PortMoved`), a SysEx message too long for a buffer (`TooLong`), and the ways an input's `close` ends without closing (`CloseInHandler`, `HandlerBusy`, `WorkerBusy`, `CloseNotConfirmed`) |
//! | `Output` | an open output (`HMIDIOUT`), opened from an `OutputPort`: a channel voice or system message sent as a short message (`send_channel_voice`, `send_system`), or a System Exclusive payload (`&[U7]`) queued whole between `0xF0` and `0xF7` (`long`; `free_long` says when the driver has given it back, and the output's raw handle is the event the driver sets as each buffer finishes). `close(self) -> Result<(), Error>` resets (`midiOutReset`) and closes (`midiOutClose`) the port and names the first failure; `Drop` does the same without a result |
//!
//! Each `unsafe` block carries one `// SAFETY:` argument where it is introduced;
//! `undocumented_unsafe_blocks` and `missing_safety_doc` are denied.
//!
//! ## Features
//!
//! - `synth-tests`: the suite that opens the GS Wavetable Synth. It needs an
//!   audio endpoint, which a machine with no sound hardware gets from a virtual
//!   audio driver. Off by default.
// Every `unsafe` block says why it is sound, and every `unsafe fn` what it
// asks of its caller.
#![deny(clippy::undocumented_unsafe_blocks, clippy::missing_safety_doc)]
#![warn(unsafe_op_in_unsafe_fn)]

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
pub use input::{Event, Input};
#[cfg(windows)]
pub use output::Output;
#[cfg(windows)]
pub use ports::{Caps, InputPort, OutputPort, Port, PortKind, ports};
