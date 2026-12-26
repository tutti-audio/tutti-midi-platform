//! The error every call here returns.

use windows_sys::Win32::Media::Audio::midiOutGetErrorTextW;
use windows_sys::Win32::Media::{MMSYSERR_ALLOCATED, MMSYSERR_BADDEVICEID, MMSYSERR_NOERROR};

/// The winmm or Win32 function that failed.
///
/// A `midi*` function's code is an `MMRESULT` (`MMSYSERR_*` and `MIDIERR_*`). The others' code is
/// `GetLastError`'s.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Operation {
    /// `midiInOpen`.
    MidiInOpen,
    /// `midiInPrepareHeader`.
    MidiInPrepareHeader,
    /// `midiInAddBuffer`.
    MidiInAddBuffer,
    /// `midiInStart`.
    MidiInStart,
    /// `midiInReset`.
    MidiInReset,
    /// `midiInUnprepareHeader`.
    MidiInUnprepareHeader,
    /// `midiInClose`.
    MidiInClose,
    /// `midiInGetDevCaps`.
    MidiInGetDevCaps,
    /// `midiOutOpen`.
    MidiOutOpen,
    /// `midiOutShortMsg`.
    MidiOutShortMsg,
    /// `midiOutLongMsg`.
    MidiOutLongMsg,
    /// `midiOutPrepareHeader`.
    MidiOutPrepareHeader,
    /// `midiOutUnprepareHeader`.
    MidiOutUnprepareHeader,
    /// `midiOutReset`.
    MidiOutReset,
    /// `midiOutClose`.
    MidiOutClose,
    /// `midiOutGetDevCaps`.
    MidiOutGetDevCaps,
    /// `CreateEventW`.
    CreateEvent,
    /// `SetEvent`.
    SetEvent,
    /// `WaitForSingleObject`.
    WaitForSingleObject,
}

impl Operation {
    /// Returns the function's name.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_winmm::Operation;
    ///
    /// assert_eq!(Operation::MidiInOpen.name(), "midiInOpen");
    /// assert_eq!(Operation::CreateEvent.to_string(), "CreateEventW");
    /// ```
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::MidiInOpen => "midiInOpen",
            Self::MidiInPrepareHeader => "midiInPrepareHeader",
            Self::MidiInAddBuffer => "midiInAddBuffer",
            Self::MidiInStart => "midiInStart",
            Self::MidiInReset => "midiInReset",
            Self::MidiInUnprepareHeader => "midiInUnprepareHeader",
            Self::MidiInClose => "midiInClose",
            Self::MidiInGetDevCaps => "midiInGetDevCaps",
            Self::MidiOutOpen => "midiOutOpen",
            Self::MidiOutShortMsg => "midiOutShortMsg",
            Self::MidiOutLongMsg => "midiOutLongMsg",
            Self::MidiOutPrepareHeader => "midiOutPrepareHeader",
            Self::MidiOutUnprepareHeader => "midiOutUnprepareHeader",
            Self::MidiOutReset => "midiOutReset",
            Self::MidiOutClose => "midiOutClose",
            Self::MidiOutGetDevCaps => "midiOutGetDevCaps",
            Self::CreateEvent => "CreateEventW",
            Self::SetEvent => "SetEvent",
            Self::WaitForSingleObject => "WaitForSingleObject",
        }
    }

    /// Whether the function's code is an `MMRESULT`, not a `GetLastError` code.
    const fn has_mmresult(self) -> bool {
        !matches!(
            self,
            Self::CreateEvent | Self::SetEvent | Self::WaitForSingleObject
        )
    }
}

impl std::fmt::Display for Operation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// The error of this crate's calls.
///
/// It converts into [`std::io::Error`]. The `GetLastError` code of a Win32 function becomes that
/// OS error. Anything else, an `MMRESULT` included, becomes `ErrorKind::Other`.
///
/// # Examples
///
/// Telling apart a port that another program has from one that is gone:
///
/// ```
/// use tutti_winmm::{Error, Operation};
///
/// // 4 is `MMSYSERR_ALLOCATED`, 2 is `MMSYSERR_BADDEVICEID`.
/// let busy = Error::Os { operation: Operation::MidiInOpen, code: 4 };
/// assert!(busy.is_allocated());
/// assert!(!busy.is_bad_device_id());
///
/// let gone = Error::Os { operation: Operation::MidiInOpen, code: 2 };
/// assert!(gone.is_bad_device_id());
/// ```
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A winmm or Win32 function failed. `code` is what the OS returned, cast
    /// to `i32` as std does for a Windows error: an `MMRESULT` for a `midi*`
    /// function, `GetLastError`'s value for the others. Its text is winmm's
    /// own for an `MMRESULT` and the system's for a Win32 code.
    #[error("winmm error: {operation} failed: {}", error_text(*operation, *code))]
    Os {
        /// The function that failed.
        operation: Operation,
        /// The code it returned.
        code: i32,
    },
    /// The device at a listed port's position is no longer the one listed (or
    /// the driver reports none there): the list shifted between the listing
    /// and the open. The binding checks this itself, before and after the
    /// open, because winmm opens by position.
    #[error("winmm error: the port changed since it was listed ({operation})")]
    PortMoved {
        /// The open that found it: `midiInOpen` or `midiOutOpen`.
        operation: Operation,
    },
    /// [`Input::start`](crate::Input::start) on an input not yet started, after the driver
    /// had closed the port (`Event::Closed`): no call is made on the handle, which may be
    /// reused.
    #[error("winmm error: the driver has closed the port")]
    PortClosed,
    /// The input's worker thread did not start.
    #[error("winmm error: the input's worker thread did not start")]
    Thread(#[source] std::io::Error),
    /// [`Input::close`](crate::Input::close) was called inside the input's own handler, which would wait
    /// for itself.
    #[error("winmm error: an input cannot be closed from inside its own handler")]
    CloseInHandler,
    /// A callback of the input did not return within the close's timeout: the port stays
    /// open and the input's state stays allocated.
    #[error("winmm error: a callback of the input did not return before the close's timeout")]
    HandlerBusy,
    /// The input's worker thread did not end within the close's timeout: the port stays
    /// open and the input's state stays allocated, because the worker may still queue
    /// buffers on the port.
    #[error("winmm error: the input's worker thread did not end before the close's timeout")]
    WorkerBusy,
    /// The port was closed, but the driver sent no `MIM_CLOSE` within the close's
    /// timeout: the driver may still hold the input's buffers, so the state stays
    /// allocated for the life of the process.
    #[error(
        "winmm error: the driver did not confirm the close (MIM_CLOSE) before the close's timeout"
    )]
    CloseNotConfirmed,
    /// A System Exclusive message longer than a buffer winmm takes.
    #[error("winmm error: a message of {len} bytes is too long to send")]
    TooLong {
        /// The message's length in bytes.
        len: usize,
        /// Why the length does not fit.
        #[source]
        source: std::num::TryFromIntError,
    },
}

impl Error {
    /// Returns the system's code for the failure, or `None` for a failure the crate found itself.
    ///
    /// It is an `MMRESULT` or a `GetLastError` value cast to `i32`, and for [`Error::Thread`] the code
    /// of the `io::Error`.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_winmm::{Error, Operation};
    ///
    /// let error = Error::Os { operation: Operation::MidiOutShortMsg, code: 67 };
    /// assert_eq!(error.raw_os_error(), Some(67));
    /// assert_eq!(Error::PortClosed.raw_os_error(), None);
    /// ```
    #[must_use]
    pub fn raw_os_error(&self) -> Option<i32> {
        match self {
            Self::Os { code, .. } => Some(*code),
            Self::Thread(source) => source.raw_os_error(),
            Self::PortMoved { .. }
            | Self::PortClosed
            | Self::CloseInHandler
            | Self::HandlerBusy
            | Self::WorkerBusy
            | Self::CloseNotConfirmed
            | Self::TooLong { .. } => None,
        }
    }

    /// Returns `true` if a `midi*` function answered `MMSYSERR_ALLOCATED`: the device is already
    /// open.
    ///
    /// See [`Error`] for an example.
    #[must_use]
    pub fn is_allocated(&self) -> bool {
        self.is_mmresult(MMSYSERR_ALLOCATED)
    }

    /// Returns `true` if a `midi*` function answered `MMSYSERR_BADDEVICEID`: there is no device at
    /// that position.
    ///
    /// See [`Error`] for an example.
    #[must_use]
    pub fn is_bad_device_id(&self) -> bool {
        self.is_mmresult(MMSYSERR_BADDEVICEID)
    }

    /// Whether the failure is `code` as an `MMRESULT`; a Win32 code of the same number is not.
    fn is_mmresult(&self, code: u32) -> bool {
        matches!(
            self,
            Self::Os { operation, code: got }
                if operation.has_mmresult() && *got == code as i32
        )
    }

    /// Returns the function that failed.
    ///
    /// For [`Error::Os`] it is the one that returned the code, and for [`Error::PortMoved`] the open
    /// that found the port moved. It is `None` for the others.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_winmm::{Error, Operation};
    ///
    /// let moved = Error::PortMoved { operation: Operation::MidiOutOpen };
    /// assert_eq!(moved.operation(), Some(Operation::MidiOutOpen));
    /// assert_eq!(Error::CloseInHandler.operation(), None);
    /// ```
    #[must_use]
    pub fn operation(&self) -> Option<Operation> {
        match self {
            Self::Os { operation, .. } | Self::PortMoved { operation } => Some(*operation),
            Self::Thread(_)
            | Self::PortClosed
            | Self::CloseInHandler
            | Self::HandlerBusy
            | Self::WorkerBusy
            | Self::CloseNotConfirmed
            | Self::TooLong { .. } => None,
        }
    }
}

/// An error of a call that sets the Win32 last error is the OS error of that code. Every
/// other error, and a winmm `MMRESULT` (which is not a Win32 code), is `ErrorKind::Other`
/// carrying this error.
impl From<Error> for std::io::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::Os { operation, code } if !operation.has_mmresult() => {
                Self::from_raw_os_error(code)
            }
            other => Self::other(other),
        }
    }
}

/// How long winmm's error text may be, in UTF-16 units (`MAXERRORLENGTH`).
const TEXT_UNITS: usize = 256;

/// The text of a NUL-terminated UTF-16 field.
pub(crate) fn utf16_text(field: &[u16]) -> String {
    let end = field.iter().position(|&c| c == 0).unwrap_or(field.len());
    String::from_utf16_lossy(&field[..end])
}

/// The OS's text for `code` as `operation` returns it, or the code when it has
/// none.
fn error_text(operation: Operation, code: i32) -> String {
    if !operation.has_mmresult() {
        return std::io::Error::from_raw_os_error(code).to_string();
    }
    let mut buffer = [0u16; TEXT_UNITS];
    // SAFETY: `buffer` is a live array of `TEXT_UNITS` units, which is the
    // length passed; the call writes a NUL-terminated string into it.
    let result =
        unsafe { midiOutGetErrorTextW(code as u32, buffer.as_mut_ptr(), TEXT_UNITS as u32) };
    if result != MMSYSERR_NOERROR {
        return format!("code {code}");
    }
    utf16_text(&buffer)
}

/// `Ok` for `MMSYSERR_NOERROR`, the failure of `operation` otherwise.
pub(crate) fn check(operation: Operation, code: u32) -> Result<(), Error> {
    if code == MMSYSERR_NOERROR {
        Ok(())
    } else {
        Err(Error::Os {
            operation,
            code: code as i32,
        })
    }
}

/// The calling thread's `GetLastError` as the failure of `operation`.
pub(crate) fn last_os_error_of(operation: Operation) -> Error {
    Error::Os {
        operation,
        code: std::io::Error::last_os_error().raw_os_error().unwrap_or(0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A call that sets the Win32 last error converts to that OS error.
    #[test]
    fn a_win32_code_converts_to_the_io_error_of_that_code() {
        let error = std::io::Error::from(Error::Os {
            operation: Operation::CreateEvent,
            code: 5,
        });
        assert_eq!(error.raw_os_error(), Some(5));
        assert_eq!(error.kind(), std::io::ErrorKind::PermissionDenied);
    }

    /// A winmm `MMRESULT` is not a Win32 code: it converts to `Other` and keeps the text.
    #[test]
    fn an_mmresult_converts_to_an_other_error_that_keeps_the_text() {
        for error in [
            Error::Os {
                operation: Operation::MidiOutOpen,
                code: 4,
            },
            Error::CloseInHandler,
        ] {
            let text = error.to_string();
            let converted = std::io::Error::from(error);
            assert_eq!(converted.kind(), std::io::ErrorKind::Other);
            assert_eq!(converted.raw_os_error(), None);
            assert_eq!(converted.to_string(), text);
        }
    }

    /// `mmsyscom.h`: `MMSYSERR_BADDEVICEID` is 2 and `MMSYSERR_ALLOCATED` 4. A Win32 code of
    /// the same number is another failure.
    #[test]
    fn allocated_and_bad_device_id_are_mmresults_only() {
        let os = |operation, code| Error::Os { operation, code };
        assert!(os(Operation::MidiInOpen, 4).is_allocated());
        assert!(!os(Operation::MidiInOpen, 4).is_bad_device_id());
        assert!(os(Operation::MidiOutOpen, 2).is_bad_device_id());
        assert!(!os(Operation::MidiOutOpen, 2).is_allocated());
        for code in [2, 4] {
            let win32 = os(Operation::CreateEvent, code);
            assert!(!win32.is_allocated() && !win32.is_bad_device_id());
        }
        assert!(!Error::CloseInHandler.is_allocated());
    }

    #[test]
    fn an_operation_prints_the_winmm_function() {
        assert_eq!(Operation::MidiInOpen.to_string(), "midiInOpen");
        assert_eq!(Operation::CreateEvent.to_string(), "CreateEventW");
        assert_eq!(Operation::CreateEvent.name(), "CreateEventW");
    }
}
