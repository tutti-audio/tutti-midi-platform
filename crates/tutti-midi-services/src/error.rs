//! The error every call here returns.

/// Why a call into Windows MIDI Services failed.
///
/// A code is the `HRESULT` the call returned, as the signed 32-bit value Windows
/// documents it as; [`raw_os_error`](Self::raw_os_error) returns it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    /// The API is not there: its activation failed. Until Windows has the API in the box,
    /// the app ships `Windows.Devices.Midi2.dll` beside its executable.
    #[error(
        "the Windows MIDI Services API is not present (activation returned {code:#010x}); \
         `Windows.Devices.Midi2.dll` must be beside the executable until Windows has it"
    )]
    ApiMissing {
        /// The activation's `HRESULT`.
        code: i32,
    },
    /// The API is there and the MIDI service is not running: it is disabled, or the PC is in
    /// its Legacy API mode.
    #[error("the Windows MIDI service is not available")]
    ServiceUnavailable,
    /// A call failed with an `HRESULT`.
    #[error("{operation} failed ({code:#010x})")]
    Os {
        /// The WinRT member that failed.
        operation: Operation,
        /// Its `HRESULT`.
        code: i32,
    },
    /// A call answered with nothing or `false`, which is how the API reports a refusal.
    #[error("{operation} was refused")]
    Refused {
        /// The WinRT member that refused.
        operation: Operation,
    },
    /// The connection is closed: by `close`, by its session closing, or by the service.
    #[error("the endpoint connection is closed")]
    Closed,
    /// The service's message queue for the connection is full.
    #[error("the service's message buffer is full")]
    BufferFull,
    /// The service's clock reports no frequency.
    #[error("the service's clock reports no frequency")]
    ZeroClockFrequency,
    /// The time is further ahead than the service schedules
    /// (`MidiSendMessageResults.TimestampOutOfRange`; the limit is
    /// `Session::maximum_future_ticks` ahead of the clock). The refusal is final for that
    /// message.
    #[error("the time is too far ahead for the service to schedule")]
    TimestampOutOfRange,
    /// The service delivered words that are not one whole UMP message.
    #[error("the service delivered {words} words, which are not one UMP message")]
    NotAMessage {
        /// How many words the service said the message had.
        words: u8,
    },
    /// The endpoint watcher stopped on its own: the service went away or the watcher failed.
    #[error("the endpoint device watcher stopped")]
    WatcherStopped,
    /// The call held more words than the service takes in one transmission
    /// (`MidiSendMessageResults.TransmissionWordCountExceeded`): nothing was sent. A message
    /// longer than `Connection::max_words_per_transmission` can never be sent.
    #[error("the message is longer than the service takes in one transmission")]
    TransmissionWordCountExceeded,
    /// The service refused the message for a reason that is not a closed connection or a
    /// full buffer.
    #[error("the service refused the message (result {bits:#x})")]
    MessageRefused {
        /// The `MidiSendMessageResults` bits the send returned.
        bits: u32,
    },
}

impl Error {
    /// The `HRESULT` the service or the runtime returned, for an error that carries one
    /// (`ApiMissing`, `Os`); `None` for the checks the binding makes itself.
    #[must_use]
    pub fn raw_os_error(&self) -> Option<i32> {
        match *self {
            Self::ApiMissing { code } | Self::Os { code, .. } => Some(code),
            _ => None,
        }
    }
}

/// The WinRT member a call failed in or was refused by, named as the API names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Operation {
    /// `MidiEndpointDeviceWatcher.Added (registering the handler)`.
    Added,
    /// `AddedDevice`.
    AddedDevice,
    /// `ConnectionId`.
    ConnectionId,
    /// `CreateEndpointConnection`.
    CreateEndpointConnection,
    /// `DeclaredFunctionBlockCount`.
    DeclaredFunctionBlockCount,
    /// `DiagnosticsLoopbackAEndpointDeviceId`.
    DiagnosticsLoopbackAEndpointDeviceId,
    /// `DiagnosticsLoopbackBEndpointDeviceId`.
    DiagnosticsLoopbackBEndpointDeviceId,
    /// `Direction`.
    Direction,
    /// `DisconnectEndpointConnection`.
    DisconnectEndpointConnection,
    /// `EndpointDeviceId`.
    EndpointDeviceId,
    /// `EnsureServiceAvailable`.
    EnsureServiceAvailable,
    /// The arguments the service called an event handler with.
    EventArguments,
    /// `FillWordArray`.
    FillWordArray,
    /// `FindAll`.
    FindAll,
    /// `FirstGroup`.
    FirstGroup,
    /// `GetDeclaredEndpointInfo`.
    GetDeclaredEndpointInfo,
    /// `GetDeclaredFunctionBlocks`.
    GetDeclaredFunctionBlocks,
    /// `GetDeclaredStreamConfiguration`.
    GetDeclaredStreamConfiguration,
    /// `GroupCount`.
    GroupCount,
    /// `GetSupportedMaxMidiWordsPerTransmission`.
    GetSupportedMaxMidiWordsPerTransmission,
    /// `HasStaticFunctionBlocks`.
    HasStaticFunctionBlocks,
    /// `Index`.
    Index,
    /// `IsActive`.
    IsActive,
    /// `MaxSystemExclusive8Streams`.
    MaxSystemExclusive8Streams,
    /// The arguments the service called the message handler with.
    MessageArguments,
    /// `MessageReceived`.
    MessageReceived,
    /// `MidiCIMessageVersionFormat`.
    MidiCIMessageVersionFormat,
    /// `MidiEndpointDeviceWatcher.Create`.
    MidiEndpointDeviceWatcherCreate,
    /// `MidiSession.Close`.
    MidiSessionClose,
    /// `MidiSession.Create`.
    MidiSessionCreate,
    /// `Name`.
    Name,
    /// `Now`.
    Now,
    /// `Number`.
    Number,
    /// `Open`.
    Open,
    /// `Protocol`.
    Protocol,
    /// `QueryInterface`.
    QueryInterface,
    /// `MidiEndpointDeviceWatcher.Removed (registering the handler)`.
    Removed,
    /// `RemoveAdded`.
    RemoveAdded,
    /// `RemoveMessageReceived`.
    RemoveMessageReceived,
    /// `RemoveRemoved`.
    RemoveRemoved,
    /// `RemoveStopped`.
    RemoveStopped,
    /// `RemoveUpdated`.
    RemoveUpdated,
    /// `RemovedDevice`.
    RemovedDevice,
    /// `RepresentsMidi10Connection`.
    RepresentsMidi10Connection,
    /// `SendMultipleMessagesWordArray`.
    SendMultipleMessagesWordArray,
    /// `SendSingleMessageWordArray`.
    SendSingleMessageWordArray,
    /// `SpecificationVersionMajor`.
    SpecificationVersionMajor,
    /// `SpecificationVersionMinor`.
    SpecificationVersionMinor,
    /// `Start`.
    Start,
    /// `Stop`.
    Stop,
    /// `MidiEndpointDeviceWatcher.Stopped (registering the handler)`.
    Stopped,
    /// `SupportsMidi10Protocol`.
    SupportsMidi10Protocol,
    /// `SupportsMidi20Protocol`.
    SupportsMidi20Protocol,
    /// `SupportsReceivingJitterReductionTimestamps`.
    SupportsReceivingJitterReductionTimestamps,
    /// `SupportsSendingJitterReductionTimestamps`.
    SupportsSendingJitterReductionTimestamps,
    /// `Timestamp`.
    Timestamp,
    /// `TimestampConstantMessageQueueMaximumFutureTicks`.
    TimestampConstantMessageQueueMaximumFutureTicks,
    /// `TimestampConstantSendImmediately`.
    TimestampConstantSendImmediately,
    /// `TimestampFrequency`.
    TimestampFrequency,
    /// `UIHint`.
    UIHint,
    /// `MidiEndpointDeviceWatcher.Updated (registering the handler)`.
    Updated,
    /// `UpdatedDevice`.
    UpdatedDevice,
    /// `IVectorView::GetAt`.
    VectorViewGetAt,
    /// `IVectorView::Size`.
    VectorViewSize,
}

impl core::fmt::Display for Operation {
    /// The member's name.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(self, f)
    }
}

/// The conversion of a failed call `operation` to its error.
pub(crate) fn call(operation: Operation) -> impl FnOnce(windows_core::Error) -> Error {
    move |e| Error::Os {
        operation,
        code: e.code().0,
    }
}
