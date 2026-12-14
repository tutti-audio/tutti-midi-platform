//! The endpoints the service lists, and what each declares: its Endpoint Info and Function
//! Blocks.

use windows_core::HSTRING;

use crate::Error;
use crate::call::{call, statics};
use crate::endpoint_info::{
    Declared, PlatformBlock, PlatformInfo, agreed_protocol, endpoint_info, function_block,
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
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Endpoint {
    /// The service's endpoint device id, which `Session::connect` takes.
    pub id: String,
    /// The endpoint's name.
    pub name: String,
    /// Which diagnostic loopback endpoint it is, if it is one.
    pub loopback: Option<Loopback>,
    /// What the service declares of it: its Endpoint Info, Function Blocks and agreed
    /// protocol. `None` when the service could not answer for this endpoint, for example one
    /// that left while its properties were read.
    pub declared: Option<Declared>,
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
                "DiagnosticsLoopbackAEndpointDeviceId",
                diagnostics,
                DiagnosticsLoopbackAEndpointDeviceId() -> HSTRING
            )?,
            b: call!(
                "DiagnosticsLoopbackBEndpointDeviceId",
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
        let id =
            call!("EndpointDeviceId", *information, EndpointDeviceId() -> HSTRING)?.to_string();
        let name = call!("Name", *information, Name() -> HSTRING)?.to_string();
        // Device interface paths compare without regard to case.
        let is = |loopback: &HSTRING| id.eq_ignore_ascii_case(&loopback.to_string());
        let loopback = if is(&self.a) {
            Some(Loopback::A)
        } else if is(&self.b) {
            Some(Loopback::B)
        } else {
            None
        };
        // One endpoint's unreadable properties leave that endpoint undescribed, not the
        // listing, a resolve or a watch failed.
        let declared = read_declared(information).ok();
        Ok(Endpoint {
            id,
            name,
            loopback,
            declared,
        })
    }
}

/// The endpoints the service lists now: the standard UMP and MIDI 1.0 endpoints and the
/// diagnostic loopback pair, by endpoint device id.
///
/// # Errors
///
/// `Error::ApiMissing` when the API is not present, `Error::Call` when the list or an
/// endpoint's id or name cannot be read and `Error::Refused` when the service answers with no
/// list.
pub fn endpoints() -> Result<Vec<Endpoint>, Error> {
    let loopbacks = LoopbackIds::read()?;
    let information =
        statics::<MidiEndpointDeviceInformation, IMidiEndpointDeviceInformationStatics>()?;
    let list = call!(
        "FindAll",
        information,
        FindAll3(
            MidiEndpointDeviceInformationSortOrder::EndpointDeviceId,
            MidiEndpointDeviceInformationFilters::AllStandardEndpoints
                | MidiEndpointDeviceInformationFilters::DiagnosticLoopback
        ) -> Option<IVectorView<MidiEndpointDeviceInformation>>
    )?
    .ok_or(Error::Refused { call: "FindAll" })?;
    // Read by index: the collection's `IntoIterator` unwraps a failed read.
    let count = list.Size().map_err(call_error("IVectorView::Size"))?;
    (0..count)
        .map(|index| {
            let endpoint = list
                .GetAt(index)
                .map_err(call_error("IVectorView::GetAt"))?;
            loopbacks.describe(&endpoint)
        })
        .collect()
}

/// The properties `information` declares.
///
/// # Errors
///
/// `Error::Call` when a read fails, the block list's reads (its size and each block) and
/// the stream configuration's included, and `Error::Refused` when the service answers with
/// no Endpoint Info, block list or block group. No stream configuration is no agreed
/// protocol.
fn read_declared(information: &MidiEndpointDeviceInformation) -> Result<Declared, Error> {
    let declared = call!(
        "GetDeclaredEndpointInfo",
        *information,
        GetDeclaredEndpointInfo() -> Option<MidiDeclaredEndpointInfo>
    )?
    .ok_or(Error::Refused {
        call: "GetDeclaredEndpointInfo",
    })?;
    let info = PlatformInfo {
        midi1: call!("SupportsMidi10Protocol", declared, SupportsMidi10Protocol() -> bool)?,
        midi2: call!("SupportsMidi20Protocol", declared, SupportsMidi20Protocol() -> bool)?,
        rx_jr: call!(
            "SupportsReceivingJitterReductionTimestamps",
            declared,
            SupportsReceivingJitterReductionTimestamps() -> bool
        )?,
        tx_jr: call!(
            "SupportsSendingJitterReductionTimestamps",
            declared,
            SupportsSendingJitterReductionTimestamps() -> bool
        )?,
        static_blocks: call!("HasStaticFunctionBlocks", declared, HasStaticFunctionBlocks() -> bool)?,
        block_count: call!(
            "DeclaredFunctionBlockCount",
            declared,
            DeclaredFunctionBlockCount() -> u8
        )?,
        version_major: call!(
            "SpecificationVersionMajor",
            declared,
            SpecificationVersionMajor() -> u8
        )?,
        version_minor: call!(
            "SpecificationVersionMinor",
            declared,
            SpecificationVersionMinor() -> u8
        )?,
    };
    let list = call!(
        "GetDeclaredFunctionBlocks",
        *information,
        GetDeclaredFunctionBlocks() -> Option<IVectorView<MidiFunctionBlock>>
    )?
    .ok_or(Error::Refused {
        call: "GetDeclaredFunctionBlocks",
    })?;
    let count = list.Size().map_err(call_error("IVectorView::Size"))?;
    let blocks = (0..count)
        .map(|index| {
            let block = list
                .GetAt(index)
                .map_err(call_error("IVectorView::GetAt"))?;
            platform_block(&block).map(|block| function_block(&block))
        })
        .collect::<Result<_, _>>()?;
    let stream = call!(
        "GetDeclaredStreamConfiguration",
        *information,
        GetDeclaredStreamConfiguration() -> Option<MidiDeclaredStreamConfiguration>
    )?;
    // An endpoint with no stream configuration has agreed no protocol.
    let protocol = match stream {
        Some(stream) => agreed_protocol(call!("Protocol", stream, Protocol() -> MidiProtocol)?.0),
        None => None,
    };
    Ok(Declared {
        info: endpoint_info(&info),
        blocks,
        protocol,
    })
}

/// The service's numbers of `block`.
fn platform_block(block: &MidiFunctionBlock) -> Result<PlatformBlock, Error> {
    let first_group = call!("FirstGroup", *block, FirstGroup() -> Option<MidiGroup>)?
        .ok_or(Error::Refused { call: "FirstGroup" })?;
    Ok(PlatformBlock {
        number: call!("Number", *block, Number() -> u8)?,
        name: call!("Name", *block, Name() -> HSTRING)?.to_string(),
        active: call!("IsActive", *block, IsActive() -> bool)?,
        direction: call!("Direction", *block, Direction() -> MidiFunctionBlockDirection)?.0,
        ui_hint: call!("UIHint", *block, UIHint() -> MidiFunctionBlockUIHint)?.0,
        midi1: call!(
            "RepresentsMidi10Connection",
            *block,
            RepresentsMidi10Connection() -> MidiFunctionBlockRepresentsMidi10Connection
        )?
        .0,
        first_group: call!("Index", first_group, Index() -> u8)?,
        groups: call!("GroupCount", *block, GroupCount() -> u8)?,
        ci_version: call!(
            "MidiCIMessageVersionFormat",
            *block,
            MidiCIMessageVersionFormat() -> u8
        )?,
        max_sysex8_streams: call!(
            "MaxSystemExclusive8Streams",
            *block,
            MaxSystemExclusive8Streams() -> u8
        )?,
    })
}
