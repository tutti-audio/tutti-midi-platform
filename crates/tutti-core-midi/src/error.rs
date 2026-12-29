//! The failure of a CoreMIDI call: [`Error`], with the [`Operation`] that failed and
//! the `OSStatus` it returned.

use crate::unique_id::UniqueId;
use std::fmt;
use tutti_ump::function_block::MidiCiVersion;
use tutti_ump::reserved::MaybeReserved;

/// The Core MIDI function (or, for the clock, the Mach one) that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Operation {
    /// `MIDIClientCreate`.
    MIDIClientCreate,
    /// `MIDISourceCreateWithProtocol`.
    MIDISourceCreateWithProtocol,
    /// `MIDIDestinationCreateWithProtocol`.
    MIDIDestinationCreateWithProtocol,
    /// `MIDIInputPortCreateWithProtocol`.
    MIDIInputPortCreateWithProtocol,
    /// `MIDIPortConnectSource`.
    MIDIPortConnectSource,
    /// `MIDIOutputPortCreate`.
    MIDIOutputPortCreate,
    /// `MIDIReceivedEventList`: a virtual source publishing an event list.
    MIDIReceivedEventList,
    /// `MIDISendEventList`: an output port sending to a destination.
    MIDISendEventList,
    /// `MIDIObjectFindByUniqueID`.
    MIDIObjectFindByUniqueID,
    /// `MIDIFlushOutput`.
    MIDIFlushOutput,
    /// `mach_timebase_info`, whose status is a `kern_return_t`.
    MachTimebaseInfo,
    /// `-[MIDIUMPMutableEndpoint initWithName:...]`.
    MIDIUMPMutableEndpointInit,
    /// `-[MIDIUMPMutableFunctionBlock initWithName:...]`.
    MIDIUMPMutableFunctionBlockInit,
    /// `-[MIDIUMPMutableEndpoint registerFunctionBlocks:markAsStatic:error:]`.
    MIDIUMPMutableEndpointRegisterFunctionBlocks,
    /// `-[MIDIUMPMutableEndpoint setEnabled:error:]`.
    MIDIUMPMutableEndpointSetEnabled,
    /// `-[MIDIUMPMutableEndpoint setName:error:]`.
    MIDIUMPMutableEndpointSetName,
    /// `-[MIDIUMPMutableEndpoint MIDISource]`.
    MIDIUMPMutableEndpointMIDISource,
    /// `-[MIDIUMPMutableEndpoint MIDIDestination]`.
    MIDIUMPMutableEndpointMIDIDestination,
    /// `-[MIDIUMPMutableFunctionBlock setEnabled:error:]`.
    MIDIUMPMutableFunctionBlockSetEnabled,
    /// `-[MIDIUMPMutableFunctionBlock setName:error:]`.
    MIDIUMPMutableFunctionBlockSetName,
    /// `-[MIDIUMPMutableFunctionBlock reconfigureWithFirstGroup:direction:MIDI1Info:UIHint:error:]`.
    MIDIUMPMutableFunctionBlockReconfigure,
}

impl Operation {
    /// Returns the function's name, or for an Objective-C call its class and method.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_core_midi::Operation;
    ///
    /// assert_eq!(Operation::MIDIClientCreate.name(), "MIDIClientCreate");
    /// assert_eq!(Operation::MachTimebaseInfo.to_string(), "mach_timebase_info");
    /// ```
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::MIDIClientCreate => "MIDIClientCreate",
            Self::MIDISourceCreateWithProtocol => "MIDISourceCreateWithProtocol",
            Self::MIDIDestinationCreateWithProtocol => "MIDIDestinationCreateWithProtocol",
            Self::MIDIInputPortCreateWithProtocol => "MIDIInputPortCreateWithProtocol",
            Self::MIDIPortConnectSource => "MIDIPortConnectSource",
            Self::MIDIOutputPortCreate => "MIDIOutputPortCreate",
            Self::MIDIReceivedEventList => "MIDIReceivedEventList",
            Self::MIDISendEventList => "MIDISendEventList",
            Self::MIDIObjectFindByUniqueID => "MIDIObjectFindByUniqueID",
            Self::MIDIFlushOutput => "MIDIFlushOutput",
            Self::MachTimebaseInfo => "mach_timebase_info",
            Self::MIDIUMPMutableEndpointInit => "MIDIUMPMutableEndpoint init",
            Self::MIDIUMPMutableFunctionBlockInit => "MIDIUMPMutableFunctionBlock init",
            Self::MIDIUMPMutableEndpointRegisterFunctionBlocks => {
                "MIDIUMPMutableEndpoint registerFunctionBlocks"
            }
            Self::MIDIUMPMutableEndpointSetEnabled => "MIDIUMPMutableEndpoint setEnabled",
            Self::MIDIUMPMutableEndpointSetName => "MIDIUMPMutableEndpoint setName",
            Self::MIDIUMPMutableEndpointMIDISource => "MIDIUMPMutableEndpoint MIDISource",
            Self::MIDIUMPMutableEndpointMIDIDestination => "MIDIUMPMutableEndpoint MIDIDestination",
            Self::MIDIUMPMutableFunctionBlockSetEnabled => "MIDIUMPMutableFunctionBlock setEnabled",
            Self::MIDIUMPMutableFunctionBlockSetName => "MIDIUMPMutableFunctionBlock setName",
            Self::MIDIUMPMutableFunctionBlockReconfigure => {
                "MIDIUMPMutableFunctionBlock reconfigure"
            }
        }
    }
}

impl fmt::Display for Operation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// `kMIDIObjectNotFound` (`MIDIServices.h`): no object has the id.
const OBJECT_NOT_FOUND: i32 = -10842;

/// `kMIDINotPermitted` (`MIDIServices.h`).
const NOT_PERMITTED: i32 = -10844;

/// The status of a call whose connection to the MIDI server is exiting (`MIDIClientCreate`
/// among them): Mach's `MIG_BAD_ARGUMENTS` (`mach/mig_errors.h`), which `MIDIServices.h`
/// does not name.
const SERVER_GONE: i32 = -304;

#[cfg(target_os = "macos")]
const _: () = assert!(
    OBJECT_NOT_FOUND == objc2_core_midi::kMIDIObjectNotFound
        && NOT_PERMITTED == objc2_core_midi::kMIDINotPermitted
);

/// The error of this crate's calls: a Core MIDI call that failed, or a check on what it gave or was
/// given.
///
/// It converts into [`std::io::Error`] as `ErrorKind::Other`. An `OSStatus` is not an `errno`.
///
/// # Examples
///
/// ```
/// use tutti_core_midi::{Error, Operation};
///
/// let error = Error::Os { operation: Operation::MIDIClientCreate, code: -304 };
/// assert!(error.is_server_gone());
/// assert_eq!(error.operation(), Some(Operation::MIDIClientCreate));
/// assert_eq!(error.to_string(), "MIDIClientCreate failed: OSStatus -304");
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A call returned a non-zero `OSStatus`.
    #[error("{operation} failed: OSStatus {code}")]
    Os {
        /// The call.
        operation: Operation,
        /// What it returned.
        code: i32,
    },
    /// An Objective-C call returned an `NSError`: its code and domain are the
    /// error's own, not assumed to be an `OSStatus` (`kMIDINotPermitted`, -10844, is
    /// one CoreMIDI gives this way).
    #[error("{operation} failed: {description} (domain {domain}, code {code})")]
    Objc {
        /// The call.
        operation: Operation,
        /// `NSError.code`.
        code: isize,
        /// `NSError.domain`.
        domain: String,
        /// `NSError.localizedDescription`.
        description: String,
    },
    /// Core MIDI raised an Objective-C exception, which has no code.
    ///
    /// Catching one leaks a little: unwinding skips the releases that the Objective-C and Core MIDI
    /// frames between the throw and the catch would have made, and this cannot be undone.
    #[error("Objective-C exception {name}: {reason}")]
    Exception {
        /// The exception's `name`, or its class name when it is not an `NSException`.
        name: String,
        /// The exception's `reason`, empty when it has none.
        reason: String,
    },
    /// An Objective-C call returned no object and no error, or `mach_timebase_info`
    /// succeeded and reported a denominator of 0.
    #[error("{0} returned no object")]
    NoObject(Operation),
    /// The process's client was made, or another thread is making it: a process has
    /// one, and it is never disposed (see [`Client`](crate::Client)).
    #[error("the process's CoreMIDI client is already made")]
    ClientExists,
    /// The messages do not fit one event list: Core MIDI's holds at most 65 536 bytes
    /// (`MIDIEventListAdd`).
    #[error("the packets do not fit one event list of at most 65536 bytes")]
    EventListFull,
    /// The endpoint a send was for has been dropped.
    #[error("the endpoint was dropped")]
    EndpointGone,
    /// A send was for an endpoint that is disabled (never enabled, or hidden with
    /// `set_enabled(false)`): it has no source to publish on until it is enabled.
    #[error("the endpoint is disabled, so it has no source to send on")]
    EndpointDisabled,
    /// A Function Block CoreMIDI cannot carry.
    #[error(transparent)]
    Block(#[from] BlockRefusal),
    /// CoreMIDI numbered a Function Block outside the 5 bits the spec holds.
    #[error("CoreMIDI numbered a Function Block {0}, which the spec cannot hold")]
    BlockNumber(u8),
    /// CoreMIDI reported a number that is too large for the field of the spec it is read
    /// into: the OS's fault, never saturated to another number.
    #[error("CoreMIDI reports {what} {value}, which the spec's field cannot hold")]
    OsValue {
        /// Which field (`"direction"`, `"UI hint"`).
        what: &'static str,
        /// The number CoreMIDI gave.
        value: i64,
    },
    /// The unique id names an object that is not a source (or destination) as asked.
    #[error("CoreMIDI object {0} is not the kind of endpoint asked for")]
    WrongObjectType(UniqueId),
    /// The object found reads a different unique id than the one asked for (or
    /// none): the list changed between the listing and the find.
    #[error("the CoreMIDI object found for unique id {requested} reads {found:?}")]
    ObjectChanged {
        /// The id asked for.
        requested: UniqueId,
        /// The id the object reads now.
        found: Option<UniqueId>,
    },
}

/// `ErrorKind::Other` carrying this error, so `?` takes it into an `io::Result`. A status is
/// an `OSStatus`, not an `errno`, so none becomes an OS error.
impl From<Error> for std::io::Error {
    fn from(error: Error) -> Self {
        Self::other(error)
    }
}

impl Error {
    /// Returns the `OSStatus` of the failure, if it has one.
    ///
    /// That is a call's status, or an `NSError` code that fits one. It is `None` for failures this
    /// crate finds itself and for an exception.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_core_midi::Error;
    ///
    /// assert_eq!(Error::EndpointGone.raw_os_error(), None);
    /// ```
    #[must_use]
    pub fn raw_os_error(&self) -> Option<i32> {
        match self {
            Self::Os { code, .. } => Some(*code),
            Self::Objc { code, .. } => i32::try_from(*code).ok(),
            _ => None,
        }
    }

    /// Returns the call that failed, or `None` for a failure this crate finds itself and for an
    /// exception.
    ///
    /// See [`Error`] for an example.
    #[must_use]
    pub fn operation(&self) -> Option<Operation> {
        match self {
            Self::Os { operation, .. }
            | Self::Objc { operation, .. }
            | Self::NoObject(operation) => Some(*operation),
            _ => None,
        }
    }

    /// Returns `true` if the object asked for is not there.
    ///
    /// That is Core MIDI's `kMIDIObjectNotFound`, or an object found under the id that is of another
    /// kind ([`WrongObjectType`](Self::WrongObjectType)) or reads another id
    /// ([`ObjectChanged`](Self::ObjectChanged)).
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_core_midi::{Error, Operation};
    ///
    /// let gone = Error::Os { operation: Operation::MIDIObjectFindByUniqueID, code: -10842 };
    /// assert!(gone.is_object_not_found());
    /// assert!(!Error::EndpointGone.is_object_not_found());
    /// ```
    #[must_use]
    pub fn is_object_not_found(&self) -> bool {
        matches!(self, Self::WrongObjectType(_) | Self::ObjectChanged { .. })
            || self.raw_os_error() == Some(OBJECT_NOT_FOUND)
    }

    /// Returns `true` if Core MIDI refused with `kMIDINotPermitted`, as a status or an `NSError`
    /// code.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_core_midi::{Error, Operation};
    ///
    /// let refused = Error::Os { operation: Operation::MIDIClientCreate, code: -10844 };
    /// assert!(refused.is_not_permitted());
    /// ```
    #[must_use]
    pub fn is_not_permitted(&self) -> bool {
        self.raw_os_error() == Some(NOT_PERMITTED)
    }

    /// Returns `true` if the MIDI server exited as the call connected to it (status -304).
    ///
    /// The server exits a few seconds after its last client. A process whose first call meets that
    /// gets no client later either: see `Client::new`.
    ///
    /// See [`Error`] for an example.
    #[must_use]
    pub fn is_server_gone(&self) -> bool {
        self.raw_os_error() == Some(SERVER_GONE)
    }

    /// `Ok` when `raw`, the status `operation` returned, is 0 (`noErr`).
    pub(crate) fn check(operation: Operation, raw: i32) -> Result<(), Self> {
        check_status(raw).map_err(|code| Self::Os { operation, code })
    }

    /// What `operation`, a call that writes an out-reference, made: see [`made`].
    pub(crate) fn check_created(
        operation: Operation,
        raw: i32,
        reference: u32,
    ) -> Result<u32, Self> {
        created_reference(raw, reference).map_err(|code| Self::Os { operation, code })
    }
}

/// `Ok` for status 0 (`noErr`), the failing status otherwise.
fn check_status(raw: i32) -> Result<(), i32> {
    if raw == 0 { Ok(()) } else { Err(raw) }
}

/// What a call that writes an out-reference (`MIDIClientCreate`) made: the
/// reference when it is not 0, whatever the status says, and the failing status
/// when it is 0.
///
/// A call is trusted to leave 0 in the reference when it fails, but a reference
/// it did write is an object that exists: a caller that dropped what it handed
/// the call for it (a callback box) would leave the object a dangling pointer.
fn created_reference(raw: i32, reference: u32) -> Result<u32, i32> {
    if reference != 0 {
        return Ok(reference);
    }
    check_status(raw).map(|()| reference)
}

/// A field of a Function Block that holds a reserved value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockField {
    /// The block number.
    Id,
    /// The direction.
    Direction,
    /// The MIDI 1.0 port status.
    Midi1,
    /// The first Group.
    FirstGroup,
    /// The number of Groups spanned.
    GroupSpan,
}

impl core::fmt::Display for BlockField {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Id => "block number",
            Self::Direction => "direction",
            Self::Midi1 => "MIDI 1.0 port status",
            Self::FirstGroup => "first Group",
            Self::GroupSpan => "Groups spanned",
        })
    }
}

/// Why a Function Block cannot be made on a Core MIDI endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
pub enum BlockRefusal {
    /// A field holds a value the spec reserves, which has no CoreMIDI value.
    #[error("a Function Block's {0} is a reserved value")]
    Reserved(BlockField),
    /// CoreMIDI numbers an endpoint's blocks by position, so block `id` is
    /// the `id`th block and the blocks' numbers run 0, 1, 2 without a gap.
    #[error("CoreMIDI numbers blocks by position: block {id} is at position {position}")]
    IdIsNotPosition {
        /// The block's number.
        id: u8,
        /// Its position among the blocks, ordered by number.
        position: usize,
    },
    /// `MIDIUMPMutableFunctionBlock` has no MIDI-CI version, so a block that
    /// declares one cannot say so.
    #[error("CoreMIDI cannot declare a MIDI-CI version ({version:?}) on block {id}")]
    MidiCiVersion {
        /// The block's number.
        id: u8,
        /// The MIDI-CI message version it declares.
        version: MaybeReserved<MidiCiVersion>,
    },
    /// The number of SysEx 8 streams is past the 7 bits CoreMIDI holds.
    #[error("block {id} declares {streams} SysEx 8 streams, and CoreMIDI holds at most 127")]
    Sysex8Streams {
        /// The block's number.
        id: u8,
        /// The streams it declares.
        streams: u8,
    },
}

#[cfg(test)]
mod error_tests {
    use super::*;

    #[test]
    fn a_reference_the_call_wrote_is_made_whatever_the_status() {
        assert_eq!(created_reference(0, 7), Ok(7));
        assert_eq!(created_reference(-10844, 7), Ok(7));
    }

    #[test]
    fn no_reference_is_the_failing_status() {
        assert_eq!(created_reference(-304, 0), Err(-304));
        assert_eq!(created_reference(0, 0), Ok(0));
    }

    /// The status a failure carries is its `OSStatus`: a call's, or an `NSError` code
    /// that fits one (`kMIDINotPermitted`, -10844, arrives as one); none for a
    /// failure this crate found itself or an exception.
    /// A failure converts into an `io::Error` of kind `Other` that keeps its text and has
    /// no OS error: an `OSStatus` is not an `errno`.
    #[test]
    fn an_error_converts_to_an_other_io_error_that_keeps_the_text() {
        let op = Operation::MIDISendEventList;
        let errors = [
            Error::check(op, -10844).unwrap_err(),
            Error::EventListFull,
            Error::EndpointGone,
            Error::EndpointDisabled,
            Error::NoObject(op),
        ];
        for error in errors {
            let text = error.to_string();
            let converted = std::io::Error::from(error);
            assert_eq!(converted.kind(), std::io::ErrorKind::Other);
            assert_eq!(converted.raw_os_error(), None);
            assert_eq!(converted.to_string(), text);
        }
        assert_eq!(
            Error::check(op, -10844).unwrap_err().to_string(),
            "MIDISendEventList failed: OSStatus -10844"
        );
    }

    fn objc_error(code: isize) -> Error {
        Error::Objc {
            operation: Operation::MIDIUMPMutableEndpointSetEnabled,
            code,
            domain: "NSOSStatusErrorDomain".into(),
            description: "d".into(),
        }
    }

    /// `MIDIServices.h`: `kMIDIObjectNotFound` is -10842 and `kMIDINotPermitted` -10844;
    /// -304 is the status of a connection to an exiting server.
    #[test]
    fn the_predicates_answer_for_the_headers_statuses_and_no_other() {
        let os = |code| Error::check(Operation::MIDIClientCreate, code).unwrap_err();
        let id = UniqueId::new(7);
        for error in [
            os(-10842),
            objc_error(-10842),
            Error::WrongObjectType(id),
            Error::ObjectChanged {
                requested: id,
                found: None,
            },
        ] {
            assert!(error.is_object_not_found(), "{error}");
            assert!(!error.is_not_permitted() && !error.is_server_gone());
        }
        for error in [os(-10844), objc_error(-10844)] {
            assert!(error.is_not_permitted(), "{error}");
            assert!(!error.is_object_not_found() && !error.is_server_gone());
        }
        for error in [os(-304), objc_error(-304)] {
            assert!(error.is_server_gone(), "{error}");
            assert!(!error.is_object_not_found() && !error.is_not_permitted());
        }
        for error in [os(-303), os(-10843), Error::EndpointGone] {
            assert!(!error.is_object_not_found(), "{error}");
            assert!(!error.is_not_permitted() && !error.is_server_gone());
        }
    }

    /// A failed call names itself; a failure no call made names none.
    #[test]
    fn operation_is_the_call_that_failed() {
        let op = Operation::MIDISendEventList;
        assert_eq!(Error::check(op, -1).unwrap_err().operation(), Some(op));
        assert_eq!(Error::NoObject(op).operation(), Some(op));
        assert_eq!(
            objc_error(-1).operation(),
            Some(Operation::MIDIUMPMutableEndpointSetEnabled)
        );
        assert_eq!(Error::EndpointGone.operation(), None);
        assert_eq!(op.name(), "MIDISendEventList");
        assert_eq!(Operation::MachTimebaseInfo.name(), "mach_timebase_info");
        assert_eq!(op.to_string(), op.name());
    }

    #[test]
    fn raw_os_error_is_the_status_a_failure_carries() {
        let op = Operation::MIDIUMPMutableEndpointSetEnabled;
        assert_eq!(
            Error::check(op, -10843).unwrap_err().raw_os_error(),
            Some(-10843)
        );
        assert_eq!(Error::check(op, 0), Ok(()));
        let objc_error = |code| Error::Objc {
            operation: op,
            code,
            domain: "NSOSStatusErrorDomain".into(),
            description: "d".into(),
        };
        assert_eq!(objc_error(-10844).raw_os_error(), Some(-10844));
        assert_eq!(objc_error(isize::MAX).raw_os_error(), None);
        assert_eq!(Error::EndpointGone.raw_os_error(), None);
        assert_eq!(Error::NoObject(op).raw_os_error(), None);
    }
}

#[cfg(target_os = "macos")]
mod coremidi {
    use super::*;
    use objc2::rc::Retained;
    use objc2::{exception, sel};
    use objc2_foundation::NSException;
    use std::panic::AssertUnwindSafe;

    impl Error {
        /// `operation` failed with the `NSError` fields `code`, `domain` and
        /// `description`.
        pub(crate) fn from_ns_error(
            operation: Operation,
            code: isize,
            domain: String,
            description: String,
        ) -> Self {
            Self::Objc {
                operation,
                code,
                domain,
                description,
            }
        }
    }

    /// Runs `f` and returns its value, or the Objective-C exception it raised.
    pub(crate) fn catch<R>(f: impl FnOnce() -> R) -> Result<R, Error> {
        exception::catch(AssertUnwindSafe(f)).map_err(|raised| match raised {
            None => Error::Exception {
                name: String::from("nil"),
                reason: String::new(),
            },
            Some(object) => describe(object),
        })
    }

    /// The name and reason of a raised object. Each send runs inside its own
    /// `exception::catch`, so reading an exception cannot raise another one out;
    /// the class name and an empty reason stand in when it does.
    fn describe(object: Retained<exception::Exception>) -> Error {
        let class_name = object.class().name().to_string_lossy().into_owned();
        // `isKindOfClass:` is NSObject's; an object that does not answer it is not
        // an `NSException`.
        let answers = exception::catch(AssertUnwindSafe(|| {
            object.class().responds_to(sel!(isKindOfClass:))
        }))
        .unwrap_or(false);
        if !answers {
            return Error::Exception {
                name: class_name,
                reason: String::new(),
            };
        }
        let read = exception::catch(AssertUnwindSafe(|| {
            let exception = object.downcast::<NSException>().ok()?;
            let reason = exception.reason().map(|r| r.to_string());
            Some((exception.name().to_string(), reason.unwrap_or_default()))
        }));
        match read {
            Ok(Some((name, reason))) => Error::Exception { name, reason },
            _ => Error::Exception {
                name: class_name,
                reason: String::new(),
            },
        }
    }

    #[cfg(test)]
    mod objc_exception_tests {
        use super::*;
        use objc2_foundation::NSString;

        /// A raised `NSException` comes back as an error carrying its name and
        /// reason, and a closure that raises nothing returns its value.
        #[test]
        fn a_raised_exception_is_returned_with_its_name_and_reason() {
            assert_eq!(catch(|| 7), Ok(7));
            let raised = catch::<()>(|| {
                NSException::new(
                    &NSString::from_str("TuttiTest"),
                    Some(&NSString::from_str("because")),
                    None,
                )
                .expect("an NSException is created")
                .raise()
            });
            assert_eq!(
                raised,
                Err(Error::Exception {
                    name: "TuttiTest".into(),
                    reason: "because".into()
                })
            );
        }
    }
}

#[cfg(target_os = "macos")]
pub(crate) use coremidi::*;
