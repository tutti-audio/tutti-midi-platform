//! The UMP Endpoints and Function Blocks CoreMIDI reports.

use crate::error::Error;
use tutti_ump::function_block::{Count, Info, Midi1Bandwidth, UserInterfaceHint};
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
    fn info(self) -> Result<Info, Error> {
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
            midi1: Midi1Bandwidth::read(byte("MIDI 1.0 port status", self.midi1)?),
            first_group: MaybeReserved::from_raw(self.first_group),
            groups_spanned: MaybeReserved::from_raw(self.groups),
            midi_ci_version: None,
            max_sysex8_streams: MaxStreams::new(self.sysex8_streams),
        })
    }
}

#[cfg(target_os = "macos")]
mod coremidi {
    use super::{BlockNumbers, block_count, byte, product_instance_id};
    use crate::UniqueId;
    use crate::error::{Error, catch};
    use coremidi_sys::{MIDIProtocolID, kMIDIProtocol_1_0, kMIDIProtocol_2_0};
    use objc2::rc::autoreleasepool;
    use objc2_core_midi::{
        MIDI2DeviceInfo, MIDIUMPEndpoint, MIDIUMPEndpointManager, MIDIUMPFunctionBlock,
        MIDIUMPProtocolOptions,
    };
    use tutti_midi1::device_inquiry::{IdentityReply, SoftwareRevisionLevel};
    use tutti_midi1::sysex::ManufacturerId;
    use tutti_midi1::{U7, U14};
    use tutti_ump::discovery::Protocols;
    use tutti_ump::function_block::{Count, Info};
    use tutti_ump::reserved::MaybeReserved;
    use tutti_ump::stream::{ProductInstanceId, Protocol};

    /// One Function Block as CoreMIDI reports it (`MIDIUMPFunctionBlock`): what a
    /// Function Block Info Notification (M2-104 §7.1.8) and a Function Block Name
    /// Notification carry.
    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    pub struct FunctionBlockInfo {
        /// What the block says of itself, as a Function Block Info Notification
        /// carries it. A value CoreMIDI reports that the spec does not define is the
        /// field's reserved raw. `MIDIUMPFunctionBlock` has no MIDI-CI version, so
        /// that is `0` (none).
        pub info: Info,
        /// `name`, when it is not empty.
        pub name: Option<String>,
    }

    /// One UMP Endpoint as CoreMIDI reports it (`MIDIUMPEndpoint`): what an Endpoint
    /// Info Notification (M2-104), a Device Identity Notification (§7.1.3), an
    /// Endpoint Name Notification and a Product Instance Id Notification (§7.1.5)
    /// carry, with the unique ids of its source and destination.
    #[derive(Clone, Debug, PartialEq, Eq, Hash)]
    pub struct EndpointInfo {
        /// Its name (`MIDIUMPEndpoint.name`, "the UTF-8 encoded name of the UMP
        /// endpoint": what an Endpoint Name Notification carries, M2-104 §7.1.4), when
        /// it is not empty.
        pub name: Option<String>,
        /// `MIDIProtocol`, the protocol in use: `kMIDIProtocol_1_0` is 1 and
        /// `kMIDIProtocol_2_0` is 2, anything else reserved.
        pub protocol: MaybeReserved<Protocol>,
        /// The Protocols it supports (`supportedMIDIProtocols`; the endpoint may
        /// negotiate MIDI 2.0 later even while `protocol` is MIDI 1.0), `None` when it
        /// supports neither.
        pub protocols: Option<Protocols>,
        /// The Function Blocks never change (`hasStaticFunctionBlocks`).
        pub static_function_blocks: bool,
        /// How many Function Blocks it has.
        pub number_of_function_blocks: MaybeReserved<Count>,
        /// Receives JR Timestamps (`hasJRTSReceiveCapability`).
        pub rx_jr: bool,
        /// Transmits JR Timestamps (`hasJRTSTransmitCapability`).
        pub tx_jr: bool,
        // CoreMIDI reports no UMP version, so none is read here.
        /// The unique id of the endpoint's source (what a device sends from), when
        /// it has one.
        pub source_unique_id: Option<UniqueId>,
        /// The unique id of its destination, when it has one.
        pub destination_unique_id: Option<UniqueId>,
        /// Its Device Identity (`deviceInfo`), when its bytes form one.
        pub identity: Option<IdentityReply>,
        /// Its Product Instance Id (`productInstanceID`), when it is one: not empty, and as
        /// M2-104 §7.1.5 has it.
        pub instance: Option<ProductInstanceId>,
        /// Its Function Blocks.
        pub blocks: Vec<FunctionBlockInfo>,
    }

    /// Every UMP Endpoint now.
    ///
    /// On macOS 15 CoreMIDI's listing reports every Function Block's direction as 0,
    /// so each listed block's direction reads as reserved `0`; the app that created
    /// the endpoint holds the direction it registered. From macOS 26 the listing
    /// carries the registered direction. A change made to a block afterwards
    /// ([`FunctionBlock::reconfigure`](crate::FunctionBlock::reconfigure),
    /// `set_name`, `set_enabled`) is not listed on macOS 26.6.
    ///
    /// It takes no [`Client`](crate::Client): the listing is reached
    /// where no client may be started, and the exception CoreMIDI raises here with
    /// no MIDI server is one the crate's exception catch catches.
    ///
    /// It takes no [`MainThreadMarker`](tutti_rt_main_thread::MainThreadMarker) either,
    /// but `MIDIUMPEndpointManager.h` documents the manager as a singleton and says
    /// nothing of the threads that may read it, so that is not a guarantee: it has
    /// been called from a non-main thread on macOS 26.6.
    ///
    /// # Errors
    ///
    /// [`Error::Exception`] when CoreMIDI raises an Objective-C
    /// exception, and [`Error::OsValue`] for a number CoreMIDI reports that the spec's field
    /// cannot hold.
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
        .and_then(|inner| inner)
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
            name: (!name.is_empty()).then_some(name),
            protocol: MaybeReserved::from_raw(byte("protocol", protocol)?),
            protocols: Protocols::from_bits(
                supported.contains(MIDIUMPProtocolOptions::MIDI1),
                supported.contains(MIDIUMPProtocolOptions::MIDI2),
            ),
            static_function_blocks: is_static,
            number_of_function_blocks: block_count(blocks.len())?,
            rx_jr,
            tx_jr,
            source_unique_id: UniqueId::of(source),
            destination_unique_id: UniqueId::of(destination),
            identity: identity_of(&device),
            instance: product_instance_id(&instance),
            blocks,
        })
    }

    /// The Device Identity `info` holds, or `None` when a byte is not 7 bits or the
    /// manufacturer bytes are no id.
    fn identity_of(info: &MIDI2DeviceInfo) -> Option<IdentityReply> {
        let bytes = |raw: [u8; 4]| -> Option<[U7; 4]> {
            Some([
                U7::new(raw[0])?,
                U7::new(raw[1])?,
                U7::new(raw[2])?,
                U7::new(raw[3])?,
            ])
        };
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
            software_revision_level: SoftwareRevisionLevel::from(bytes(revision)?),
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
            .info()?,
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
        let info = numbers().info().unwrap();
        assert_eq!(
            info.direction,
            MaybeReserved::Value(Direction::Bidirectional)
        );
        assert_eq!(info.user_interface_hint, UserInterfaceHint::Sender);
        assert_eq!(info.midi1, None);
        assert_eq!(info.midi_ci_version, None);
        let port = |midi1| BlockNumbers { midi1, ..numbers() }.info().unwrap().midi1;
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
                block.info()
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
            .info()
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
}
