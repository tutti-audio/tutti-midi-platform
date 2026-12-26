//! The UMP Endpoints and Function Blocks CoreMIDI reports.

use crate::error::Error;
#[cfg(any(target_os = "macos", test))]
use tutti_ump::discovery::{EndpointReport, Protocols};
#[cfg(any(target_os = "macos", test))]
use tutti_ump::function_block::FunctionBlockInfo;
use tutti_ump::function_block::{Count, Info, Midi1Bandwidth, UserInterfaceHint};
#[cfg(any(target_os = "macos", test))]
use tutti_ump::midi1::device_inquiry::IdentityReply;
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::ProductInstanceId;
use tutti_ump::sysex8::MaxStreams;

/// A number CoreMIDI reports as the byte the spec's field `what` holds.
///
/// # Errors
///
/// [`Error::OsValue`] for a number that is no byte: the OS's fault, which no field of the
/// spec holds.
fn byte(what: &'static str, value: i32) -> Result<u8, Error> {
    u8::try_from(value).map_err(|_| Error::OsValue {
        what,
        value: i64::from(value),
    })
}

/// How many Function Blocks an Endpoint has, as the count of the blocks CoreMIDI listed. An
/// Endpoint has at most 32 (M2-104 §7.1.2 reserves 0x21-0x7F), and more is the field's
/// reserved raw, not 32.
///
/// # Errors
///
/// [`Error::OsValue`] for a count that is no byte.
fn block_count(len: usize) -> Result<MaybeReserved<Count>, Error> {
    let raw = u8::try_from(len).map_err(|_| Error::OsValue {
        what: "number of Function Blocks",
        value: i64::try_from(len).unwrap_or(i64::MAX),
    })?;
    Ok(MaybeReserved::from_raw(raw))
}

/// The Product Instance Id `text` reads as: `None` when it is empty, which is CoreMIDI's
/// none, or is not one.
fn product_instance_id(text: &str) -> Option<ProductInstanceId> {
    ProductInstanceId::new(text)
        .ok()
        .filter(|id| !id.is_empty())
}

/// What a `MIDIUMPEndpoint` says of its device, as CoreMIDI's getters give it.
#[cfg(any(target_os = "macos", test))]
struct EndpointValues {
    name: String,
    protocol: i32,
    midi1: bool,
    midi2: bool,
    static_function_blocks: bool,
    rx_jr: bool,
    tx_jr: bool,
    identity: Option<IdentityReply>,
    product_instance_id: String,
    blocks: Vec<FunctionBlockInfo>,
}

#[cfg(any(target_os = "macos", test))]
impl EndpointValues {
    /// The report the values are. `MIDIUMPEndpoint` has no UMP version, so that is none.
    ///
    /// # Errors
    ///
    /// [`Error::OsValue`] for a protocol or a count of blocks that is no byte.
    fn into_report(self) -> Result<EndpointReport, Error> {
        Ok(EndpointReport {
            name: (!self.name.is_empty()).then_some(self.name),
            version: None,
            protocol: Some(MaybeReserved::from_raw(byte("protocol", self.protocol)?)),
            protocols: Protocols::from_bits(self.midi1, self.midi2),
            static_function_blocks: self.static_function_blocks,
            number_of_function_blocks: block_count(self.blocks.len())?,
            rx_jr: self.rx_jr,
            tx_jr: self.tx_jr,
            identity: self.identity,
            product_instance_id: product_instance_id(&self.product_instance_id),
            blocks: self.blocks,
        })
    }
}

/// The numbers of a `MIDIUMPFunctionBlock`, as CoreMIDI gives them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BlockNumbers {
    id: u8,
    active: bool,
    direction: i32,
    first_group: u8,
    groups: u8,
    midi1: i32,
    ui_hint: i32,
    sysex8_streams: u8,
}

impl BlockNumbers {
    /// The Function Block Info the numbers are. `MIDIUMPFunctionBlock` has no MIDI-CI version,
    /// so that is none.
    ///
    /// # Errors
    ///
    /// [`Error::OsValue`] for a direction or MIDI 1.0 port number that is no byte, and for a
    /// UI hint the spec's two-bit field does not hold: CoreMIDI's `UIHint`
    /// (`kMIDIUMPFunctionBlockUIHint*`) is the two bits the wire carries.
    fn to_info(self) -> Result<Info, Error> {
        let ui_hint =
            UserInterfaceHint::try_from(byte("UI hint", self.ui_hint)?).map_err(|_| {
                Error::OsValue {
                    what: "UI hint",
                    value: i64::from(self.ui_hint),
                }
            })?;
        Ok(Info {
            active: self.active,
            number: MaybeReserved::from_raw(self.id),
            direction: MaybeReserved::from_raw(byte("direction", self.direction)?),
            user_interface_hint: ui_hint,
            midi1: Midi1Bandwidth::from_raw(byte("MIDI 1.0 port status", self.midi1)?),
            first_group: MaybeReserved::from_raw(self.first_group),
            groups_spanned: MaybeReserved::from_raw(self.groups),
            midi_ci_version: None,
            max_sysex8_streams: MaxStreams::new(self.sysex8_streams),
        })
    }
}

#[cfg(target_os = "macos")]
mod coremidi {
    use super::{BlockNumbers, EndpointValues};
    use crate::UniqueId;
    use crate::error::{Error, catch};
    use coremidi_sys::{MIDIProtocolID, kMIDIProtocol_1_0, kMIDIProtocol_2_0};
    use objc2::rc::autoreleasepool;
    use objc2_core_midi::{
        MIDI2DeviceInfo, MIDIUMPEndpoint, MIDIUMPEndpointManager, MIDIUMPFunctionBlock,
        MIDIUMPProtocolOptions,
    };
    use tutti_midi1::U14;
    use tutti_midi1::device_inquiry::{IdentityReply, SoftwareRevisionLevel};
    use tutti_midi1::sysex::ManufacturerId;
    use tutti_ump::discovery::EndpointReport;
    use tutti_ump::function_block::FunctionBlockInfo;
    use tutti_ump::stream::Protocol;

    /// A MIDI 2.0 device as Core MIDI reports it (`MIDIUMPEndpoint`): what it says of itself, and
    /// the ids of its source and destination. List them with [`endpoints`].
    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    pub struct EndpointInfo {
        /// What the specification's notifications carry (M2-104), as Core MIDI reports it:
        ///
        /// - `name` is `MIDIUMPEndpoint.name`, when it is not empty;
        /// - `version` is `None`, since Core MIDI reports no UMP version;
        /// - `protocol` is `MIDIProtocol`, the protocol in use (`kMIDIProtocol_1_0` is 1 and
        ///   `kMIDIProtocol_2_0` is 2, anything else reserved), and `protocols` those it supports
        ///   (`supportedMIDIProtocols`; it may negotiate MIDI 2.0 later even while `protocol` is
        ///   MIDI 1.0);
        /// - `identity` is `deviceInfo`, when its bytes form one, and `product_instance_id` is
        ///   `productInstanceID`, when it is not empty and is as M2-104 section 7.1.5 has it.
        pub report: EndpointReport,
        /// The unique id of the endpoint's source (what a device sends from), when
        /// it has one.
        pub source_unique_id: Option<UniqueId>,
        /// The unique id of its destination, when it has one.
        pub destination_unique_id: Option<UniqueId>,
    }

    /// Returns every UMP Endpoint Core MIDI knows now.
    ///
    /// It needs no [`Client`](crate::Client) and no main thread. With no MIDI server Core MIDI raises an
    /// exception, which comes back as [`Error::Exception`]. `MIDIUMPEndpointManager.h` says
    /// nothing of which threads may read it, so that is not a guarantee, though it has worked from
    /// another thread on macOS 26.6.
    ///
    /// # Platform-specific behavior
    ///
    /// On macOS 15 every Function Block's direction reads as reserved `0`, and only the app that made
    /// the endpoint knows it. From macOS 26 the listing has the registered direction. A block changed
    /// afterwards is not listed on macOS 26.6 (see
    /// [`FunctionBlock::reconfigure`](crate::FunctionBlock::reconfigure)).
    ///
    /// # Errors
    ///
    /// Returns [`Error::Exception`] when Core MIDI raises an Objective-C exception, and
    /// [`Error::OsValue`] for a number the spec's field cannot hold.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// for endpoint in tutti_core_midi::endpoints()? {
    ///     let report = &endpoint.report;
    ///     println!("{:?}: {} blocks", report.name, report.blocks.len());
    /// }
    /// # Ok::<(), tutti_core_midi::Error>(())
    /// ```
    pub fn endpoints() -> Result<Vec<EndpointInfo>, Error> {
        autoreleasepool(|_| {
            catch(|| {
                // SAFETY: `sharedInstance` and
                // `UMPEndpoints` take no arguments, and the arrays they return are
                // owned (`Retained`), so they outlive the reads. The header names no
                // thread the manager may be read on: this relies on what was observed
                // (see the docs above), and takes no object the caller must keep.
                let endpoints = unsafe { MIDIUMPEndpointManager::sharedInstance().UMPEndpoints() };
                endpoints
                    .iter()
                    .map(|e| endpoint_info(&e))
                    .collect::<Result<Vec<_>, Error>>()
            })
        })
        .flatten()
    }

    fn endpoint_info(endpoint: &MIDIUMPEndpoint) -> Result<EndpointInfo, Error> {
        // SAFETY: plain getters on a live endpoint object.
        let (
            name,
            protocol,
            supported,
            source,
            destination,
            blocks,
            is_static,
            rx_jr,
            tx_jr,
            device,
            instance,
        ) = unsafe {
            (
                endpoint.name().to_string(),
                endpoint.MIDIProtocol().0,
                endpoint.supportedMIDIProtocols(),
                endpoint.MIDISource(),
                endpoint.MIDIDestination(),
                endpoint.functionBlocks(),
                endpoint.hasStaticFunctionBlocks(),
                endpoint.hasJRTSReceiveCapability(),
                endpoint.hasJRTSTransmitCapability(),
                endpoint.deviceInfo(),
                endpoint.productInstanceID().to_string(),
            )
        };
        let blocks = blocks
            .iter()
            .map(|b| block_info(&b))
            .collect::<Result<Vec<FunctionBlockInfo>, Error>>()?;
        Ok(EndpointInfo {
            source_unique_id: UniqueId::from_object(source),
            destination_unique_id: UniqueId::from_object(destination),
            report: EndpointValues {
                name,
                protocol,
                midi1: supported.contains(MIDIUMPProtocolOptions::MIDI1),
                midi2: supported.contains(MIDIUMPProtocolOptions::MIDI2),
                static_function_blocks: is_static,
                rx_jr,
                tx_jr,
                identity: identity_from_device_info(&device),
                product_instance_id: instance,
                blocks,
            }
            .into_report()?,
        })
    }

    /// The Device Identity `info` holds, or `None` when a byte is not 7 bits or the
    /// manufacturer bytes are no id.
    fn identity_from_device_info(info: &MIDI2DeviceInfo) -> Option<IdentityReply> {
        // SAFETY: plain getters on a live device info object.
        let (manufacturer, family, model, revision) = unsafe {
            (
                info.manufacturerID().sysExIDByte,
                info.family(),
                info.modelNumber(),
                info.revisionLevel().revisionLevel,
            )
        };
        let [a, b, c] = manufacturer;
        Some(IdentityReply {
            manufacturer: ManufacturerId::new([a, b, c])?,
            family_code: U14::new(family)?,
            family_member_code: U14::new(model)?,
            software_revision_level: SoftwareRevisionLevel::from_bytes(revision)?,
        })
    }

    /// CoreMIDI's id (`MIDIProtocolID`) for the protocol a virtual endpoint
    /// carries: `kMIDIProtocol_1_0` for MIDI 1.0 channel voice messages in UMP
    /// packets, `kMIDIProtocol_2_0` for MIDI 2.0 Protocol messages.
    pub(crate) fn protocol_id(protocol: Protocol) -> MIDIProtocolID {
        let id = match protocol {
            Protocol::Midi1 => kMIDIProtocol_1_0,
            Protocol::Midi2 => kMIDIProtocol_2_0,
        };
        id as MIDIProtocolID
    }

    /// # Errors
    ///
    /// [`Error::OsValue`] for a number the spec's field cannot hold.
    pub(crate) fn block_info(block: &MIDIUMPFunctionBlock) -> Result<FunctionBlockInfo, Error> {
        // SAFETY: plain getters on a live function block object.
        let (id, active, direction, first_group, groups, midi1, ui_hint, sysex8_streams, name) = unsafe {
            (
                block.functionBlockID(),
                block.isEnabled(),
                block.direction().0,
                block.firstGroup(),
                block.totalGroupsSpanned(),
                block.MIDI1Info().0,
                block.UIHint().0,
                block.maxSysEx8Streams(),
                block.name().to_string(),
            )
        };
        Ok(FunctionBlockInfo {
            info: BlockNumbers {
                id,
                active,
                direction,
                first_group,
                groups,
                midi1,
                ui_hint,
                sysex8_streams,
            }
            .to_info()?,
            name: (!name.is_empty()).then_some(name),
        })
    }

    #[cfg(test)]
    mod protocol_tests {
        use super::*;

        /// The two protocols map to the two CoreMIDI ids.
        #[test]
        fn the_two_protocols_map_to_the_two_ids() {
            assert_eq!(
                protocol_id(Protocol::Midi1),
                kMIDIProtocol_1_0 as MIDIProtocolID
            );
            assert_eq!(
                protocol_id(Protocol::Midi2),
                kMIDIProtocol_2_0 as MIDIProtocolID
            );
        }
    }
}

#[cfg(target_os = "macos")]
pub use coremidi::*;

#[cfg(test)]
mod tests {
    use super::*;
    use tutti_ump::function_block::Direction;
    use tutti_ump::stream::Protocol;

    fn numbers() -> BlockNumbers {
        BlockNumbers {
            id: 3,
            active: true,
            direction: 3,
            first_group: 4,
            groups: 2,
            midi1: 0,
            ui_hint: 2,
            sysex8_streams: 5,
        }
    }

    fn os_value(what: &'static str, value: i64) -> Error {
        Error::OsValue { what, value }
    }

    /// A block's numbers read as the spec's values: a direction, a hint, and `0` as no MIDI 1.0
    /// port, with no MIDI-CI version (`MIDIUMPFunctionBlock` has none).
    #[test]
    fn a_blocks_numbers_read_as_the_specs_values() {
        let info = numbers().to_info().unwrap();
        assert_eq!(
            info.direction,
            MaybeReserved::Value(Direction::Bidirectional)
        );
        assert_eq!(info.user_interface_hint, UserInterfaceHint::Sender);
        assert_eq!(info.midi1, None);
        assert_eq!(info.midi_ci_version, None);
        let port = |midi1| BlockNumbers { midi1, ..numbers() }.to_info().unwrap().midi1;
        assert_eq!(
            port(1),
            Some(MaybeReserved::Value(Midi1Bandwidth::Unrestricted))
        );
        assert_eq!(
            port(2),
            Some(MaybeReserved::Value(Midi1Bandwidth::Restricted))
        );
        assert!(matches!(port(9), Some(MaybeReserved::Reserved(r)) if r.get() == 9));
    }

    /// A number that is no byte is the OS's fault, refused by its field: neither saturated to
    /// 255 nor read as its low byte.
    #[test]
    fn a_number_that_is_no_byte_is_refused_by_its_field() {
        for value in [-1, 256, 300] {
            let read = |edit: fn(&mut BlockNumbers, i32)| {
                let mut block = numbers();
                edit(&mut block, value);
                block.to_info()
            };
            let v = i64::from(value);
            assert_eq!(read(|b, v| b.direction = v), Err(os_value("direction", v)));
            assert_eq!(
                read(|b, v| b.midi1 = v),
                Err(os_value("MIDI 1.0 port status", v))
            );
            assert_eq!(read(|b, v| b.ui_hint = v), Err(os_value("UI hint", v)));
        }
        assert_eq!(byte("protocol", 255), Ok(255));
        assert_eq!(byte("protocol", 256), Err(os_value("protocol", 256)));
    }

    /// The UI hint is the two bits the wire carries: a number above 3 is the OS's fault,
    /// refused and never read as its low two bits.
    #[test]
    fn a_ui_hint_above_3_is_refused_not_masked() {
        let hint = |ui_hint| {
            BlockNumbers {
                ui_hint,
                ..numbers()
            }
            .to_info()
            .map(|info| info.user_interface_hint)
        };
        assert_eq!(
            [0, 1, 2, 3].map(hint),
            [
                Ok(UserInterfaceHint::Unknown),
                Ok(UserInterfaceHint::Receiver),
                Ok(UserInterfaceHint::Sender),
                Ok(UserInterfaceHint::Both)
            ]
        );
        for value in [4, 6, 0x102] {
            assert_eq!(hint(value), Err(os_value("UI hint", i64::from(value))));
        }
    }

    /// A Product Instance Id is the spec's: an empty string and one past its 42 ASCII
    /// characters are none.
    #[test]
    fn a_product_instance_id_is_read_only_when_it_is_one() {
        assert_eq!(
            product_instance_id("abc-1")
                .as_ref()
                .map(ProductInstanceId::as_str),
            Some("abc-1")
        );
        assert_eq!(product_instance_id(""), None);
        assert_eq!(product_instance_id(&"x".repeat(43)), None);
        assert_eq!(product_instance_id("é"), None);
    }

    /// M2-104 §7.1.2 reserves a count of Function Blocks above 32: it is the field's reserved
    /// raw, not a clamped 32. A count that is no byte is refused.
    #[test]
    fn a_block_count_above_32_is_reserved_not_clamped() {
        assert!(matches!(block_count(32), Ok(MaybeReserved::Value(c)) if c.get() == 32));
        assert!(matches!(block_count(33), Ok(MaybeReserved::Reserved(r)) if r.get() == 33));
        assert!(matches!(block_count(255), Ok(MaybeReserved::Reserved(r)) if r.get() == 255));
        assert_eq!(
            block_count(256),
            Err(os_value("number of Function Blocks", 256))
        );
    }

    /// Every field of a report, from the values CoreMIDI's getters give: it has no UMP
    /// version, and `kMIDIProtocol_2_0` is 2.
    #[test]
    fn a_report_is_every_value_and_no_ump_version() {
        let identity = IdentityReply::MIDI2_NON_COMMERCIAL;
        let block = FunctionBlockInfo {
            info: numbers().to_info().unwrap(),
            name: Some("Keys".to_owned()),
        };
        let report = EndpointValues {
            name: "Piano".to_owned(),
            protocol: 2,
            midi1: false,
            midi2: true,
            static_function_blocks: true,
            rx_jr: true,
            tx_jr: false,
            identity: Some(identity),
            product_instance_id: "SN-1".to_owned(),
            blocks: vec![block.clone()],
        }
        .into_report()
        .unwrap();
        assert_eq!(
            report,
            EndpointReport {
                name: Some("Piano".to_owned()),
                version: None,
                static_function_blocks: true,
                number_of_function_blocks: MaybeReserved::from_raw(1),
                protocols: Some(Protocols::Midi2),
                rx_jr: true,
                tx_jr: false,
                protocol: Some(MaybeReserved::Value(Protocol::Midi2)),
                identity: Some(identity),
                product_instance_id: Some(ProductInstanceId::new("SN-1").unwrap()),
                blocks: vec![block],
            }
        );
    }
}
