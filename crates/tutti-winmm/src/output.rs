//! An open winmm output, and the packing of a short message into winmm's `DWORD`.
//!
//! winmm packs a short message into a `DWORD`: the status byte, then its data
//! bytes, low byte first, the unused bytes zero (Microsoft's `midiOutShortMsg`
//! page).

use tutti_midi1::data_format::Bytes;
use tutti_midi1::{MidiChannel, channel_voice, system};

/// The packed short message of a channel voice `message` on `channel`.
pub(crate) fn pack_channel_voice(channel: MidiChannel, message: &channel_voice::Message) -> u32 {
    to_short_message(message.to_bytes(channel))
}

/// The packed short message of a system `message`.
pub(crate) fn pack_system(message: &system::Message) -> u32 {
    to_short_message(message.to_bytes())
}

/// The message's MIDI 1.0 bytes, low byte first, the rest of the word zero.
fn to_short_message(bytes: Bytes) -> u32 {
    let [status, d1, d2] = bytes.padded();
    u32::from_le_bytes([status, d1, d2, 0])
}

#[cfg(windows)]
pub use call::{Output, OutputPort};

#[cfg(windows)]
mod call {
    use std::os::windows::io::BorrowedHandle;

    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Media::Audio::{
        CALLBACK_EVENT, HMIDIOUT, MIDIERR_STILLPLAYING, MIDIHDR, midiOutClose, midiOutLongMsg,
        midiOutOpen, midiOutPrepareHeader, midiOutReset, midiOutShortMsg, midiOutUnprepareHeader,
    };

    use windows_sys::Win32::System::Threading::CreateEventW;

    use tutti_midi1::data_format::system_exclusive;
    use tutti_midi1::{MidiChannel, channel_voice, system};
    use tutti_ump::sysex7::Payload;

    use super::{pack_channel_voice, pack_system};
    use crate::error::{Error, Operation, check, last_os_error_of};
    use crate::ports::{Caps, Direction, Port, interface, output_caps, sealed::Sealed};
    use windows_sys::Win32::Media::Audio::{midiOutGetNumDevs, midiOutMessage};

    /// A listed output port.
    pub type OutputPort = Port<Output>;

    impl Direction for Output {}

    impl Sealed for Output {
        const OPEN: Operation = Operation::MidiOutOpen;

        fn count() -> u32 {
            // SAFETY: takes no arguments and touches no memory of ours.
            unsafe { midiOutGetNumDevs() }
        }

        fn caps(index: u32) -> Result<Caps, Error> {
            output_caps(index)
        }

        fn interface(index: u32) -> Option<String> {
            interface(|message, dw1, dw2| {
                // SAFETY: as for `Input`: `dw1` and `dw2` are the pointer and the
                // byte count `interface` builds for `message`.
                unsafe {
                    midiOutMessage(
                        std::ptr::without_provenance_mut(index as usize),
                        message,
                        dw1,
                        dw2,
                    )
                }
            })
        }
    }

    /// An open MIDI output (winmm's `HMIDIOUT`).
    ///
    /// [`open`](Self::open) it, then send short messages or System Exclusive ones.
    /// [`close`](Self::close) silences and closes the port and reports a failure. Dropping does the
    /// same and reports nothing.
    ///
    /// If the driver does not give a SysEx buffer back (see [`send_sysex`](Self::send_sysex)), the
    /// port is silenced and left open.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_midi1::system::{Message, RealTime};
    /// use tutti_winmm::{Error, Output, OutputPort};
    ///
    /// fn start_the_drum_machine(port: &OutputPort) -> Result<(), Error> {
    ///     let mut output = Output::open(port)?;
    ///     output.send_system(&Message::RealTime(RealTime::Start))?;
    ///     output.close()
    /// }
    /// ```
    #[must_use = "dropping an output closes the port"]
    pub struct Output {
        handle: HMIDIOUT,
        /// The auto-reset event the driver sets when it finishes a buffer
        /// (`CALLBACK_EVENT`): [`done_event`](Self::done_event) lends it to a caller that waits for a SysEx message. Closed after the port,
        /// and never when the port is left open, because the driver may still set it.
        done: HANDLE,
        /// The System Exclusive message the driver has not yet returned.
        pending: Option<Pending>,
        /// The code of the `midiOutUnprepareHeader` that left a SysEx header and its
        /// bytes with the driver for good: the port is then reset on drop but never
        /// closed.
        leaked: Option<u32>,
    }

    const HEADER_SIZE: u32 = size_of::<MIDIHDR>() as u32;

    /// A queued System Exclusive message: the header and its bytes, raw while the
    /// driver may own them.
    #[derive(Clone, Copy)]
    struct Pending {
        header: *mut MIDIHDR,
        data: *mut [u8],
    }

    impl Pending {
        /// Frees the header and the bytes.
        ///
        /// # Safety
        ///
        /// The driver holds neither (an unprepare returned 0), and `self` is the
        /// pair `send_sysex` allocated, freed once.
        unsafe fn free(self) {
            // SAFETY: by the caller's contract, each pointer made by `Box::into_raw`
            // and freed once.
            unsafe {
                drop(Box::from_raw(self.header));
                drop(Box::from_raw(self.data));
            }
        }
    }

    impl std::fmt::Debug for Output {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Output").finish_non_exhaustive()
        }
    }

    // SAFETY: Microsoft's `midiOut*` pages name no thread that an `HMIDIOUT` is tied to,
    // and a Win32 event handle may be used by any thread of the process. The pointers in
    // `pending` are the only owners of their allocations. `Output` is not `Sync`, so it is
    // used from one thread at a time.
    unsafe impl Send for Output {}

    /// An output opened but not yet known to be the listed device: dropping it
    /// closes the port and sends it nothing.
    struct Unverified {
        handle: HMIDIOUT,
        done: HANDLE,
    }

    impl Unverified {
        /// The open output, once the device behind it is confirmed.
        fn into_output(self) -> Output {
            let out = Output {
                handle: self.handle,
                done: self.done,
                pending: None,
                leaked: None,
            };
            std::mem::forget(self);
            out
        }
    }

    impl Drop for Unverified {
        fn drop(&mut self) {
            // SAFETY: the handle is the output just opened, closed once. The event
            // is closed only after a successful close, once, when the driver has no
            // port to set it for; after a failed close the port may still be open and
            // the event is left open.
            unsafe {
                if midiOutClose(self.handle) == 0 {
                    CloseHandle(self.done);
                }
            }
        }
    }

    impl Output {
        /// Opens `port`.
        ///
        /// It checks that the device at the port's position is the listed one, as
        /// [`Input::open`](crate::Input::open) does, and sends nothing to a port it has not confirmed.
        ///
        /// # Errors
        ///
        /// Returns [`Error::PortMoved`] when another device is at the position. Else it returns
        /// `midiOutOpen`'s code (`MMSYSERR_ALLOCATED` when another program has the port,
        /// `MMSYSERR_BADDEVICEID` when it is gone) or the failure to make its event.
        ///
        /// # Platform-specific behavior
        ///
        /// On Windows this calls `midiOutOpen` with `CALLBACK_EVENT`.
        ///
        /// # Examples
        ///
        /// See [`Output`](Self) for an example.
        pub fn open(port: &OutputPort) -> Result<Self, Error> {
            port.verify()?;
            // SAFETY: null security attributes and name; an auto-reset event that
            // starts unsignalled.
            let done = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
            if done.is_null() {
                return Err(last_os_error_of(Operation::CreateEvent));
            }
            let mut handle: HMIDIOUT = std::ptr::null_mut();
            // SAFETY: `handle` is a live out-pointer; `done` is an open event, which
            // `CALLBACK_EVENT` takes as the callback and which outlives the port (it
            // is closed after it, or never).
            let code = unsafe {
                midiOutOpen(
                    &raw mut handle,
                    port.index(),
                    done as usize,
                    0,
                    CALLBACK_EVENT,
                )
            };
            if let Err(e) = check(Operation::MidiOutOpen, code) {
                // SAFETY: the open failed, so no port holds `done`; closed once.
                unsafe { CloseHandle(done) };
                return Err(e);
            }
            // Until confirmed the port is an `Unverified`, which only closes.
            let unverified = Unverified { handle, done };
            port.verify()?;
            Ok(unverified.into_output())
        }

        /// Sends a channel voice `message` (notes, controllers and the like) on `channel`.
        ///
        /// # Errors
        ///
        /// Returns `midiOutShortMsg`'s code.
        ///
        /// # Platform-specific behavior
        ///
        /// On Windows this calls `midiOutShortMsg`, which may block: it "might not return until the
        /// message has been sent to the output device" (Microsoft's `midiOutShortMsg` page).
        ///
        /// # Examples
        ///
        /// Holding middle C for half a second:
        ///
        /// ```no_run
        /// use std::{thread, time::Duration};
        /// use tutti_midi1::channel_voice::{Message, NoteNumber};
        /// use tutti_midi1::{MidiChannel, U7};
        /// use tutti_winmm::{Error, Output};
        ///
        /// fn beep(output: &mut Output) -> Result<(), Error> {
        ///     let channel = MidiChannel::new(0).unwrap();
        ///     let note = NoteNumber::new(60).unwrap();
        ///     let velocity = U7::new(100).unwrap();
        ///     output.send_channel_voice(channel, &Message::note_on(note, velocity))?;
        ///     thread::sleep(Duration::from_millis(500));
        ///     output.send_channel_voice(channel, &Message::note_off(note, velocity))
        /// }
        /// ```
        pub fn send_channel_voice(
            &mut self,
            channel: MidiChannel,
            message: &channel_voice::Message,
        ) -> Result<(), Error> {
            self.send_short(pack_channel_voice(channel, message))
        }

        /// Sends a system message (clock, start, stop and the like).
        ///
        /// System Exclusive goes to [`send_sysex`](Self::send_sysex). The call may block, as
        /// [`send_channel_voice`](Self::send_channel_voice) may.
        ///
        /// # Errors
        ///
        /// Returns `midiOutShortMsg`'s code.
        ///
        /// # Examples
        ///
        /// See [`Output`](Self) for an example.
        pub fn send_system(&mut self, message: &system::Message) -> Result<(), Error> {
            self.send_short(pack_system(message))
        }

        fn send_short(&mut self, packed: u32) -> Result<(), Error> {
            // SAFETY: `handle` is the open output.
            let code = unsafe { midiOutShortMsg(self.handle, packed) };
            check(Operation::MidiOutShortMsg, code)
        }

        /// Queues one System Exclusive message and returns without waiting for it to be sent.
        ///
        /// You give the payload alone: the call adds the `0xF0` and `0xF7` around it. The driver keeps the
        /// bytes until it is done, and only one message can be queued. [`free_long`](Self::free_long)
        /// tells when it is done.
        ///
        /// The call allocates the message and its header, which are freed when the driver returns them.
        ///
        /// # Errors
        ///
        /// Returns [`Error::TooLong`] for a message past `u32::MAX` bytes, the two added ones included,
        /// sending nothing. Returns
        /// `MIDIERR_STILLPLAYING` (an [`Error::Os`]) when the driver still has the previous message,
        /// sending nothing. Otherwise it returns the call that failed.
        ///
        /// If the driver then keeps a buffer (an unprepare fails with another code), it stays allocated
        /// for good, and the port is reset on drop but never closed.
        ///
        /// # Platform-specific behavior
        ///
        /// On Windows this calls `midiOutPrepareHeader` and `midiOutLongMsg`.
        ///
        /// # Examples
        ///
        /// See [`done_event`](Self::done_event) for an example of sending and waiting.
        pub fn send_sysex(&mut self, payload: Payload<'_>) -> Result<(), Error> {
            let message: Vec<u8> = system_exclusive(payload.bytes()).collect();
            let length = u32::try_from(message.len()).map_err(|source| Error::TooLong {
                len: message.len(),
                source,
            })?;
            if !self.free_long()? {
                return Err(Error::Os {
                    operation: Operation::MidiOutUnprepareHeader,
                    code: MIDIERR_STILLPLAYING as i32,
                });
            }
            // The bytes and the header are raw allocations while the driver may own
            // them; they are rebuilt as boxes, and freed, only once it is done.
            let data: *mut [u8] = Box::into_raw(message.into_boxed_slice());
            let header: *mut MIDIHDR = Box::into_raw(Box::new(MIDIHDR {
                lpData: data.cast::<u8>(),
                dwBufferLength: length,
                ..MIDIHDR::default()
            }));
            let pending = Pending { header, data };
            // SAFETY: `header` is a live header whose `lpData` is a live buffer of
            // `dwBufferLength` bytes, both allocated above and not freed before the
            // driver is done with them.
            let prepared = check(Operation::MidiOutPrepareHeader, unsafe {
                midiOutPrepareHeader(self.handle, header, HEADER_SIZE)
            });
            let sent = prepared.and_then(|()| {
                // SAFETY: the header is prepared and stays allocated until it is
                // unprepared.
                check(Operation::MidiOutLongMsg, unsafe {
                    midiOutLongMsg(self.handle, header, HEADER_SIZE)
                })
            });
            if sent.is_ok() {
                self.pending = Some(pending);
                return Ok(());
            }
            // The send failed: the driver holds nothing unless the unprepare says
            // otherwise (it accepts a header whose preparation failed).
            // SAFETY: `header` is the header allocated above.
            let code = unsafe { midiOutUnprepareHeader(self.handle, header, HEADER_SIZE) };
            if code == 0 {
                // SAFETY: the unprepare returned 0, so the driver holds neither.
                unsafe { pending.free() };
            } else {
                // The driver may still read the header and the bytes: they are
                // never freed.
                self.leaked = Some(code);
            }
            sent
        }

        /// Returns `true` when the driver has finished with the queued SysEx message, and frees it.
        ///
        /// It is `false` while the driver still sends it, and `true` when none is queued.
        ///
        /// # Errors
        ///
        /// Returns `midiOutUnprepareHeader`'s failure, other than `MIDIERR_STILLPLAYING`. The message then
        /// stays allocated for good and the port is never closed.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_winmm::{Error, Output};
        ///
        /// fn ready_for_the_next(output: &mut Output) -> Result<bool, Error> {
        ///     output.free_long()
        /// }
        /// ```
        pub fn free_long(&mut self) -> Result<bool, Error> {
            let Some(pending) = self.pending else {
                return Ok(true);
            };
            // SAFETY: `pending` is the header prepared by the last send, with its
            // bytes, still allocated.
            let code = unsafe { midiOutUnprepareHeader(self.handle, pending.header, HEADER_SIZE) };
            match code {
                0 => {
                    self.pending = None;
                    // SAFETY: the unprepare returned 0, so the driver holds
                    // neither allocation.
                    unsafe { pending.free() };
                    Ok(true)
                }
                MIDIERR_STILLPLAYING => Ok(false),
                other => {
                    // The driver may still read the header and the bytes: they are
                    // never freed.
                    self.pending = None;
                    self.leaked = Some(other);
                    check(Operation::MidiOutUnprepareHeader, other).map(|()| false)
                }
            }
        }
    }

    impl Output {
        /// Returns the event that the driver sets each time it finishes a buffer (`CALLBACK_EVENT`).
        ///
        /// Wait on it instead of polling [`free_long`](Output::free_long) in a loop. It is an event, not
        /// the device handle: no winmm call takes it. It stays valid until the output is dropped.
        ///
        /// # Examples
        ///
        /// Sending a SysEx message and waiting for it:
        ///
        /// ```no_run
        /// use std::os::windows::io::AsRawHandle;
        /// use tutti_ump::sysex7::Payload;
        /// use tutti_winmm::{Error, Output};
        /// use windows_sys::Win32::System::Threading::WaitForSingleObject;
        ///
        /// fn send_and_wait(output: &mut Output, payload: Payload<'_>) -> Result<(), Error> {
        ///     output.send_sysex(payload)?;
        ///     while !output.free_long()? {
        ///         let event = output.done_event().as_raw_handle();
        ///         // SAFETY: `output` owns the event and is borrowed until the wait returns, so the
        ///         // handle is not closed during the wait.
        ///         unsafe { WaitForSingleObject(event, 100) };
        ///     }
        ///     Ok(())
        /// }
        /// ```
        #[must_use]
        pub fn done_event(&self) -> BorrowedHandle<'_> {
            // SAFETY: `done` is an open event that this output owns and closes only
            // when it is dropped, which the borrow outlives.
            unsafe { BorrowedHandle::borrow_raw(self.done) }
        }
    }

    impl Output {
        /// Silences and closes the port, and reports what went wrong.
        ///
        /// It does not wait for the driver. A drop does the same and reports nothing.
        ///
        /// Each step is tried even when an earlier one failed. The `Output` is gone either way, and a port
        /// whose close fails stays open for the life of the process.
        ///
        /// # Errors
        ///
        /// Returns the first failure of `midiOutReset`, `midiOutUnprepareHeader` (the SysEx message then
        /// stays allocated and the port open) or `midiOutClose`.
        ///
        /// # Platform-specific behavior
        ///
        /// On Windows this calls `midiOutReset`, which returns a queued SysEx message, frees that message
        /// and calls `midiOutClose`. Microsoft's `midiOutClose` page says a close fails while long
        /// messages have not been returned.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_winmm::{Error, Output, OutputPort};
        ///
        /// fn open_and_close(port: &OutputPort) -> Result<(), Error> {
        ///     let output = Output::open(port)?;
        ///     output.close()
        /// }
        /// ```
        pub fn close(self) -> Result<(), Error> {
            // `finish` is all `Drop` does, so the drop is skipped.
            let mut output = std::mem::ManuallyDrop::new(self);
            output.finish()
        }

        /// Resets, frees the queued SysEx message and closes the port.
        fn finish(&mut self) -> Result<(), Error> {
            // SAFETY: `handle` is the open output, reset (all notes off); the reset
            // returns every buffer the driver holds.
            let first = check(Operation::MidiOutReset, unsafe {
                midiOutReset(self.handle)
            });
            if let Some(pending) = self.pending.take() {
                // SAFETY: `pending` is the header prepared by the last send, with
                // its bytes, still allocated.
                let code =
                    unsafe { midiOutUnprepareHeader(self.handle, pending.header, HEADER_SIZE) };
                if code == 0 {
                    // SAFETY: the unprepare returned 0, so the driver holds neither
                    // allocation.
                    unsafe { pending.free() };
                } else {
                    self.leaked = Some(code);
                }
            }
            if let Some(code) = self.leaked {
                // The driver may still hold a header that a send leaked; the port
                // stays open so that header is never closed under it.
                return first.and(check(Operation::MidiOutUnprepareHeader, code));
            }
            // SAFETY: `handle` is the open output, closed once. The event is closed
            // only after a successful close, once, when the driver has no port to set
            // it for; after a failed close the port may still be open and the event
            // is left open.
            let code = unsafe { midiOutClose(self.handle) };
            if code == 0 {
                // SAFETY: the port is closed, so the driver has nothing to set the
                // event for; closed once.
                unsafe { CloseHandle(self.done) };
            }
            first.and(check(Operation::MidiOutClose, code))
        }
    }

    impl Drop for Output {
        /// Resets, frees the queued message and closes the port without waiting; a
        /// failure has nowhere to go, so a port that stays open stays. Use
        /// [`close`](Self::close) to learn of one.
        fn drop(&mut self) {
            let _ = self.finish();
        }
    }
}
