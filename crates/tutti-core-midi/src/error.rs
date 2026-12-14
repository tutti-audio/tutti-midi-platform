//! The errors of a CoreMIDI call: the `OSStatus` it returned, the Objective-C
//! exception it raised, and the failures this crate checks itself.

use std::fmt;

/// A CoreMIDI `OSStatus`: the code a call returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OsStatus(i32);

impl OsStatus {
    /// `kMIDINotPermitted` (`MIDIServices.h`): CoreMIDI refuses the call.
    pub(crate) const NOT_PERMITTED: Self = Self(-10844);

    /// The status with code `raw`.
    #[must_use]
    pub const fn new(raw: i32) -> Self {
        Self(raw)
    }

    /// The code.
    #[must_use]
    pub const fn get(self) -> i32 {
        self.0
    }

    /// `Ok` for status 0 (`noErr`), the failing status otherwise.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn check(raw: i32) -> Result<(), Self> {
        if raw == 0 { Ok(()) } else { Err(Self(raw)) }
    }
}

impl OsStatus {
    /// What a call that writes an out-reference (`MIDIClientCreate`) made: the
    /// reference when it is not 0, whatever the status says, and the failing status
    /// when it is 0.
    ///
    /// A call is trusted to leave 0 in the reference when it fails, but a reference
    /// it did write is an object that exists: a caller that dropped what it handed
    /// the call for it (a callback box) would leave the object a dangling pointer.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) fn made(raw: i32, reference: u32) -> Result<u32, Self> {
        if reference != 0 {
            return Ok(reference);
        }
        Self::check(raw).map(|()| reference)
    }
}

impl fmt::Display for OsStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OSStatus {}", self.0)
    }
}

#[cfg(test)]
mod os_status_tests {
    use super::*;

    #[test]
    fn a_reference_the_call_wrote_is_made_whatever_the_status() {
        assert_eq!(OsStatus::made(0, 7), Ok(7));
        assert_eq!(OsStatus::made(-10844, 7), Ok(7));
    }

    #[test]
    fn no_reference_is_the_failing_status() {
        assert_eq!(OsStatus::made(-304, 0), Err(OsStatus::new(-304)));
        assert_eq!(OsStatus::made(0, 0), Ok(0));
    }
}

#[cfg(target_os = "macos")]
mod coremidi {
    use super::*;
    use crate::virtual_endpoint::BlockRefusal;
    use objc2::rc::Retained;
    use objc2::{exception, sel};
    use objc2_foundation::NSException;
    use std::fmt;
    use std::panic::AssertUnwindSafe;

    /// The CoreMIDI call that failed.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub enum Operation {
        /// `MIDIClientCreate`.
        CreateClient,
        /// `MIDISourceCreateWithProtocol`.
        CreateSource,
        /// `MIDIDestinationCreateWithProtocol`.
        CreateDestination,
        /// `MIDIInputPortCreateWithProtocol`.
        CreateInputPort,
        /// `MIDIPortConnectSource`.
        ConnectSource,
        /// `MIDIOutputPortCreate`.
        CreateOutputPort,
        /// `MIDIReceivedEventList`: a virtual source publishing an event list.
        ReceivedEventList,
        /// `MIDISendEventList`: an output port sending to a destination.
        SendEventList,
        /// `-[MIDIUMPMutableEndpoint initWithName:...]`.
        CreateUmpEndpoint,
        /// `-[MIDIUMPMutableFunctionBlock initWithName:...]`.
        CreateFunctionBlock,
        /// `-[MIDIUMPMutableEndpoint registerFunctionBlocks:markAsStatic:error:]`.
        RegisterFunctionBlocks,
        /// `-[MIDIUMPMutableEndpoint setEnabled:error:]`.
        EnableUmpEndpoint,
    }

    impl fmt::Display for Operation {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str(match self {
                Self::CreateClient => "MIDIClientCreate",
                Self::CreateSource => "MIDISourceCreateWithProtocol",
                Self::CreateDestination => "MIDIDestinationCreateWithProtocol",
                Self::CreateInputPort => "MIDIInputPortCreateWithProtocol",
                Self::ConnectSource => "MIDIPortConnectSource",
                Self::CreateOutputPort => "MIDIOutputPortCreate",
                Self::ReceivedEventList => "MIDIReceivedEventList",
                Self::SendEventList => "MIDISendEventList",
                Self::CreateUmpEndpoint => "MIDIUMPMutableEndpoint init",
                Self::CreateFunctionBlock => "MIDIUMPMutableFunctionBlock init",
                Self::RegisterFunctionBlocks => "MIDIUMPMutableEndpoint registerFunctionBlocks",
                Self::EnableUmpEndpoint => "MIDIUMPMutableEndpoint setEnabled",
            })
        }
    }

    /// A CoreMIDI call that failed, or a message CoreMIDI could not be given.
    #[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
    pub enum Error {
        /// A call returned a non-zero status.
        #[error("{operation} failed: {status}")]
        Call {
            /// The call.
            operation: Operation,
            /// What it returned.
            status: OsStatus,
        },
        /// A message does not fit the event list it is sent in.
        #[error("the message does not fit the event list")]
        EventListFull,
        /// An Objective-C call returned an `NSError`: its code and domain are the
        /// error's own, not assumed to be an `OSStatus`.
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
        /// CoreMIDI numbered a Function Block outside the 5 bits the spec holds.
        #[error("CoreMIDI numbered a Function Block {0}, which the spec cannot hold")]
        BlockNumber(u8),
        /// CoreMIDI listed blocks other than the ones registered (another count, or a
        /// registered name that is not listed once).
        #[error("CoreMIDI listed {listed} Function Blocks for the {registered} registered")]
        BlockReadBack {
            /// How many blocks were registered.
            registered: usize,
            /// How many CoreMIDI listed.
            listed: usize,
        },
        /// CoreMIDI refused the call with `kMIDINotPermitted` (-10844).
        #[error("{0} was refused: kMIDINotPermitted (-10844)")]
        NotPermitted(Operation),
        /// The endpoint a send was for has been dropped.
        #[error("the endpoint was dropped")]
        EndpointGone,
        /// An Objective-C call returned no object and no error.
        #[error("{0} returned no object")]
        NoObject(Operation),
        /// The OS has no `MIDIUMPMutableEndpoint` (before macOS 15), so an endpoint
        /// with Function Blocks cannot be created.
        #[error("this macOS has no MIDIUMPMutableEndpoint (before macOS 15)")]
        UmpEndpointUnsupported,
        /// A Function Block CoreMIDI cannot carry.
        #[error(transparent)]
        Block(#[from] BlockRefusal),
        /// CoreMIDI raised an Objective-C exception.
        #[error(transparent)]
        Exception(#[from] ObjcException),
    }

    impl Error {
        /// `operation` failed with `status`.
        #[must_use]
        pub fn call(operation: Operation, status: OsStatus) -> Self {
            Self::Call { operation, status }
        }

        /// `operation` failed with the `NSError` code `code`: `NotPermitted` for
        /// `kMIDINotPermitted`, the error's own fields otherwise.
        pub(crate) fn from_ns_error(
            operation: Operation,
            code: isize,
            domain: String,
            description: String,
        ) -> Self {
            if i32::try_from(code) == Ok(OsStatus::NOT_PERMITTED.get()) {
                return Self::NotPermitted(operation);
            }
            Self::Objc {
                operation,
                code,
                domain,
                description,
            }
        }
    }

    #[cfg(test)]
    mod error_tests {
        use super::*;

        /// `kMIDINotPermitted` (-10844) from an `NSError` is `NotPermitted`; any other
        /// code keeps the error's own fields.
        #[test]
        fn an_ns_error_with_kmidinotpermitted_is_not_permitted() {
            let op = Operation::EnableUmpEndpoint;
            assert_eq!(
                Error::from_ns_error(op, -10844, "NSOSStatusErrorDomain".into(), "x".into()),
                Error::NotPermitted(op)
            );
            assert!(matches!(
                Error::from_ns_error(op, -10843, "d".into(), "x".into()),
                Error::Objc { code: -10843, .. }
            ));
        }
    }

    /// An Objective-C exception raised by a CoreMIDI call.
    ///
    /// Catching one leaks: unwinding skips the releases of the objects that the
    /// Objective-C and CoreMIDI frames (not Rust's) between the `@throw` and the
    /// catch retained, and `objc2`'s `exception::catch` does not give them back.
    /// Each catch costs that small, unrecoverable leak.
    #[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
    #[error("Objective-C exception {name}: {reason}")]
    pub struct ObjcException {
        /// The exception's `name`, or its class name when it is not an `NSException`.
        pub name: String,
        /// The exception's `reason`, empty when it has none.
        pub reason: String,
    }

    /// Runs `f` and returns its value, or the Objective-C exception it raised.
    pub(crate) fn catch<R>(f: impl FnOnce() -> R) -> Result<R, ObjcException> {
        exception::catch(AssertUnwindSafe(f)).map_err(|raised| match raised {
            None => ObjcException {
                name: String::from("nil"),
                reason: String::new(),
            },
            Some(object) => describe(object),
        })
    }

    /// The name and reason of a raised object. Each send runs inside its own
    /// `exception::catch`, so reading an exception cannot raise another one out;
    /// the class name and an empty reason stand in when it does.
    fn describe(object: Retained<exception::Exception>) -> ObjcException {
        let class_name = object.class().name().to_string_lossy().into_owned();
        // `isKindOfClass:` is NSObject's; an object that does not answer it is not
        // an `NSException`.
        let answers = exception::catch(AssertUnwindSafe(|| {
            object.class().responds_to(sel!(isKindOfClass:))
        }))
        .unwrap_or(false);
        if !answers {
            return ObjcException {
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
            Ok(Some((name, reason))) => ObjcException { name, reason },
            _ => ObjcException {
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
                Err(ObjcException {
                    name: "TuttiTest".into(),
                    reason: "because".into()
                })
            );
        }
    }
}

#[cfg(target_os = "macos")]
pub use coremidi::*;
