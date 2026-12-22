//! An alsa-lib failure: the call and its code.

/// `-EAGAIN`: nothing queued yet on a non-blocking client.
pub(crate) const EAGAIN: i32 = -libc::EAGAIN;

/// `-ENOSPC`: the input FIFO of the sequencer overran and events were lost.
pub(crate) const ENOSPC: i32 = -libc::ENOSPC;

/// `-EBUSY`: already there, or in use.
pub(crate) const EBUSY: i32 = -libc::EBUSY;

/// `-ENOENT`: no such client or port; and the end of a query.
pub(crate) const ENOENT: i32 = -libc::ENOENT;

/// `-ENXIO`: a client that does not exist.
pub(crate) const ENXIO: i32 = -libc::ENXIO;

/// An alsa-lib function this crate calls, named in the errors it raises.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Operation {
    /// `snd_seq_open`.
    Open,
    /// `snd_seq_client_id`.
    ClientId,
    /// `snd_seq_set_client_name`.
    SetClientName,
    /// `snd_seq_set_client_midi_version`.
    SetClientMidiVersion,
    /// `snd_seq_set_client_ump_conversion`.
    SetClientUmpConversion,
    /// `snd_seq_create_simple_port`.
    CreateSimplePort,
    /// `snd_seq_delete_simple_port`.
    DeleteSimplePort,
    /// `snd_seq_connect_from`.
    ConnectFrom,
    /// `snd_seq_connect_to`.
    ConnectTo,
    /// `snd_seq_disconnect_from`.
    DisconnectFrom,
    /// `snd_seq_disconnect_to`.
    DisconnectTo,
    /// `snd_seq_ump_event_input`.
    UmpEventInput,
    /// `snd_seq_ump_event_output_direct`.
    UmpEventOutputDirect,
    /// `snd_seq_event_input`.
    EventInput,
    /// `snd_seq_event_output_direct`.
    EventOutputDirect,
    /// `snd_seq_get_client_pool`.
    GetClientPool,
    /// `snd_seq_alloc_queue`.
    AllocQueue,
    /// `snd_seq_free_queue`.
    FreeQueue,
    /// `snd_seq_control_queue`.
    ControlQueue,
    /// `snd_seq_drain_output`.
    DrainOutput,
    /// `snd_seq_get_port_info`.
    GetPortInfo,
    /// `snd_seq_set_port_info`.
    SetPortInfo,
    /// `snd_seq_get_queue_status`.
    GetQueueStatus,
    /// `snd_seq_poll_descriptors_count`.
    PollDescriptorsCount,
    /// `snd_seq_poll_descriptors`.
    PollDescriptors,
    /// `snd_seq_poll_descriptors_revents`.
    PollDescriptorsRevents,
    /// `snd_seq_get_any_client_info`.
    GetAnyClientInfo,
    /// `snd_seq_get_any_port_info`.
    GetAnyPortInfo,
    /// `snd_seq_query_next_client`.
    QueryNextClient,
    /// `snd_seq_query_next_port`.
    QueryNextPort,
    /// `snd_seq_get_ump_endpoint_info`.
    GetUmpEndpointInfo,
    /// `snd_seq_get_ump_block_info`.
    GetUmpBlockInfo,
    /// `snd_seq_create_ump_endpoint`.
    CreateUmpEndpoint,
    /// `snd_seq_create_ump_block`.
    CreateUmpBlock,
    /// `snd_seq_port_info_malloc`.
    PortInfoMalloc,
    /// `snd_seq_client_info_malloc`.
    ClientInfoMalloc,
    /// `snd_ump_block_info_malloc`.
    UmpBlockInfoMalloc,
    /// `snd_ump_endpoint_info_malloc`.
    UmpEndpointInfoMalloc,
    /// `snd_seq_queue_status_malloc`.
    QueueStatusMalloc,
    /// `snd_seq_client_pool_malloc`.
    ClientPoolMalloc,
}

impl Operation {
    /// The alsa-lib function's name.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Open => "snd_seq_open",
            Self::ClientId => "snd_seq_client_id",
            Self::SetClientName => "snd_seq_set_client_name",
            Self::SetClientMidiVersion => "snd_seq_set_client_midi_version",
            Self::SetClientUmpConversion => "snd_seq_set_client_ump_conversion",
            Self::CreateSimplePort => "snd_seq_create_simple_port",
            Self::DeleteSimplePort => "snd_seq_delete_simple_port",
            Self::ConnectFrom => "snd_seq_connect_from",
            Self::ConnectTo => "snd_seq_connect_to",
            Self::DisconnectFrom => "snd_seq_disconnect_from",
            Self::DisconnectTo => "snd_seq_disconnect_to",
            Self::UmpEventInput => "snd_seq_ump_event_input",
            Self::UmpEventOutputDirect => "snd_seq_ump_event_output_direct",
            Self::EventInput => "snd_seq_event_input",
            Self::EventOutputDirect => "snd_seq_event_output_direct",
            Self::GetClientPool => "snd_seq_get_client_pool",
            Self::AllocQueue => "snd_seq_alloc_queue",
            Self::FreeQueue => "snd_seq_free_queue",
            Self::ControlQueue => "snd_seq_control_queue",
            Self::DrainOutput => "snd_seq_drain_output",
            Self::GetPortInfo => "snd_seq_get_port_info",
            Self::SetPortInfo => "snd_seq_set_port_info",
            Self::GetQueueStatus => "snd_seq_get_queue_status",
            Self::PollDescriptorsCount => "snd_seq_poll_descriptors_count",
            Self::PollDescriptors => "snd_seq_poll_descriptors",
            Self::PollDescriptorsRevents => "snd_seq_poll_descriptors_revents",
            Self::GetAnyClientInfo => "snd_seq_get_any_client_info",
            Self::GetAnyPortInfo => "snd_seq_get_any_port_info",
            Self::QueryNextClient => "snd_seq_query_next_client",
            Self::QueryNextPort => "snd_seq_query_next_port",
            Self::GetUmpEndpointInfo => "snd_seq_get_ump_endpoint_info",
            Self::GetUmpBlockInfo => "snd_seq_get_ump_block_info",
            Self::CreateUmpEndpoint => "snd_seq_create_ump_endpoint",
            Self::CreateUmpBlock => "snd_seq_create_ump_block",
            Self::PortInfoMalloc => "snd_seq_port_info_malloc",
            Self::ClientInfoMalloc => "snd_seq_client_info_malloc",
            Self::UmpBlockInfoMalloc => "snd_ump_block_info_malloc",
            Self::UmpEndpointInfoMalloc => "snd_ump_endpoint_info_malloc",
            Self::QueueStatusMalloc => "snd_seq_queue_status_malloc",
            Self::ClientPoolMalloc => "snd_seq_client_pool_malloc",
        }
    }
}

impl std::fmt::Display for Operation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// What alsa-lib did not do: a call that returned a negative code, an id that
/// is not an address, or a record it said it made and did not.
///
/// alsa-lib reports failure as a negated code. Nearly all are negated `errno`
/// values; the few that are alsa-lib's own (`SND_ERROR_*`, from 500000:
/// `snd_seq_open` answers `SND_ERROR_INCOMPATIBLE_VERSION` (-500000) for a kernel
/// with another sequencer protocol) are not `errno`s and have no OS text.
/// [`raw_os_error`](Self::raw_os_error) hands back the code either way.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// An alsa-lib call returned a negative code.
    #[error("ALSA {operation} failed: {}", std::io::Error::from_raw_os_error(.code.saturating_neg()))]
    Call {
        /// The alsa-lib function that failed.
        operation: Operation,
        /// The code it returned: a negative errno, or one of alsa-lib's own.
        code: i32,
    },
    /// A client, port or queue id from alsa-lib that does not fit in a byte, so it cannot
    /// be part of an `Address`.
    #[error("ALSA {what} {id} is not a sequencer address byte")]
    Address {
        /// What the id names (`"client"`, `"port"`, `"queue"`).
        what: &'static str,
        /// The id alsa-lib gave.
        id: i32,
        /// Why it does not fit a byte.
        #[source]
        source: std::num::TryFromIntError,
    },
    /// A client or port number from alsa-lib that fits in a byte but is outside the
    /// range [`ClientId`](crate::ClientId) or [`PortId`](crate::PortId) holds.
    #[error("ALSA {what} {id} is outside the sequencer's numbers")]
    Number {
        /// What the number names (`"client"`, `"port"`).
        what: &'static str,
        /// The number alsa-lib gave.
        id: i32,
    },
    /// A listed client and port of which at least one is outside the range of
    /// [`ClientId`](crate::ClientId) or [`PortId`](crate::PortId), so no `Address` names them.
    #[error("ALSA lists client {client} port {port}, which is no sequencer address")]
    NotAddress {
        /// The client number alsa-lib gave.
        client: i32,
        /// The port number alsa-lib gave.
        port: i32,
    },
    /// A call alsa-lib reported as done (an allocation, an event read) returned no record.
    #[error("ALSA {operation} returned no record")]
    NullPointer {
        /// The alsa-lib function that returned the null.
        operation: Operation,
    },
    /// A name with a NUL byte, which a C string cannot hold.
    #[error("ALSA name has a NUL byte")]
    NulInName {
        /// Where the NUL is.
        #[source]
        source: std::ffi::NulError,
    },
    /// A client name longer than the sequencer keeps.
    #[error("ALSA client name of {len} bytes is past the {max} the sequencer keeps")]
    NameTooLong {
        /// The name's length in bytes.
        len: usize,
        /// The longest name, in bytes.
        max: usize,
    },
    /// A Function Block number the sequencer does not have: blocks are 0 to 31.
    #[error("Function Block {id} is not a block number (0 to 31)")]
    BlockId {
        /// The number given.
        id: u32,
    },
    /// A value the spec reserves, which the sequencer's record has no way to
    /// hold.
    #[error("a reserved {what} cannot be recorded")]
    Reserved {
        /// Which field (`"protocol"`, `"MIDI 1.0 port"`).
        what: &'static str,
    },
    /// A number the sequencer's record holds that is too large for the field of the spec it
    /// is read into: the OS's fault, never saturated to another number.
    #[error("ALSA reports {what} {value}, which the spec's field cannot hold")]
    OsValue {
        /// Which field (`"Function Block number"`, `"direction"`).
        what: &'static str,
        /// The number the sequencer gave.
        value: u32,
    },
    /// A System Exclusive message past `u32::MAX` bytes, the length an event
    /// carries.
    #[error("a System Exclusive message of {len} bytes is past what an event carries")]
    TooLong {
        /// The message's length in bytes.
        len: usize,
    },
    /// The sequencer did not give a queue's real time.
    #[error("the sequencer gave no real time for the queue's status")]
    NoRealTime,
}

impl Error {
    /// The code a failed call returned, as alsa-lib gives it: a negative `errno`
    /// or, for a few failures, one of alsa-lib's own negative codes. `None` for
    /// a failure that came from no call.
    #[must_use]
    pub fn raw_os_error(&self) -> Option<i32> {
        match self {
            Self::Call { code, .. } => Some(*code),
            _ => None,
        }
    }

    /// Whether a read failed with `-ENOSPC`: the sequencer's input FIFO overran and some
    /// events were lost (alsa-lib clears the FIFO).
    #[must_use]
    pub fn overrun(&self) -> bool {
        self.raw_os_error() == Some(ENOSPC)
    }

    /// Whether the call was refused with `-EAGAIN`: a non-blocking client's send
    /// to a destination with no room, or a read with nothing queued.
    #[must_use]
    pub fn would_block(&self) -> bool {
        self.raw_os_error() == Some(EAGAIN)
    }

    /// Whether the call was refused with `-EBUSY`: what it would make or take is already
    /// there, as with a client's second UMP Endpoint.
    #[must_use]
    pub fn busy(&self) -> bool {
        self.raw_os_error() == Some(EBUSY)
    }

    /// Whether the call named a client or port that does not exist: `-ENOENT` or `-ENXIO`,
    /// which a send to it, a query of it and a disconnection from it answer. Subscribing to
    /// one is refused with `-EINVAL`, which other faults share and this does not count.
    #[must_use]
    pub fn no_such_address(&self) -> bool {
        matches!(self.raw_os_error(), Some(ENOENT | ENXIO))
    }
}

/// alsa-lib's own codes start here, negated (`SND_ERROR_BEGIN`); below it a code is a
/// negated `errno`.
const SND_ERROR_BEGIN: i32 = 500_000;

/// A call's `errno` as the OS error it is, so `io::ErrorKind` answers `WouldBlock` and the
/// like; any other error, and alsa-lib's own codes, are `ErrorKind::Other` carrying this error.
impl From<Error> for std::io::Error {
    fn from(error: Error) -> Self {
        match error {
            Error::Call { code, .. } if code < 0 && code > -SND_ERROR_BEGIN => {
                Self::from_raw_os_error(-code)
            }
            other => Self::other(other),
        }
    }
}

/// The address byte of the client, port or queue `id` that `what` names.
///
/// # Errors
///
/// [`Error::Address`] when `id` does not fit a byte.
pub(crate) fn address_byte(what: &'static str, id: i32) -> Result<u8, Error> {
    u8::try_from(id).map_err(|source| Error::Address { what, id, source })
}

/// A return code as a result: failure is negative, anything else is the value.
pub(crate) fn check(code: i32, operation: Operation) -> Result<i32, Error> {
    if code < 0 {
        Err(Error::Call { operation, code })
    } else {
        Ok(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// alsa-lib's `SND_ERROR_INCOMPATIBLE_VERSION`: the kernel's sequencer
    /// protocol is not the one the library speaks. Not an `errno`, so the OS has
    /// no text for it.
    const SND_ERROR_INCOMPATIBLE_VERSION: i32 = 500_000;

    #[test]
    fn a_negative_code_is_the_failure_and_zero_is_a_value() {
        let failed = check(-2, Operation::Open).unwrap_err();
        assert!(matches!(
            &failed,
            Error::Call {
                operation: Operation::Open,
                code: -2
            }
        ));
        assert_eq!(failed.raw_os_error(), Some(-2));
        assert_eq!(check(0, Operation::Open).unwrap(), 0);
        assert_eq!(check(7, Operation::Open).unwrap(), 7);
    }

    #[test]
    fn only_enospc_is_an_overrun() {
        assert!(check(-28, Operation::UmpEventInput).unwrap_err().overrun());
        assert!(!check(-11, Operation::UmpEventInput).unwrap_err().overrun());
        assert!(!check(-5, Operation::UmpEventInput).unwrap_err().overrun());
        assert!(!address_byte("port", 256).unwrap_err().overrun());
    }

    #[test]
    fn only_eagain_would_block() {
        assert!(check(-11, Operation::Open).unwrap_err().would_block());
        assert!(!check(-9, Operation::Open).unwrap_err().would_block());
        assert!(!address_byte("port", 256).unwrap_err().would_block());
    }

    #[test]
    fn only_ebusy_is_busy() {
        assert!(check(-16, Operation::CreateUmpEndpoint).unwrap_err().busy());
        assert!(!check(-11, Operation::CreateUmpEndpoint).unwrap_err().busy());
        assert!(!address_byte("port", 256).unwrap_err().busy());
    }

    /// `errno.h`: `ENOENT` 2, `ENXIO` 6.
    #[test]
    fn enoent_and_enxio_are_no_such_address() {
        for code in [-2, -6] {
            assert!(
                check(code, Operation::ConnectTo)
                    .unwrap_err()
                    .no_such_address()
            );
        }
        assert!(
            !check(-22, Operation::ConnectTo)
                .unwrap_err()
                .no_such_address()
        );
        assert!(!address_byte("port", 256).unwrap_err().no_such_address());
    }

    #[test]
    fn a_code_that_is_no_errno_is_kept_whole() {
        assert_eq!(
            check(-SND_ERROR_INCOMPATIBLE_VERSION, Operation::Open)
                .unwrap_err()
                .raw_os_error(),
            Some(-SND_ERROR_INCOMPATIBLE_VERSION)
        );
    }

    #[test]
    fn a_call_error_names_the_function_and_the_os_text() {
        let failed = check(-2, Operation::CreateSimplePort).unwrap_err();
        let text = failed.to_string();
        assert!(
            text.starts_with("ALSA snd_seq_create_simple_port failed: "),
            "{text}"
        );
        assert!(text.contains("No such file"), "{text}");
    }

    #[test]
    fn an_id_past_a_byte_is_refused_with_why() {
        use std::error::Error as _;
        assert_eq!(address_byte("port", 254).unwrap(), 254);
        let refused = address_byte("client", 256).unwrap_err();
        assert!(matches!(refused, Error::Address { id: 256, .. }));
        assert!(refused.source().is_some(), "the integer error is kept");
        assert_eq!(
            address_byte("port", -1).unwrap_err().to_string(),
            "ALSA port -1 is not a sequencer address byte"
        );
    }

    #[test]
    fn an_errno_converts_to_the_io_error_of_that_errno() {
        let error = std::io::Error::from(check(-11, Operation::UmpEventInput).unwrap_err());
        assert_eq!(error.kind(), std::io::ErrorKind::WouldBlock);
        assert_eq!(error.raw_os_error(), Some(11));
    }

    #[test]
    fn a_code_that_is_no_errno_converts_to_an_other_error_that_keeps_the_text() {
        let incompatible = check(-SND_ERROR_INCOMPATIBLE_VERSION, Operation::Open).unwrap_err();
        let text = incompatible.to_string();
        let error = std::io::Error::from(incompatible);
        assert_eq!(error.kind(), std::io::ErrorKind::Other);
        assert_eq!(error.raw_os_error(), None);
        assert_eq!(error.to_string(), text);

        let error = std::io::Error::from(Error::NoRealTime);
        assert_eq!(error.kind(), std::io::ErrorKind::Other);
        assert_eq!(error.to_string(), Error::NoRealTime.to_string());
    }
}
