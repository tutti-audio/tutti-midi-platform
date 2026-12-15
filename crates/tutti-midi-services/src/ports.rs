//! The endpoints the service lists, and what each declares: its Endpoint Info and Function
//! Blocks.

use windows_core::HSTRING;

use crate::call::{call, statics};
use crate::endpoint_info::{
    EndpointInfo, PlatformEndpointInfo, PlatformFunctionBlockInfo, agreed_protocol, endpoint_info,
    function_block,
};
use crate::error::call as call_error;
use crate::sys::Windows::Devices::Midi2::Diagnostics::{IMidiDiagnosticsStatics, MidiDiagnostics};
use crate::sys::Windows::Devices::Midi2::Enumeration::{
    IMidiEndpointDeviceInformationStatics, MidiEndpointDeviceInformation,
    MidiEndpointDeviceInformationFilters, MidiEndpointDeviceInformationSortOrder,
};
use crate::sys::Windows::Devices::Midi2::Enumeration::{
    MidiDeclaredEndpointInfo, MidiDeclaredStreamConfiguration, MidiFunctionBlock,
    MidiFunctionBlockDirection, MidiFunctionBlockRepresentsMidi10Connection,
    MidiFunctionBlockUIHint, MidiProtocol,
};
use crate::sys::Windows::Devices::Midi2::MidiGroup;
use crate::{Error, Operation};
use windows_collections::IVectorView;

/// Which of the service's two cross-wired diagnostic loopback endpoints an endpoint is: what
/// is sent to one arrives at the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Loopback {
    /// `MidiDiagnostics.DiagnosticsLoopbackAEndpointDeviceId`.
    A,
    /// `MidiDiagnostics.DiagnosticsLoopbackBEndpointDeviceId`.
    B,
}

/// One endpoint the service lists, with what it declares.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Endpoint {
    /// The service's endpoint device id, which `Session::connect` takes.
    pub id: String,
    /// The endpoint's name, as the service picks the one to show, the user's choice among
    /// them. It can change at any time (the watcher reports `Notification::Updated`), and it
    /// is empty until the service has received one: see `EndpointInfo::discovery_complete`.
    pub name: String,
    /// Which diagnostic loopback endpoint it is, if it is one.
    pub loopback: Option<Loopback>,
    /// What the service declares of it: its Endpoint Info, Function Blocks and agreed
    /// protocol, or why the read failed: the `Error` of the call that did, for example when
    /// the endpoint left while its properties were read. One endpoint's failed read leaves
    /// that endpoint's `info` an `Err` and does not fail the listing or the watcher.
    pub info: Result<EndpointInfo, Error>,
}

/// The ids of the two diagnostic loopback endpoints, which tell an endpoint's `loopback`.
#[derive(Clone, Debug)]
pub(crate) struct LoopbackIds {
    a: HSTRING,
    b: HSTRING,
}

impl LoopbackIds {
    /// Reads the two ids from the service's API.
    pub(crate) fn read() -> Result<Self, Error> {
        let diagnostics = statics::<MidiDiagnostics, IMidiDiagnosticsStatics>()?;
        Ok(Self {
            a: call!(
                Operation::DiagnosticsLoopbackAEndpointDeviceId,
                diagnostics,
                DiagnosticsLoopbackAEndpointDeviceId() -> HSTRING
            )?,
            b: call!(
                Operation::DiagnosticsLoopbackBEndpointDeviceId,
                diagnostics,
                DiagnosticsLoopbackBEndpointDeviceId() -> HSTRING
            )?,
        })
    }

    /// The endpoint `information` describes.
    pub(crate) fn describe(
        &self,
        information: &MidiEndpointDeviceInformation,
    ) -> Result<Endpoint, Error> {
        let id = call!(Operation::EndpointDeviceId, *information, EndpointDeviceId() -> HSTRING)?
            .to_string_lossy();
        let name = call!(Operation::Name, *information, Name() -> HSTRING)?.to_string_lossy();
        // Device interface paths compare without regard to case.
        let is = |loopback: &HSTRING| id.eq_ignore_ascii_case(&loopback.to_string_lossy());
        let loopback = if is(&self.a) {
            Some(Loopback::A)
        } else if is(&self.b) {
            Some(Loopback::B)
        } else {
            None
        };
        // One endpoint's unreadable properties leave that endpoint's `info` an `Err`, not
        // the listing, a resolve or the watcher failed.
        let info = read_endpoint_info(information);
        Ok(Endpoint {
            id,
            name,
            loopback,
            info,
        })
    }
}

/// The endpoints the service lists now: the standard UMP and MIDI 1.0 endpoints and the
/// diagnostic loopback pair, by endpoint device id.
///
/// # Errors
///
/// `Error::ApiMissing` when the API is not present, `Error::Os` when the list or an
/// endpoint's id or name cannot be read and `Error::Refused` when the service answers with no
/// list.
pub fn endpoints() -> Result<Vec<Endpoint>, Error> {
    let loopbacks = LoopbackIds::read()?;
    let information =
        statics::<MidiEndpointDeviceInformation, IMidiEndpointDeviceInformationStatics>()?;
    let list = call!(
        Operation::FindAll,
        information,
        FindAll3(
            MidiEndpointDeviceInformationSortOrder::EndpointDeviceId,
            MidiEndpointDeviceInformationFilters::AllStandardEndpoints
                | MidiEndpointDeviceInformationFilters::DiagnosticLoopback
        ) -> Option<IVectorView<MidiEndpointDeviceInformation>>
    )?
    .ok_or(Error::Refused {
        operation: Operation::FindAll,
    })?;
    // Read by index: the collection's `IntoIterator` unwraps a failed read.
    let count = list.Size().map_err(call_error(Operation::VectorViewSize))?;
    (0..count)
        .map(|index| {
            let endpoint = list
                .GetAt(index)
                .map_err(call_error(Operation::VectorViewGetAt))?;
            loopbacks.describe(&endpoint)
        })
        .collect()
}

/// The properties `information` declares.
///
/// # Errors
///
/// `Error::Os` when a read fails, the block list's reads (its size and each block) and
/// the stream configuration's included, and `Error::Refused` when the service answers with
/// no Endpoint Info, block list or block group. No stream configuration is no agreed
/// protocol.
fn read_endpoint_info(information: &MidiEndpointDeviceInformation) -> Result<EndpointInfo, Error> {
    // Read first: a true answer holds for everything read after it.
    let discovery_complete = call!(
        Operation::IsEndpointDiscoveryComplete,
        *information,
        IsEndpointDiscoveryComplete() -> bool
    )?;
    let declared = call!(
        Operation::GetDeclaredEndpointInfo,
        *information,
        GetDeclaredEndpointInfo() -> Option<MidiDeclaredEndpointInfo>
    )?
    .ok_or(Error::Refused {
        operation: Operation::GetDeclaredEndpointInfo,
    })?;
    let info = PlatformEndpointInfo {
        midi1: call!(Operation::SupportsMidi10Protocol, declared, SupportsMidi10Protocol() -> bool)?,
        midi2: call!(Operation::SupportsMidi20Protocol, declared, SupportsMidi20Protocol() -> bool)?,
        rx_jr: call!(
            Operation::SupportsReceivingJitterReductionTimestamps,
            declared,
            SupportsReceivingJitterReductionTimestamps() -> bool
        )?,
        tx_jr: call!(
            Operation::SupportsSendingJitterReductionTimestamps,
            declared,
            SupportsSendingJitterReductionTimestamps() -> bool
        )?,
        static_blocks: call!(Operation::HasStaticFunctionBlocks, declared, HasStaticFunctionBlocks() -> bool)?,
        block_count: call!(
            Operation::DeclaredFunctionBlockCount,
            declared,
            DeclaredFunctionBlockCount() -> u8
        )?,
        version_major: call!(
            Operation::SpecificationVersionMajor,
            declared,
            SpecificationVersionMajor() -> u8
        )?,
        version_minor: call!(
            Operation::SpecificationVersionMinor,
            declared,
            SpecificationVersionMinor() -> u8
        )?,
    };
    let list = call!(
        Operation::GetDeclaredFunctionBlocks,
        *information,
        GetDeclaredFunctionBlocks() -> Option<IVectorView<MidiFunctionBlock>>
    )?
    .ok_or(Error::Refused {
        operation: Operation::GetDeclaredFunctionBlocks,
    })?;
    let count = list.Size().map_err(call_error(Operation::VectorViewSize))?;
    let blocks = (0..count)
        .map(|index| {
            let block = list
                .GetAt(index)
                .map_err(call_error(Operation::VectorViewGetAt))?;
            platform_block(&block).map(|block| function_block(&block))
        })
        .collect::<Result<_, _>>()?;
    let stream = call!(
        Operation::GetDeclaredStreamConfiguration,
        *information,
        GetDeclaredStreamConfiguration() -> Option<MidiDeclaredStreamConfiguration>
    )?;
    // An endpoint with no stream configuration has agreed no protocol.
    let protocol = match stream {
        Some(stream) => {
            agreed_protocol(call!(Operation::Protocol, stream, Protocol() -> MidiProtocol)?.0)
        }
        None => None,
    };
    Ok(EndpointInfo {
        info: endpoint_info(&info),
        blocks,
        protocol,
        discovery_complete,
    })
}

/// The service's numbers of `block`.
fn platform_block(block: &MidiFunctionBlock) -> Result<PlatformFunctionBlockInfo, Error> {
    let first_group = call!(Operation::FirstGroup, *block, FirstGroup() -> Option<MidiGroup>)?
        .ok_or(Error::Refused {
            operation: Operation::FirstGroup,
        })?;
    Ok(PlatformFunctionBlockInfo {
        number: call!(Operation::Number, *block, Number() -> u8)?,
        name: call!(Operation::Name, *block, Name() -> HSTRING)?.to_string_lossy(),
        active: call!(Operation::IsActive, *block, IsActive() -> bool)?,
        direction: call!(Operation::Direction, *block, Direction() -> MidiFunctionBlockDirection)?
            .0,
        ui_hint: call!(Operation::UIHint, *block, UIHint() -> MidiFunctionBlockUIHint)?.0,
        midi1: call!(
            Operation::RepresentsMidi10Connection,
            *block,
            RepresentsMidi10Connection() -> MidiFunctionBlockRepresentsMidi10Connection
        )?
        .0,
        first_group: call!(Operation::Index, first_group, Index() -> u8)?,
        groups: call!(Operation::GroupCount, *block, GroupCount() -> u8)?,
        ci_version: call!(
            Operation::MidiCIMessageVersionFormat,
            *block,
            MidiCIMessageVersionFormat() -> u8
        )?,
        max_sysex8_streams: call!(
            Operation::MaxSystemExclusive8Streams,
            *block,
            MaxSystemExclusive8Streams() -> u8
        )?,
    })
}
