//! The error every call here returns.

use crate::endpoint_info::{Member, OutOfField};

/// Why a call into Windows MIDI Services failed.
///
/// A code is the `HRESULT` the call returned, as the signed 32-bit value Windows
/// documents it as; [`raw_os_error`](Self::raw_os_error) returns it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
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
    /// The service reported a number that is too large for the field of the spec it is read
    /// into: the service's fault, never saturated to another number.
    #[error("{operation} reported {value}, which the spec's field cannot hold")]
    OsValue {
        /// The WinRT member that reported it.
        operation: Operation,
        /// The number it reported.
        value: i32,
    },
    /// The connection is closed: by its session closing or by the service.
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
    /// The endpoint device monitor stopped on its own: the service went away or its watcher failed.
    #[error("the endpoint device monitor stopped")]
    MonitorStopped,
    /// The call carried more words than the service takes in one transmission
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
    /// The WinRT member that failed or was refused, or that reported a number the spec cannot
    /// hold (`Os`, `Refused`, `OsValue`); `None` for the others.
    #[must_use]
    pub fn operation(&self) -> Option<Operation> {
        match *self {
            Self::Os { operation, .. }
            | Self::Refused { operation }
            | Self::OsValue { operation, .. } => Some(operation),
            _ => None,
        }
    }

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

/// `ErrorKind::Other` carrying this error, so `?` takes it into an `io::Result`. A service
/// code is an `HRESULT`, not a Win32 code, so none becomes an OS error.
impl From<Error> for std::io::Error {
    fn from(error: Error) -> Self {
        Self::other(error)
    }
}

/// The WinRT member a call failed in or was refused by. `Display` names it as the API does,
/// as `Class.Member` (`MidiSession.CreateEndpointConnection`), so an error's text says which
/// call of `Windows.Devices.Midi2` it came from. A variant is named for its member, with the
/// class added where the member's name alone is not one WinRT member's
/// (`MidiSessionCreate` is `MidiSession.Create`).
///
/// A variant named for an event (`Added`) is the registration of its handler, and the one
/// named `Remove` and the event (`RemoveAdded`) is its removal; `Display` adds
/// `(registering the handler)` or `(removing the handler)` to the event's name.
/// A variant named `Set` and a property (`SetNumber`) writes the property, and `Display` adds
/// `(writing it)`.
/// `EventArguments` and `MessageArguments` are not members of the API: they are the reads of
/// the arguments an event handler is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Operation {
    /// `MidiEndpointDeviceWatcher.Added`, registering the handler.
    Added,
    /// `MidiEndpointConnection.AddMessageProcessingPlugin`.
    AddMessageProcessingPlugin,
    /// `MidiEndpointDeviceInformationAddedEventArgs.AddedDevice`.
    AddedDevice,
    /// `IMidiEndpointConnectionSource.ConnectionId`.
    ConnectionId,
    /// `MidiEndpointDeviceInformation.CreateFromEndpointDeviceId`.
    CreateFromEndpointDeviceId,
    /// `MidiSession.CreateEndpointConnection`.
    CreateEndpointConnection,
    /// `MidiVirtualDeviceManager.CreateVirtualDevice`.
    CreateVirtualDevice,
    /// `MidiDeclaredEndpointInfo.DeclaredFunctionBlockCount`.
    DeclaredFunctionBlockCount,
    /// `MidiVirtualDevice.DeviceEndpointDeviceId`.
    DeviceEndpointDeviceId,
    /// `MidiDeclaredDeviceIdentity.DeviceFamilyLsb`.
    DeviceFamilyLsb,
    /// `MidiDeclaredDeviceIdentity.DeviceFamilyMsb`.
    DeviceFamilyMsb,
    /// `MidiDeclaredDeviceIdentity.DeviceFamilyModelNumberLsb`.
    DeviceFamilyModelNumberLsb,
    /// `MidiDeclaredDeviceIdentity.DeviceFamilyModelNumberMsb`.
    DeviceFamilyModelNumberMsb,
    /// `MidiFunctionBlock.Direction`.
    Direction,
    /// `MidiSession.DisconnectEndpointConnection`.
    DisconnectEndpointConnection,
    /// `IMidiEndpointConnectionSource.EndpointDeviceDisconnected`, registering the handler.
    EndpointDeviceDisconnected,
    /// `IMidiEndpointConnectionSource.EndpointDeviceReconnected`, registering the handler.
    EndpointDeviceReconnected,
    /// `MidiEndpointDeviceInformation.EndpointDeviceId`.
    EndpointDeviceId,
    /// `MidiEndpointDeviceWatcher.EnumerationCompleted`, registering the handler.
    EnumerationCompleted,
    /// `MidiApi.EnsureServiceAvailable`.
    EnsureServiceAvailable,
    /// The arguments of the event handlers of `MidiEndpointDeviceWatcher`.
    EventArguments,
    /// `MidiMessageReceivedEventArgs.FillWordArray`.
    FillWordArray,
    /// `MidiEndpointDeviceInformation.FindAll`.
    FindAll,
    /// `MidiFunctionBlock.FirstGroup`.
    FirstGroup,
    /// `MidiVirtualDeviceCreationConfig.FunctionBlocks`.
    FunctionBlocks,
    /// `MidiEndpointDeviceInformation.GetDeclaredDeviceIdentity`.
    GetDeclaredDeviceIdentity,
    /// `MidiEndpointDeviceInformation.GetDeclaredEndpointInfo`.
    GetDeclaredEndpointInfo,
    /// `MidiEndpointDeviceInformation.GetDeclaredFunctionBlocks`.
    GetDeclaredFunctionBlocks,
    /// `MidiEndpointDeviceInformation.GetDeclaredStreamConfiguration`.
    GetDeclaredStreamConfiguration,
    /// `MidiEndpointDeviceInformation.GetGroupTerminalBlocks`.
    GetGroupTerminalBlocks,
    /// `MidiFunctionBlock.GroupCount`.
    GroupCount,
    /// `MidiGroupTerminalBlock.Protocol`.
    GroupTerminalBlockProtocol,
    /// `MidiGroupTerminalBlock.Number`.
    GroupTerminalBlockNumber,
    /// `MidiGroupTerminalBlock.Name`.
    GroupTerminalBlockName,
    /// `MidiGroupTerminalBlock.GroupCount`.
    GroupTerminalBlockGroupCount,
    /// `MidiGroupTerminalBlock.FirstGroup`.
    GroupTerminalBlockFirstGroup,
    /// `MidiGroupTerminalBlock.Direction`.
    GroupTerminalBlockDirection,
    /// `MidiEndpointConnectionSettings.CreateInstance`.
    MidiEndpointConnectionSettingsCreateInstance,
    /// `MidiEndpointConnection.GetSupportedMaxMidiWordsPerTransmission`.
    GetSupportedMaxMidiWordsPerTransmission,
    /// `MidiDeclaredEndpointInfo.HasStaticFunctionBlocks`.
    HasStaticFunctionBlocks,
    /// `MidiGroup.Index`.
    Index,
    /// `MidiEndpointDeviceInformation.IsEndpointDiscoveryComplete`.
    IsEndpointDiscoveryComplete,
    /// `MidiFunctionBlock.IsActive`.
    IsActive,
    /// `MidiGroupTerminalBlock.MaxDeviceInputBandwidthIn4KBitsPerSecondUnits`.
    MaxDeviceInputBandwidthIn4KBitsPerSecondUnits,
    /// `MidiGroupTerminalBlock.MaxDeviceOutputBandwidthIn4KBitsPerSecondUnits`.
    MaxDeviceOutputBandwidthIn4KBitsPerSecondUnits,
    /// `MidiFunctionBlock.MaxSystemExclusive8Streams`.
    MaxSystemExclusive8Streams,
    /// The arguments of the `MidiEndpointConnection.MessageReceived` handler.
    MessageArguments,
    /// `MidiEndpointConnection.MessageReceived`, registering the handler.
    MessageReceived,
    /// `MidiFunctionBlock.MidiCIMessageVersionFormat`.
    MidiCIMessageVersionFormat,
    /// `MidiDeclaredDeviceIdentity.CreateInstance`.
    MidiDeclaredDeviceIdentityCreateInstance,
    /// `MidiDeclaredEndpointInfo.CreateInstance`.
    MidiDeclaredEndpointInfoCreateInstance,
    /// `MidiEndpointDeviceWatcher.Create`.
    MidiEndpointDeviceWatcherCreate,
    /// `MidiFunctionBlock.CreateInstance`.
    MidiFunctionBlockCreateInstance,
    /// `MidiGroup.CreateInstance`.
    MidiGroupCreateInstance,
    /// `MidiSession.Close`.
    MidiSessionClose,
    /// `MidiSession.Create`.
    MidiSessionCreate,
    /// `MidiVirtualDeviceCreationConfig.CreateInstance`.
    MidiVirtualDeviceCreationConfigCreateInstance,
    /// `MidiEndpointDeviceInformation.Name` or `MidiFunctionBlock.Name`.
    Name,
    /// `MidiClock.Now`.
    Now,
    /// `MidiFunctionBlock.Number`.
    Number,
    /// `MidiEndpointConnection.Open`.
    Open,
    /// `MidiDeclaredEndpointInfo.ProductInstanceId`.
    ProductInstanceId,
    /// `MidiDeclaredStreamConfiguration.Protocol`.
    Protocol,
    /// `QueryInterface`.
    QueryInterface,
    /// `MidiEndpointDeviceWatcher.Removed`, registering the handler.
    Removed,
    /// `MidiEndpointDeviceWatcher.Added`, removing the handler.
    RemoveAdded,
    /// `IMidiEndpointConnectionSource.EndpointDeviceDisconnected`, removing the handler.
    RemoveEndpointDeviceDisconnected,
    /// `IMidiEndpointConnectionSource.EndpointDeviceReconnected`, removing the handler.
    RemoveEndpointDeviceReconnected,
    /// `MidiEndpointConnection.MessageReceived`, removing the handler.
    RemoveMessageReceived,
    /// `MidiEndpointDeviceWatcher.EnumerationCompleted`, removing the handler.
    RemoveEnumerationCompleted,
    /// `MidiEndpointDeviceWatcher.Removed`, removing the handler.
    RemoveRemoved,
    /// `MidiEndpointDeviceWatcher.Stopped`, removing the handler.
    RemoveStopped,
    /// `MidiEndpointDeviceWatcher.Updated`, removing the handler.
    RemoveUpdated,
    /// `MidiEndpointDeviceInformationRemovedEventArgs.RemovedDevice`.
    RemovedDevice,
    /// `MidiFunctionBlock.RepresentsMidi10Connection`.
    RepresentsMidi10Connection,
    /// `MidiEndpointConnection.SendMultipleMessagesWordArray`.
    SendMultipleMessagesWordArray,
    /// `MidiEndpointConnection.SendSingleMessageWordArray`.
    SendSingleMessageWordArray,
    /// `MidiVirtualDeviceCreationConfig.CreateOnlyUmpEndpoints`, writing it.
    SetCreateOnlyUmpEndpoints,
    /// `MidiFunctionBlock.Direction`, writing it.
    SetDirection,
    /// `MidiFunctionBlock.FirstGroup`, writing it.
    SetFirstGroup,
    /// `MidiFunctionBlock.GroupCount`, writing it.
    SetGroupCount,
    /// `MidiFunctionBlock.IsActive`, writing it.
    SetIsActive,
    /// `MidiFunctionBlock.MaxSystemExclusive8Streams`, writing it.
    SetMaxSystemExclusive8Streams,
    /// `MidiFunctionBlock.MidiCIMessageVersionFormat`, writing it.
    SetMidiCIMessageVersionFormat,
    /// `MidiFunctionBlock.Name`, writing it.
    SetName,
    /// `MidiFunctionBlock.Number`, writing it.
    SetNumber,
    /// `MidiFunctionBlock.RepresentsMidi10Connection`, writing it.
    SetRepresentsMidi10Connection,
    /// `MidiFunctionBlock.UIHint`, writing it.
    SetUIHint,
    /// `MidiDeclaredDeviceIdentity.SoftwareRevisionLevel`.
    SoftwareRevisionLevel,
    /// `MidiDeclaredEndpointInfo.SpecificationVersionMajor`.
    SpecificationVersionMajor,
    /// `MidiDeclaredEndpointInfo.SpecificationVersionMinor`.
    SpecificationVersionMinor,
    /// `MidiEndpointDeviceWatcher.Start`.
    Start,
    /// `MidiEndpointDeviceWatcher.Stop`.
    Stop,
    /// `MidiEndpointDeviceWatcher.Stopped`, registering the handler.
    Stopped,
    /// `MidiDeclaredEndpointInfo.SupportsMidi10Protocol`.
    SupportsMidi10Protocol,
    /// `MidiDeclaredEndpointInfo.SupportsMidi20Protocol`.
    SupportsMidi20Protocol,
    /// `MidiDeclaredEndpointInfo.SupportsReceivingJitterReductionTimestamps`.
    SupportsReceivingJitterReductionTimestamps,
    /// `MidiDeclaredEndpointInfo.SupportsSendingJitterReductionTimestamps`.
    SupportsSendingJitterReductionTimestamps,
    /// `MidiDeclaredDeviceIdentity.SystemExclusiveId`.
    SystemExclusiveId,
    /// `MidiMessageReceivedEventArgs.Timestamp`.
    Timestamp,
    /// `MidiClock.TimestampConstantMessageQueueMaximumFutureTicks`.
    TimestampConstantMessageQueueMaximumFutureTicks,
    /// `MidiClock.TimestampConstantSendImmediately`.
    TimestampConstantSendImmediately,
    /// `MidiClock.TimestampFrequency`.
    TimestampFrequency,
    /// `MidiFunctionBlock.UIHint`.
    UIHint,
    /// `MidiEndpointDeviceWatcher.Updated`, registering the handler.
    Updated,
    /// `MidiEndpointDeviceInformationUpdatedEventArgs.UpdatedDevice`.
    UpdatedDevice,
    /// `IVector.Append`.
    VectorAppend,
    /// `IVectorView.GetAt`.
    VectorViewGetAt,
    /// `IVectorView.Size`.
    VectorViewSize,
}

impl Operation {
    /// The member as `Class.Member`, which `Display` writes: the name Microsoft's reference gives
    /// it, with a note in parentheses for a handler's registration or removal.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Added => "MidiEndpointDeviceWatcher.Added (registering the handler)",
            Self::AddedDevice => "MidiEndpointDeviceInformationAddedEventArgs.AddedDevice",
            Self::ConnectionId => "IMidiEndpointConnectionSource.ConnectionId",
            Self::CreateFromEndpointDeviceId => {
                "MidiEndpointDeviceInformation.CreateFromEndpointDeviceId"
            }
            Self::CreateEndpointConnection => "MidiSession.CreateEndpointConnection",
            Self::DeclaredFunctionBlockCount => {
                "MidiDeclaredEndpointInfo.DeclaredFunctionBlockCount"
            }
            Self::DeviceFamilyLsb => "MidiDeclaredDeviceIdentity.DeviceFamilyLsb",
            Self::DeviceFamilyMsb => "MidiDeclaredDeviceIdentity.DeviceFamilyMsb",
            Self::DeviceFamilyModelNumberLsb => {
                "MidiDeclaredDeviceIdentity.DeviceFamilyModelNumberLsb"
            }
            Self::DeviceFamilyModelNumberMsb => {
                "MidiDeclaredDeviceIdentity.DeviceFamilyModelNumberMsb"
            }
            Self::Direction => "MidiFunctionBlock.Direction",
            Self::DisconnectEndpointConnection => "MidiSession.DisconnectEndpointConnection",
            Self::EndpointDeviceId => "MidiEndpointDeviceInformation.EndpointDeviceId",
            Self::EnsureServiceAvailable => "MidiApi.EnsureServiceAvailable",
            Self::EnumerationCompleted => {
                "MidiEndpointDeviceWatcher.EnumerationCompleted (registering the handler)"
            }
            Self::RemoveEnumerationCompleted => {
                "MidiEndpointDeviceWatcher.EnumerationCompleted (removing the handler)"
            }
            Self::EndpointDeviceDisconnected => {
                "IMidiEndpointConnectionSource.EndpointDeviceDisconnected (registering the handler)"
            }
            Self::EndpointDeviceReconnected => {
                "IMidiEndpointConnectionSource.EndpointDeviceReconnected (registering the handler)"
            }
            Self::RemoveEndpointDeviceDisconnected => {
                "IMidiEndpointConnectionSource.EndpointDeviceDisconnected (removing the handler)"
            }
            Self::RemoveEndpointDeviceReconnected => {
                "IMidiEndpointConnectionSource.EndpointDeviceReconnected (removing the handler)"
            }
            Self::MidiEndpointConnectionSettingsCreateInstance => {
                "MidiEndpointConnectionSettings.CreateInstance"
            }
            Self::EventArguments => "MidiEndpointDeviceWatcher event arguments",
            Self::FillWordArray => "MidiMessageReceivedEventArgs.FillWordArray",
            Self::FindAll => "MidiEndpointDeviceInformation.FindAll",
            Self::FirstGroup => "MidiFunctionBlock.FirstGroup",
            Self::GetDeclaredDeviceIdentity => {
                "MidiEndpointDeviceInformation.GetDeclaredDeviceIdentity"
            }
            Self::GetDeclaredEndpointInfo => {
                "MidiEndpointDeviceInformation.GetDeclaredEndpointInfo"
            }
            Self::GetDeclaredFunctionBlocks => {
                "MidiEndpointDeviceInformation.GetDeclaredFunctionBlocks"
            }
            Self::GetDeclaredStreamConfiguration => {
                "MidiEndpointDeviceInformation.GetDeclaredStreamConfiguration"
            }
            Self::GetGroupTerminalBlocks => "MidiEndpointDeviceInformation.GetGroupTerminalBlocks",

            Self::GroupCount => "MidiFunctionBlock.GroupCount",
            Self::GroupTerminalBlockProtocol => "MidiGroupTerminalBlock.Protocol",
            Self::GroupTerminalBlockNumber => "MidiGroupTerminalBlock.Number",
            Self::GroupTerminalBlockName => "MidiGroupTerminalBlock.Name",
            Self::GroupTerminalBlockGroupCount => "MidiGroupTerminalBlock.GroupCount",
            Self::GroupTerminalBlockFirstGroup => "MidiGroupTerminalBlock.FirstGroup",
            Self::GroupTerminalBlockDirection => "MidiGroupTerminalBlock.Direction",
            Self::GetSupportedMaxMidiWordsPerTransmission => {
                "MidiEndpointConnection.GetSupportedMaxMidiWordsPerTransmission"
            }
            Self::HasStaticFunctionBlocks => "MidiDeclaredEndpointInfo.HasStaticFunctionBlocks",
            Self::Index => "MidiGroup.Index",
            Self::IsEndpointDiscoveryComplete => {
                "MidiEndpointDeviceInformation.IsEndpointDiscoveryComplete"
            }
            Self::IsActive => "MidiFunctionBlock.IsActive",
            Self::MaxDeviceInputBandwidthIn4KBitsPerSecondUnits => {
                "MidiGroupTerminalBlock.MaxDeviceInputBandwidthIn4KBitsPerSecondUnits"
            }
            Self::MaxDeviceOutputBandwidthIn4KBitsPerSecondUnits => {
                "MidiGroupTerminalBlock.MaxDeviceOutputBandwidthIn4KBitsPerSecondUnits"
            }
            Self::MaxSystemExclusive8Streams => "MidiFunctionBlock.MaxSystemExclusive8Streams",
            Self::MessageArguments => "MidiEndpointConnection.MessageReceived arguments",
            Self::MessageReceived => {
                "MidiEndpointConnection.MessageReceived (registering the handler)"
            }
            Self::MidiCIMessageVersionFormat => "MidiFunctionBlock.MidiCIMessageVersionFormat",
            Self::MidiEndpointDeviceWatcherCreate => "MidiEndpointDeviceWatcher.Create",
            Self::MidiSessionClose => "MidiSession.Close",
            Self::MidiSessionCreate => "MidiSession.Create",
            Self::Name => "Name",
            Self::Now => "MidiClock.Now",
            Self::Number => "MidiFunctionBlock.Number",
            Self::Open => "MidiEndpointConnection.Open",
            Self::ProductInstanceId => "MidiDeclaredEndpointInfo.ProductInstanceId",
            Self::Protocol => "MidiDeclaredStreamConfiguration.Protocol",
            Self::QueryInterface => "QueryInterface",
            Self::Removed => "MidiEndpointDeviceWatcher.Removed (registering the handler)",
            Self::RemoveAdded => "MidiEndpointDeviceWatcher.Added (removing the handler)",
            Self::RemoveMessageReceived => {
                "MidiEndpointConnection.MessageReceived (removing the handler)"
            }
            Self::RemoveRemoved => "MidiEndpointDeviceWatcher.Removed (removing the handler)",
            Self::RemoveStopped => "MidiEndpointDeviceWatcher.Stopped (removing the handler)",
            Self::RemoveUpdated => "MidiEndpointDeviceWatcher.Updated (removing the handler)",
            Self::RemovedDevice => "MidiEndpointDeviceInformationRemovedEventArgs.RemovedDevice",
            Self::RepresentsMidi10Connection => "MidiFunctionBlock.RepresentsMidi10Connection",
            Self::SendMultipleMessagesWordArray => {
                "MidiEndpointConnection.SendMultipleMessagesWordArray"
            }
            Self::SendSingleMessageWordArray => "MidiEndpointConnection.SendSingleMessageWordArray",
            Self::SoftwareRevisionLevel => "MidiDeclaredDeviceIdentity.SoftwareRevisionLevel",
            Self::SpecificationVersionMajor => "MidiDeclaredEndpointInfo.SpecificationVersionMajor",
            Self::SpecificationVersionMinor => "MidiDeclaredEndpointInfo.SpecificationVersionMinor",
            Self::Start => "MidiEndpointDeviceWatcher.Start",
            Self::Stop => "MidiEndpointDeviceWatcher.Stop",
            Self::Stopped => "MidiEndpointDeviceWatcher.Stopped (registering the handler)",
            Self::SupportsMidi10Protocol => "MidiDeclaredEndpointInfo.SupportsMidi10Protocol",
            Self::SupportsMidi20Protocol => "MidiDeclaredEndpointInfo.SupportsMidi20Protocol",
            Self::SupportsReceivingJitterReductionTimestamps => {
                "MidiDeclaredEndpointInfo.SupportsReceivingJitterReductionTimestamps"
            }
            Self::SupportsSendingJitterReductionTimestamps => {
                "MidiDeclaredEndpointInfo.SupportsSendingJitterReductionTimestamps"
            }
            Self::SystemExclusiveId => "MidiDeclaredDeviceIdentity.SystemExclusiveId",

            Self::Timestamp => "MidiMessageReceivedEventArgs.Timestamp",
            Self::TimestampConstantMessageQueueMaximumFutureTicks => {
                "MidiClock.TimestampConstantMessageQueueMaximumFutureTicks"
            }
            Self::TimestampConstantSendImmediately => "MidiClock.TimestampConstantSendImmediately",
            Self::TimestampFrequency => "MidiClock.TimestampFrequency",
            Self::UIHint => "MidiFunctionBlock.UIHint",
            Self::Updated => "MidiEndpointDeviceWatcher.Updated (registering the handler)",
            Self::UpdatedDevice => "MidiEndpointDeviceInformationUpdatedEventArgs.UpdatedDevice",
            Self::AddMessageProcessingPlugin => "MidiEndpointConnection.AddMessageProcessingPlugin",
            Self::CreateVirtualDevice => "MidiVirtualDeviceManager.CreateVirtualDevice",
            Self::DeviceEndpointDeviceId => "MidiVirtualDevice.DeviceEndpointDeviceId",
            Self::FunctionBlocks => "MidiVirtualDeviceCreationConfig.FunctionBlocks",
            Self::MidiDeclaredDeviceIdentityCreateInstance => {
                "MidiDeclaredDeviceIdentity.CreateInstance"
            }
            Self::MidiDeclaredEndpointInfoCreateInstance => {
                "MidiDeclaredEndpointInfo.CreateInstance"
            }
            Self::MidiFunctionBlockCreateInstance => "MidiFunctionBlock.CreateInstance",
            Self::MidiGroupCreateInstance => "MidiGroup.CreateInstance",
            Self::MidiVirtualDeviceCreationConfigCreateInstance => {
                "MidiVirtualDeviceCreationConfig.CreateInstance"
            }
            Self::SetCreateOnlyUmpEndpoints => {
                "MidiVirtualDeviceCreationConfig.CreateOnlyUmpEndpoints (writing it)"
            }
            Self::SetDirection => "MidiFunctionBlock.Direction (writing it)",
            Self::SetFirstGroup => "MidiFunctionBlock.FirstGroup (writing it)",
            Self::SetGroupCount => "MidiFunctionBlock.GroupCount (writing it)",
            Self::SetIsActive => "MidiFunctionBlock.IsActive (writing it)",
            Self::SetMaxSystemExclusive8Streams => {
                "MidiFunctionBlock.MaxSystemExclusive8Streams (writing it)"
            }
            Self::SetMidiCIMessageVersionFormat => {
                "MidiFunctionBlock.MidiCIMessageVersionFormat (writing it)"
            }
            Self::SetName => "MidiFunctionBlock.Name (writing it)",
            Self::SetNumber => "MidiFunctionBlock.Number (writing it)",
            Self::SetRepresentsMidi10Connection => {
                "MidiFunctionBlock.RepresentsMidi10Connection (writing it)"
            }
            Self::SetUIHint => "MidiFunctionBlock.UIHint (writing it)",
            Self::VectorAppend => "IVector.Append",
            Self::VectorViewGetAt => "IVectorView.GetAt",
            Self::VectorViewSize => "IVectorView.Size",
        }
    }
}

impl core::fmt::Display for Operation {
    /// The member as [`name`](Self::name) gives it.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.name())
    }
}

/// A number the service reported that is too large for its field: the member that reported it.
impl From<OutOfField> for Error {
    fn from(out: OutOfField) -> Self {
        Self::OsValue {
            operation: match out.member {
                Member::Direction => Operation::Direction,
                Member::RepresentsMidi10Connection => Operation::RepresentsMidi10Connection,
                Member::UIHint => Operation::UIHint,
            },
            value: out.value,
        }
    }
}

impl Error {
    /// The conversion of a failed call `operation` to its error.
    pub(crate) fn os_failure(operation: Operation) -> impl FnOnce(windows_core::Error) -> Error {
        move |e| Self::Os {
            operation,
            code: e.code().0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **`Operation::name` is the text `Display` writes**, a `'static` string a caller can keep.
    #[test]
    fn an_operation_names_its_member_as_display_does() {
        let name: &'static str = Operation::CreateEndpointConnection.name();
        assert_eq!(name, "MidiSession.CreateEndpointConnection");
        assert_eq!(Operation::Open.to_string(), Operation::Open.name());
    }

    /// **An error's text names the WinRT member as `Class.Member`**, the one a reader finds in
    /// Microsoft's reference, with the `HRESULT` of a failure.
    #[test]
    fn an_error_names_the_winrt_member() {
        let failed = Error::Os {
            operation: Operation::CreateEndpointConnection,
            code: 0x8000_4005_u32.cast_signed(),
        };
        assert_eq!(
            failed.to_string(),
            "MidiSession.CreateEndpointConnection failed (0x80004005)"
        );
        let refused = Error::Refused {
            operation: Operation::Open,
        };
        assert_eq!(
            refused.to_string(),
            "MidiEndpointConnection.Open was refused"
        );
    }

    /// An error of a call names the member; the others name none.
    #[test]
    fn operation_is_the_member_an_error_names() {
        let operation = Operation::MidiSessionCreate;
        for error in [
            Error::Os { operation, code: 1 },
            Error::Refused { operation },
            Error::OsValue {
                operation,
                value: 300,
            },
        ] {
            assert_eq!(error.operation(), Some(operation), "{error}");
        }
        assert_eq!(Error::ApiMissing { code: 1 }.operation(), None);
        assert_eq!(Error::Closed.operation(), None);
    }

    /// Only the errors that carry an `HRESULT` answer `raw_os_error`; the checks the binding
    /// makes itself (every other variant) have none.
    #[test]
    fn only_an_error_with_an_hresult_has_a_raw_os_error() {
        assert_eq!(
            Error::ApiMissing { code: -2147221164 }.raw_os_error(),
            Some(-2147221164)
        );
        assert_eq!(
            Error::Os {
                operation: Operation::Open,
                code: -2147024891,
            }
            .raw_os_error(),
            Some(-2147024891)
        );
        for error in [
            Error::ServiceUnavailable,
            Error::Refused {
                operation: Operation::Open,
            },
            Error::Closed,
            Error::BufferFull,
            Error::ZeroClockFrequency,
            Error::TimestampOutOfRange,
            Error::NotAMessage { words: 5 },
            Error::MonitorStopped,
            Error::TransmissionWordCountExceeded,
            Error::MessageRefused { bits: 0x40 },
            Error::OsValue {
                operation: Operation::UIHint,
                value: 4,
            },
        ] {
            assert_eq!(error.raw_os_error(), None, "{error}");
        }
    }

    /// A failed WinRT call becomes the `Os` error of its member, with the call's `HRESULT`.
    #[test]
    fn a_failed_call_is_the_os_error_of_its_member_with_its_hresult() {
        let failed = windows_core::Error::from(windows_core::HRESULT(-2147024891));
        assert_eq!(
            Error::os_failure(Operation::Open)(failed),
            Error::Os {
                operation: Operation::Open,
                code: -2147024891,
            }
        );
    }

    /// A number too large for its field is the `OsValue` error of the member that reported it.
    #[test]
    fn an_out_of_field_number_is_the_os_value_error_of_its_member() {
        for (member, operation) in [
            (Member::Direction, Operation::Direction),
            (
                Member::RepresentsMidi10Connection,
                Operation::RepresentsMidi10Connection,
            ),
            (Member::UIHint, Operation::UIHint),
        ] {
            assert_eq!(
                Error::from(OutOfField { member, value: 300 }),
                Error::OsValue {
                    operation,
                    value: 300
                }
            );
        }
    }

    #[test]
    fn an_error_converts_to_an_other_io_error_that_keeps_the_text() {
        for error in [
            Error::Closed,
            Error::Os {
                operation: Operation::Open,
                code: -2147024891,
            },
        ] {
            let text = error.to_string();
            let converted = std::io::Error::from(error);
            assert_eq!(converted.kind(), std::io::ErrorKind::Other);
            assert_eq!(converted.raw_os_error(), None);
            assert_eq!(converted.to_string(), text);
        }
    }
}
