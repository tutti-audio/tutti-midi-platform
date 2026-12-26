//! A virtual device: an endpoint this process creates for other apps to connect to.

use tutti_ump::discovery;
use windows_collections::IVector;
use windows_core::{HSTRING, Interface};

use crate::call::{abi, call, statics};
use crate::endpoint_info::{
    PlatformFunctionBlockInfo, declared_endpoint_info, declared_function_blocks,
};
use crate::input::{Connection, EndpointDeviceEvent, Message};
use crate::sys::Windows::Devices::Midi2::Enumeration::{
    MidiDeclaredDeviceIdentity, MidiDeclaredEndpointInfo, MidiFunctionBlock,
    MidiFunctionBlockDirection, MidiFunctionBlockRepresentsMidi10Connection,
    MidiFunctionBlockUIHint,
};
use crate::sys::Windows::Devices::Midi2::Transports::Virtual::{
    IMidiVirtualDeviceManagerStatics, MidiVirtualDevice, MidiVirtualDeviceCreationConfig,
    MidiVirtualDeviceManager,
};
use crate::sys::Windows::Devices::Midi2::{IMidiEndpointMessageProcessingPlugin, MidiGroup};
use crate::{Error, Operation, Session};

/// What a virtual device is created from: the service's `MidiVirtualDeviceCreationConfig`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VirtualDeviceCreationConfig<'a> {
    /// What the endpoint declares to the apps that connect to it. The service lists it under
    /// its Endpoint Name, or a name of its own if it has none, and answers discovery with its
    /// Endpoint Info, Device Identity, Product Instance Id and Function Blocks.
    ///
    /// The Product Instance Id must differ from that of every other virtual device, also of
    /// another instance of the app: the service identifies the device by its first 32
    /// characters, without regard to case.
    ///
    /// The configuration (`Endpoint::configuration`) is not used: the service has no setting for
    /// it, and names MIDI 2.0 as the protocol if the endpoint supports it.
    pub endpoint: &'a discovery::Endpoint,
    /// `Description`: a text about the device for the user, which may be empty.
    pub description: &'a str,
    /// `Manufacturer`: the name of the manufacturer, which may be empty.
    pub manufacturer: &'a str,
}

/// A virtual device the app created with
/// [`Session::create_virtual_device`]: the service's `MidiVirtualDevice`.
///
/// The endpoint is in the service's list while this and its [`Session`] exist.
/// [`close`](Self::close) removes it and reports how that went; dropping it removes it too, and
/// drops what fails.
#[derive(Debug)]
#[must_use = "dropping a virtual device removes its endpoint"]
pub struct VirtualDevice {
    // Dropped first: the connection closes before the device is released.
    connection: Connection,
    endpoint_id: String,
    _device: MidiVirtualDevice,
}

impl Session {
    /// Creates a virtual device: an endpoint that other apps find in the service's list and
    /// connect to. `on_message` receives the messages they send to it, as
    /// [`connect`](Self::connect)'s handler does, and [`VirtualDevice::connection`] sends to them.
    ///
    /// Windows MIDI Services itself answers Endpoint and Function Block Discovery, from `config`,
    /// and some MIDI-CI messages. `on_message` does not receive what it answers. It does receive a
    /// Stream Configuration Request, which the app has to answer.
    ///
    /// # Windows versions
    ///
    /// Closing or dropping a virtual device can block forever on a Windows 11 without the fix of
    /// [microsoft/MIDI#1047](https://github.com/microsoft/MIDI/issues/1047), and no app can then
    /// create another until the MIDI service is restarted. The fix is in the update of the end of
    /// November 2026, which can take 45 more days to turn it on.
    ///
    /// # Errors
    ///
    /// `Error::ApiMissing` when the API is not present, `Error::Os` when a call fails and
    /// `Error::Refused` when the service creates no device, or does not open the connection to
    /// it. It creates none, for example, when another device has the Product Instance Id, or
    /// when the service has only just started, as [`ensure_service_available`] may have done:
    /// in a Windows 11 virtual machine it created none 12 seconds after its start, and did 20
    /// seconds after.
    ///
    /// [`ensure_service_available`]: crate::ensure_service_available
    pub fn create_virtual_device<F>(
        &self,
        config: &VirtualDeviceCreationConfig<'_>,
        on_message: F,
    ) -> Result<VirtualDevice, Error>
    where
        F: FnMut(Result<Message, Error>) + Send + 'static,
    {
        let config = creation_config(config)?;
        let manager = statics::<MidiVirtualDeviceManager, IMidiVirtualDeviceManagerStatics>()?;
        let device = call!(
            Operation::CreateVirtualDevice,
            manager,
            CreateVirtualDevice(config.as_raw()) -> Option<MidiVirtualDevice>
        )?
        .ok_or(Error::Refused {
            operation: Operation::CreateVirtualDevice,
        })?;
        let endpoint_id = call!(
            Operation::DeviceEndpointDeviceId,
            device,
            DeviceEndpointDeviceId() -> HSTRING
        )?
        .to_string_lossy();
        let plugin: IMidiEndpointMessageProcessingPlugin = device
            .cast()
            .map_err(Error::os_failure(Operation::QueryInterface))?;
        let connection = self.open_connection(
            &endpoint_id,
            None,
            Some(&plugin),
            Some(on_message),
            None::<fn(EndpointDeviceEvent)>,
        )?;
        Ok(VirtualDevice {
            connection,
            endpoint_id,
            _device: device,
        })
    }
}

impl VirtualDevice {
    /// The device's own side of the endpoint: what it sends, the connected apps receive.
    pub fn connection(&self) -> &Connection {
        &self.connection
    }

    /// `DeviceEndpointDeviceId`: the endpoint device id of the device's own side. It is not the
    /// `Endpoint::id` that other apps connect to.
    #[must_use]
    pub fn endpoint_id(&self) -> &str {
        &self.endpoint_id
    }

    /// Closes the device's connection, which removes the endpoint from the service.
    ///
    /// # Errors
    ///
    /// As [`Connection::close`].
    pub fn close(self) -> Result<(), Error> {
        self.connection.close()
    }
}

/// The service's creation config for `config`.
fn creation_config(
    config: &VirtualDeviceCreationConfig<'_>,
) -> Result<MidiVirtualDeviceCreationConfig, Error> {
    let endpoint = config.endpoint;
    let name = HSTRING::from(endpoint.name().map_or("", |name| name.as_str()));
    let product_instance_id = endpoint.product_instance_id().map_or("", |id| id.as_str());
    let info = declared_endpoint_info(endpoint);
    let info = MidiDeclaredEndpointInfo::CreateInstance(
        &name,
        &HSTRING::from(product_instance_id),
        info.midi1,
        info.midi2,
        info.rx_jr,
        info.tx_jr,
        info.static_blocks,
        info.block_count,
        info.version_major,
        info.version_minor,
    )
    .map_err(Error::os_failure(
        Operation::MidiDeclaredEndpointInfoCreateInstance,
    ))?;
    let description = HSTRING::from(config.description);
    let manufacturer = HSTRING::from(config.manufacturer);
    let created = match endpoint.identity() {
        None => MidiVirtualDeviceCreationConfig::CreateInstance(
            &name,
            &description,
            &manufacturer,
            &info,
        ),
        Some(identity) => {
            let [m1, m2, m3, f1, f2, d1, d2, r1, r2, r3, r4] = identity.to_bytes();
            let identity = MidiDeclaredDeviceIdentity::CreateInstance(
                m1, m2, m3, f1, f2, d1, d2, r1, r2, r3, r4,
            )
            .map_err(Error::os_failure(
                Operation::MidiDeclaredDeviceIdentityCreateInstance,
            ))?;
            MidiVirtualDeviceCreationConfig::CreateInstance2(
                &name,
                &description,
                &manufacturer,
                &info,
                &identity,
            )
        }
    }
    .map_err(Error::os_failure(
        Operation::MidiVirtualDeviceCreationConfigCreateInstance,
    ))?;
    // No MIDI 1.0 ports beside the endpoint.
    call!(
        Operation::SetCreateOnlyUmpEndpoints,
        created,
        SetCreateOnlyUmpEndpoints(true)
    )?;
    let blocks = call!(
        Operation::FunctionBlocks,
        created,
        FunctionBlocks() -> Option<IVector<MidiFunctionBlock>>
    )?
    .ok_or(Error::Refused {
        operation: Operation::FunctionBlocks,
    })?;
    for block in declared_function_blocks(endpoint) {
        blocks
            .Append(&function_block(&block)?)
            .map_err(Error::os_failure(Operation::VectorAppend))?;
    }
    Ok(created)
}

/// The service's Function Block for `block`.
fn function_block(block: &PlatformFunctionBlockInfo) -> Result<MidiFunctionBlock, Error> {
    let created = MidiFunctionBlock::new().map_err(Error::os_failure(
        Operation::MidiFunctionBlockCreateInstance,
    ))?;
    let first_group = MidiGroup::CreateInstance(block.first_group)
        .map_err(Error::os_failure(Operation::MidiGroupCreateInstance))?;
    let name = HSTRING::from(block.name.as_str());
    call!(Operation::SetNumber, created, SetNumber(block.number))?;
    call!(Operation::SetName, created, SetName(abi(&name)))?;
    call!(Operation::SetIsActive, created, SetIsActive(block.active))?;
    call!(
        Operation::SetDirection,
        created,
        SetDirection(MidiFunctionBlockDirection(block.direction))
    )?;
    call!(
        Operation::SetUIHint,
        created,
        SetUIHint(MidiFunctionBlockUIHint(block.ui_hint))
    )?;
    call!(
        Operation::SetRepresentsMidi10Connection,
        created,
        SetRepresentsMidi10Connection(MidiFunctionBlockRepresentsMidi10Connection(block.midi1))
    )?;
    call!(
        Operation::SetFirstGroup,
        created,
        SetFirstGroup(first_group.as_raw())
    )?;
    call!(
        Operation::SetGroupCount,
        created,
        SetGroupCount(block.groups)
    )?;
    call!(
        Operation::SetMidiCIMessageVersionFormat,
        created,
        SetMidiCIMessageVersionFormat(block.ci_version)
    )?;
    call!(
        Operation::SetMaxSystemExclusive8Streams,
        created,
        SetMaxSystemExclusive8Streams(block.max_sysex8_streams)
    )?;
    Ok(created)
}
