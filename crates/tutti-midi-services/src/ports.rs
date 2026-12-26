//! The endpoints the service lists, and what each declares: its Endpoint Info and Function
//! Blocks.

use tutti_ump::discovery::EndpointReport;
use tutti_ump::reserved::MaybeReserved;
use windows_core::HSTRING;

use crate::call::{abi, call, statics};
use crate::endpoint_info::{
    EndpointInfo, PlatformDeviceIdentity, PlatformEndpointInfo, PlatformFunctionBlockInfo,
    PlatformGroupTerminalBlock, agreed_protocol, device_identity, endpoint_info, function_block,
    group_terminal_block, product_instance_id,
};
use crate::sys::Windows::Devices::Midi2::Enumeration::{
    IMidiEndpointDeviceInformationStatics, MidiEndpointDeviceInformation,
    MidiEndpointDeviceInformationFilters, MidiEndpointDeviceInformationSortOrder,
};
use crate::sys::Windows::Devices::Midi2::Enumeration::{
    MidiDeclaredDeviceIdentity, MidiDeclaredEndpointInfo, MidiDeclaredStreamConfiguration,
    MidiFunctionBlock, MidiFunctionBlockDirection, MidiFunctionBlockRepresentsMidi10Connection,
    MidiFunctionBlockUIHint, MidiGroupTerminalBlock, MidiGroupTerminalBlockDirection,
    MidiGroupTerminalBlockProtocol, MidiProtocol,
};
use crate::sys::Windows::Devices::Midi2::MidiGroup;
use crate::{Error, Operation};
use windows_collections::IVectorView;

/// One endpoint the service lists, with what it declares.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Endpoint {
    /// The service's endpoint device id, which `Session::connect` takes.
    pub id: String,
    /// The endpoint's name, as the service picks the one to show, the user's choice among
    /// them. It can change at any time (the watcher reports `Notification::Updated`), and it
    /// is empty until the service has received one: see `EndpointInfo::discovery_complete`.
    pub name: String,
    /// What the service declares of it: its Endpoint Info, Function Blocks and agreed
    /// protocol, or why the read failed: the `Error` of the call that did, for example when
    /// the endpoint left while its properties were read. One endpoint's failed read leaves
    /// that endpoint's `info` an `Err` and does not fail the listing or the watcher.
    pub info: Result<EndpointInfo, Error>,
}

/// The endpoint `information` describes.
pub(crate) fn read_endpoint(
    information: &MidiEndpointDeviceInformation,
) -> Result<Endpoint, Error> {
    let id = call!(Operation::EndpointDeviceId, *information, EndpointDeviceId() -> HSTRING)?
        .to_string_lossy();
    let name = call!(Operation::Name, *information, Name() -> HSTRING)?.to_string_lossy();
    // One endpoint's unreadable properties leave that endpoint's `info` an `Err`, not
    // the listing, a lookup or the watcher failed.
    let info = read_endpoint_info(information);
    Ok(Endpoint { id, name, info })
}

/// The endpoints the service lists now that match `filters`, by endpoint device id.
/// `MidiEndpointDeviceInformationFilters::AllStandardEndpoints` is the usual choice; the
/// filters combine with `|`.
///
/// # Errors
///
/// `Error::ApiMissing` when the API is not present, `Error::Os` when the list or an
/// endpoint's id or name cannot be read and `Error::Refused` when the service answers with no
/// list.
pub fn endpoints(filters: MidiEndpointDeviceInformationFilters) -> Result<Vec<Endpoint>, Error> {
    let information =
        statics::<MidiEndpointDeviceInformation, IMidiEndpointDeviceInformationStatics>()?;
    let list = call!(
        Operation::FindAll,
        information,
        FindAll3(
            MidiEndpointDeviceInformationSortOrder::EndpointDeviceId,
            filters
        ) -> Option<IVectorView<MidiEndpointDeviceInformation>>
    )?
    .ok_or(Error::Refused {
        operation: Operation::FindAll,
    })?;
    // Read by index: the collection's `IntoIterator` unwraps a failed read.
    let count = list
        .Size()
        .map_err(Error::os_failure(Operation::VectorViewSize))?;
    (0..count)
        .map(|index| {
            let endpoint = list
                .GetAt(index)
                .map_err(Error::os_failure(Operation::VectorViewGetAt))?;
            read_endpoint(&endpoint)
        })
        .collect()
}

/// The endpoint with the endpoint device id `id`, or `None` when the service has none.
///
/// # Errors
///
/// `Error::ApiMissing` when the API is not present and `Error::Os` when the lookup, or the
/// endpoint's id or name, cannot be read.
pub fn endpoint(id: &str) -> Result<Option<Endpoint>, Error> {
    let information =
        statics::<MidiEndpointDeviceInformation, IMidiEndpointDeviceInformationStatics>()?;
    let id = HSTRING::from(id);
    call!(
        Operation::CreateFromEndpointDeviceId,
        information,
        CreateFromEndpointDeviceId(abi(&id)) -> Option<MidiEndpointDeviceInformation>
    )?
    .map(|found| read_endpoint(&found))
    .transpose()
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
    let declared_info = call!(
        Operation::GetDeclaredEndpointInfo,
        *information,
        GetDeclaredEndpointInfo() -> Option<MidiDeclaredEndpointInfo>
    )?
    .ok_or(Error::Refused {
        operation: Operation::GetDeclaredEndpointInfo,
    })?;
    let info = PlatformEndpointInfo {
        midi1: call!(Operation::SupportsMidi10Protocol, declared_info, SupportsMidi10Protocol() -> bool)?,
        midi2: call!(Operation::SupportsMidi20Protocol, declared_info, SupportsMidi20Protocol() -> bool)?,
        rx_jr: call!(
            Operation::SupportsReceivingJitterReductionTimestamps,
            declared_info,
            SupportsReceivingJitterReductionTimestamps() -> bool
        )?,
        tx_jr: call!(
            Operation::SupportsSendingJitterReductionTimestamps,
            declared_info,
            SupportsSendingJitterReductionTimestamps() -> bool
        )?,
        static_blocks: call!(Operation::HasStaticFunctionBlocks, declared_info, HasStaticFunctionBlocks() -> bool)?,
        block_count: call!(
            Operation::DeclaredFunctionBlockCount,
            declared_info,
            DeclaredFunctionBlockCount() -> u8
        )?,
        version_major: call!(
            Operation::SpecificationVersionMajor,
            declared_info,
            SpecificationVersionMajor() -> u8
        )?,
        version_minor: call!(
            Operation::SpecificationVersionMinor,
            declared_info,
            SpecificationVersionMinor() -> u8
        )?,
    };
    let product_instance_id = product_instance_id(
        &call!(Operation::ProductInstanceId, declared_info, ProductInstanceId() -> HSTRING)?
            .to_string_lossy(),
    );
    // An endpoint that declares no identity has none: the service answers with no object.
    let identity = call!(
        Operation::GetDeclaredDeviceIdentity,
        *information,
        GetDeclaredDeviceIdentity() -> Option<MidiDeclaredDeviceIdentity>
    )?
    .map(|identity| platform_identity(&identity))
    .transpose()?
    .and_then(|identity| device_identity(&identity));
    let list = call!(
        Operation::GetDeclaredFunctionBlocks,
        *information,
        GetDeclaredFunctionBlocks() -> Option<IVectorView<MidiFunctionBlock>>
    )?
    .ok_or(Error::Refused {
        operation: Operation::GetDeclaredFunctionBlocks,
    })?;
    let count = list
        .Size()
        .map_err(Error::os_failure(Operation::VectorViewSize))?;
    let blocks = (0..count)
        .map(|index| {
            let block = list
                .GetAt(index)
                .map_err(Error::os_failure(Operation::VectorViewGetAt))?;
            platform_block(&block).and_then(|block| Ok(function_block(&block)?))
        })
        .collect::<Result<_, _>>()?;
    // An endpoint with no Group Terminal Blocks, which only USB devices have, may answer with
    // no list.
    let group_terminal_blocks = match call!(
        Operation::GetGroupTerminalBlocks,
        *information,
        GetGroupTerminalBlocks() -> Option<IVectorView<MidiGroupTerminalBlock>>
    )? {
        Some(list) => {
            let count = list
                .Size()
                .map_err(Error::os_failure(Operation::VectorViewSize))?;
            (0..count)
                .map(|index| {
                    let block = list
                        .GetAt(index)
                        .map_err(Error::os_failure(Operation::VectorViewGetAt))?;
                    platform_terminal_block(&block).map(|block| group_terminal_block(&block))
                })
                .collect::<Result<_, _>>()?
        }
        None => Vec::new(),
    };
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
    let info = endpoint_info(&info);
    Ok(EndpointInfo {
        report: EndpointReport {
            name: None,
            version: Some(info.version),
            static_function_blocks: info.static_function_blocks,
            number_of_function_blocks: info.number_of_function_blocks,
            protocols: info.protocols,
            rx_jr: info.rx_jr,
            tx_jr: info.tx_jr,
            protocol: protocol.map(MaybeReserved::Value),
            identity,
            product_instance_id,
            blocks,
        },
        group_terminal_blocks,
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

/// The bytes `read` writes through its length and data parameters (the array a WinRT member
/// returns), in a `Vec`; the service's allocation is freed.
fn bytes(
    operation: Operation,
    this: *mut core::ffi::c_void,
    read: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut u32,
        *mut *mut u8,
    ) -> windows_core::HRESULT,
) -> Result<Vec<u8>, Error> {
    let mut len = 0u32;
    let mut data: *mut u8 = std::ptr::null_mut();
    // SAFETY: `this` is a live interface pointer of the vtable `read` came from, and the two
    // out parameters are live locals of the types the member writes.
    unsafe { read(this, &raw mut len, &raw mut data) }
        .ok()
        .map_err(Error::os_failure(operation))?;
    if data.is_null() {
        return Ok(Vec::new());
    }
    // SAFETY: on success the member wrote `len` bytes at `data`, allocated with
    // `CoTaskMemAlloc`, which the `Array` now owns and frees.
    let array = unsafe { windows_core::Array::<u8>::from_raw_parts(data, len) };
    Ok(array.to_vec())
}

/// The service's numbers of the device identity `identity`.
fn platform_identity(
    identity: &MidiDeclaredDeviceIdentity,
) -> Result<PlatformDeviceIdentity, Error> {
    let vtable = windows_core::Interface::vtable(identity);
    let this = windows_core::Interface::as_raw(identity);
    Ok(PlatformDeviceIdentity {
        system_exclusive_id: bytes(Operation::SystemExclusiveId, this, vtable.SystemExclusiveId)?,
        family: [
            call!(Operation::DeviceFamilyLsb, *identity, DeviceFamilyLsb() -> u8)?,
            call!(Operation::DeviceFamilyMsb, *identity, DeviceFamilyMsb() -> u8)?,
        ],
        model_number: [
            call!(Operation::DeviceFamilyModelNumberLsb, *identity, DeviceFamilyModelNumberLsb() -> u8)?,
            call!(Operation::DeviceFamilyModelNumberMsb, *identity, DeviceFamilyModelNumberMsb() -> u8)?,
        ],
        software_revision_level: bytes(
            Operation::SoftwareRevisionLevel,
            this,
            vtable.SoftwareRevisionLevel,
        )?,
    })
}

/// The service's numbers of `block`.
fn platform_terminal_block(
    block: &MidiGroupTerminalBlock,
) -> Result<PlatformGroupTerminalBlock, Error> {
    let first_group = call!(
        Operation::GroupTerminalBlockFirstGroup,
        *block,
        FirstGroup() -> Option<MidiGroup>
    )?
    .ok_or(Error::Refused {
        operation: Operation::GroupTerminalBlockFirstGroup,
    })?;
    Ok(PlatformGroupTerminalBlock {
        number: call!(Operation::GroupTerminalBlockNumber, *block, Number() -> u8)?,
        name: call!(Operation::GroupTerminalBlockName, *block, Name() -> HSTRING)?
            .to_string_lossy(),
        direction: call!(
            Operation::GroupTerminalBlockDirection,
            *block,
            Direction() -> MidiGroupTerminalBlockDirection
        )?
        .0,
        protocol: call!(
            Operation::GroupTerminalBlockProtocol,
            *block,
            Protocol() -> MidiGroupTerminalBlockProtocol
        )?
        .0,
        first_group: call!(Operation::Index, first_group, Index() -> u8)?,
        group_count: call!(Operation::GroupTerminalBlockGroupCount, *block, GroupCount() -> u8)?,
        max_input_bandwidth: call!(
            Operation::MaxDeviceInputBandwidthIn4KBitsPerSecondUnits,
            *block,
            MaxDeviceInputBandwidthIn4KBitsPerSecondUnits() -> u16
        )?,
        max_output_bandwidth: call!(
            Operation::MaxDeviceOutputBandwidthIn4KBitsPerSecondUnits,
            *block,
            MaxDeviceOutputBandwidthIn4KBitsPerSecondUnits() -> u16
        )?,
    })
}
