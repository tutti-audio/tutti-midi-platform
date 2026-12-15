//! What the service declares of an endpoint, read as a receiver reads what a device reports:
//! the service's numbers become `tutti-ump`'s Endpoint Info and Function Block fields, and a
//! number outside a field's table is the field's reserved raw.
//!
//! The numbers are the spec's (M2-104 §7.1.2, §7.1.8), so the mapping runs on every target.

use tutti_ump::Group;
use tutti_ump::discovery::Protocols;
use tutti_ump::function_block::{GroupsSpanned, Info, UserInterfaceHint};
use tutti_ump::midi1::U7;
use tutti_ump::midi1::device_inquiry::{IdentityReply, SoftwareRevisionLevel};
use tutti_ump::midi1::sysex::ManufacturerId;
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::{self, ProductInstanceId, Protocol, UmpVersion};
use tutti_ump::sysex8::MaxStreams;

/// One Function Block an endpoint declares, as its Function Block Info Notification
/// (M2-104 §7.1.8) reports it: its fields and its name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FunctionBlockInfo {
    /// The block's fields, its number included.
    pub info: Info,
    /// Its name, or `None` when the name is blank: the block has none, or its name has not
    /// been received yet (the endpoint's `discovery_complete` tells which, once it is true).
    pub name: Option<String>,
}

/// Which way a Group Terminal Block's messages go, from the block's point of view
/// (`MidiGroupTerminalBlockDirection`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GroupTerminalBlockDirection {
    /// `Bidirectional`: the block both sends and receives messages.
    Bidirectional,
    /// `BlockInput`: the block receives messages.
    BlockInput,
    /// `BlockOutput`: the block sends messages.
    BlockOutput,
    /// A number the service defines no name for.
    Other(i32),
}

/// The protocol a Group Terminal Block uses (`MidiGroupTerminalBlockProtocol`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum GroupTerminalBlockProtocol {
    /// `Unknown`: not known or not set.
    Unknown,
    /// `Midi1Message64`: the MIDI 1.0 protocol, packets up to 64 bits.
    Midi1Message64,
    /// `Midi1Message64WithJitterReduction`: as `Midi1Message64`, with Jitter Reduction
    /// Timestamps.
    Midi1Message64WithJitterReduction,
    /// `Midi1Message128`: the MIDI 1.0 protocol, packets up to 128 bits.
    Midi1Message128,
    /// `Midi1Message128WithJitterReduction`: as `Midi1Message128`, with Jitter Reduction
    /// Timestamps.
    Midi1Message128WithJitterReduction,
    /// `Midi2`: the MIDI 2.0 protocol.
    Midi2,
    /// `Midi2WithJitterReduction`: the MIDI 2.0 protocol, with Jitter Reduction Timestamps.
    Midi2WithJitterReduction,
    /// A number the service defines no name for.
    Other(i32),
}

/// One Group Terminal Block a USB device declares (`MidiGroupTerminalBlock`, from the USB
/// MIDI 2.0 descriptors). A device with Function Blocks is read through them instead.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct GroupTerminalBlock {
    /// `Number`: the block number.
    pub number: u8,
    /// `Name`: from the USB descriptors, or `None` when it is empty.
    pub name: Option<String>,
    /// `Direction`.
    pub direction: GroupTerminalBlockDirection,
    /// `Protocol`.
    pub protocol: GroupTerminalBlockProtocol,
    /// `FirstGroup`: the first Group the block covers.
    pub first_group: MaybeReserved<Group>,
    /// `GroupCount`: how many Groups it covers.
    pub group_count: MaybeReserved<GroupsSpanned>,
    /// `MaxDeviceInputBandwidthIn4KBitsPerSecondUnits`: the device's maximum input bandwidth,
    /// in units of 4 kilobits per second.
    pub max_device_input_bandwidth_in_4k_bits_per_second_units: u16,
    /// `MaxDeviceOutputBandwidthIn4KBitsPerSecondUnits`: the device's maximum output
    /// bandwidth, in units of 4 kilobits per second.
    pub max_device_output_bandwidth_in_4k_bits_per_second_units: u16,
}

/// One Group Terminal Block as the service's properties give it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlatformGroupTerminalBlock {
    pub(crate) number: u8,
    /// Empty for a block with no name.
    pub(crate) name: String,
    pub(crate) direction: i32,
    pub(crate) protocol: i32,
    pub(crate) first_group: u8,
    pub(crate) group_count: u8,
    pub(crate) max_input_bandwidth: u16,
    pub(crate) max_output_bandwidth: u16,
}

/// The device identity as the service's properties give it: the byte arrays as read, of
/// whatever length the service wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlatformDeviceIdentity {
    pub(crate) system_exclusive_id: Vec<u8>,
    pub(crate) family: [u8; 2],
    pub(crate) model_number: [u8; 2],
    pub(crate) software_revision_level: Vec<u8>,
}

/// One Function Block as the service's properties give it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlatformFunctionBlockInfo {
    pub(crate) number: u8,
    /// Empty for a block with no name.
    pub(crate) name: String,
    pub(crate) active: bool,
    pub(crate) direction: i32,
    pub(crate) ui_hint: i32,
    pub(crate) midi1: i32,
    pub(crate) first_group: u8,
    pub(crate) groups: u8,
    /// `0` for no MIDI-CI.
    pub(crate) ci_version: u8,
    pub(crate) max_sysex8_streams: u8,
}

/// The endpoint's declared info as the service's properties give it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlatformEndpointInfo {
    pub(crate) midi1: bool,
    pub(crate) midi2: bool,
    pub(crate) rx_jr: bool,
    pub(crate) tx_jr: bool,
    pub(crate) static_blocks: bool,
    pub(crate) block_count: u8,
    pub(crate) version_major: u8,
    pub(crate) version_minor: u8,
}

/// What the service declares of an endpoint: its Endpoint Info Notification (M2-104 §7.1.2),
/// its Function Block Info Notifications and the protocol agreed.
///
/// An endpoint whose discovery has not completed (`discovery_complete` is false) declares what
/// the service defaulted from its transport, and no blocks. When discovery completes the
/// watcher reports the endpoint as `Notification::Updated`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EndpointInfo {
    /// The protocols it supports, its JR Timestamp capabilities, its UMP version and how
    /// many Function Blocks it declares.
    pub info: stream::EndpointInfo,
    /// The Function Blocks it declares, in the service's order.
    pub blocks: Vec<FunctionBlockInfo>,
    /// The device identity the endpoint declared (its Device Identity Notification, M2-104
    /// §7.1.3). `None` when the endpoint declares none (the service holds no identity for a
    /// diagnostic loopback endpoint) or one that is not a valid Identity Reply: a manufacturer
    /// id that is none (`00 00 00`) or a byte above 7 bits.
    pub identity: Option<IdentityReply>,
    /// The Product Instance Id the endpoint declared (M2-104 §7.1.5). `None` when the
    /// service's text is not one: it holds a byte outside printable ASCII or is longer than 42
    /// bytes. It is empty when the endpoint declares none.
    pub product_instance_id: Option<ProductInstanceId>,
    /// The Group Terminal Blocks a USB device declares, in the service's order; none for any
    /// other endpoint.
    pub group_terminal_blocks: Vec<GroupTerminalBlock>,
    /// The protocol the service and the endpoint agreed on, filled in by MIDI 2.0 protocol
    /// negotiation. `None` when they have agreed on none (yet), which is neither MIDI 1.0 nor
    /// MIDI 2.0.
    pub protocol: Option<Protocol>,
    /// `IsEndpointDiscoveryComplete`: true when the service has finished asking the device
    /// about itself, or when discovery timed out. For an endpoint that does not use discovery
    /// in the protocol, such as a MIDI 1.0 device, it is true from the moment the endpoint
    /// is created. It is read before the rest of the info, so a true here means the rest
    /// was read after discovery finished.
    pub discovery_complete: bool,
}

/// The Endpoint Info Notification `info` reads as. A count of Function Blocks above 32 is
/// the field's reserved raw (M2-104 §7.1.2 reserves 0x21-0x7F), as the service reported it.
pub(crate) fn endpoint_info(info: &PlatformEndpointInfo) -> stream::EndpointInfo {
    stream::EndpointInfo {
        version: UmpVersion {
            major: info.version_major,
            minor: info.version_minor,
        },
        static_function_blocks: info.static_blocks,
        number_of_function_blocks: MaybeReserved::from_raw(info.block_count),
        protocols: Protocols::from_bits(info.midi1, info.midi2),
        rx_jr: info.rx_jr,
        tx_jr: info.tx_jr,
    }
}

/// `MidiProtocol` as the service numbers it: `Midi1` is `1` and `Midi2` is `2`.
pub(crate) const PROTOCOL_MIDI1: i32 = 1;
pub(crate) const PROTOCOL_MIDI2: i32 = 2;

/// The protocol the service and the endpoint agreed on, as `MidiProtocol` numbers it. `Default`
/// (`0`), which the service reports until protocol negotiation has run, and any other number
/// are no agreement: `None`.
pub(crate) fn agreed_protocol(protocol: i32) -> Option<Protocol> {
    match protocol {
        PROTOCOL_MIDI1 => Some(Protocol::Midi1),
        PROTOCOL_MIDI2 => Some(Protocol::Midi2),
        _ => None,
    }
}

/// The member of `MidiFunctionBlock` a number was read from, for a number its field cannot hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Member {
    /// `MidiFunctionBlock.Direction`.
    Direction,
    /// `MidiFunctionBlock.RepresentsMidi10Connection`.
    RepresentsMidi10Connection,
    /// `MidiFunctionBlock.UIHint`.
    UIHint,
}

/// A number the service reported that is too large for the field of the spec it is read into:
/// the service's fault, never saturated to another number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OutOfField {
    /// The member that reported it.
    pub(crate) member: Member,
    /// The number it reported.
    pub(crate) value: i32,
}

/// The service's number as the byte of the spec's field the member `member` reports.
///
/// # Errors
///
/// [`OutOfField`] for a number that is no byte.
fn byte(member: Member, value: i32) -> Result<u8, OutOfField> {
    u8::try_from(value).map_err(|_| OutOfField { member, value })
}

/// A field where `0` is none and any other byte is the field's value or its reserved raw.
fn none_or_value<T: Copy + TryFrom<u8>>(raw: u8) -> Option<MaybeReserved<T>> {
    (raw != 0).then(|| MaybeReserved::from_raw(raw))
}

/// The Function Block `block` reads as, its name `None` when empty. The UI hint is the two
/// bits the wire carries, so a number above 3 is not a hint.
///
/// # Errors
///
/// [`OutOfField`] for a direction, MIDI 1.0 port number or UI hint the spec's field
/// cannot hold (past a byte, or past the hint's two bits).
pub(crate) fn function_block(
    block: &PlatformFunctionBlockInfo,
) -> Result<FunctionBlockInfo, OutOfField> {
    let user_interface_hint = UserInterfaceHint::try_from(byte(Member::UIHint, block.ui_hint)?)
        .map_err(|_| OutOfField {
            member: Member::UIHint,
            value: block.ui_hint,
        })?;
    // `0` is no MIDI 1.0 port and no MIDI-CI version; any other number is the field's
    // value, or its reserved raw.
    Ok(FunctionBlockInfo {
        info: Info {
            active: block.active,
            number: MaybeReserved::from_raw(block.number),
            direction: MaybeReserved::from_raw(byte(Member::Direction, block.direction)?),
            user_interface_hint,
            midi1: none_or_value(byte(Member::RepresentsMidi10Connection, block.midi1)?),
            first_group: MaybeReserved::from_raw(block.first_group),
            groups_spanned: MaybeReserved::from_raw(block.groups),
            midi_ci_version: none_or_value(block.ci_version),
            max_sysex8_streams: MaxStreams::new(block.max_sysex8_streams),
        },
        name: (!block.name.is_empty()).then(|| block.name.clone()),
    })
}

/// The Identity Reply `identity` reads as, or `None` when it is none: a System Exclusive id
/// that is not three bytes of a manufacturer id, or any byte above 7 bits.
pub(crate) fn device_identity(identity: &PlatformDeviceIdentity) -> Option<IdentityReply> {
    let manufacturer =
        ManufacturerId::new(identity.system_exclusive_id.as_slice().try_into().ok()?)?;
    let pair =
        |bytes: [u8; 2]| -> Option<[U7; 2]> { Some([U7::new(bytes[0])?, U7::new(bytes[1])?]) };
    let revision: [u8; 4] = identity
        .software_revision_level
        .as_slice()
        .try_into()
        .ok()?;
    let revision = [
        U7::new(revision[0])?,
        U7::new(revision[1])?,
        U7::new(revision[2])?,
        U7::new(revision[3])?,
    ];
    Some(IdentityReply {
        manufacturer,
        family_code: pair(identity.family)?,
        family_member_code: pair(identity.model_number)?,
        software_revision_level: SoftwareRevisionLevel::from(revision),
    })
}

/// The Product Instance Id `text` reads as, or `None` when it is not one.
pub(crate) fn product_instance_id(text: &str) -> Option<ProductInstanceId> {
    ProductInstanceId::new(text).ok()
}

/// The Group Terminal Block `block` reads as, its name `None` when empty.
pub(crate) fn group_terminal_block(block: &PlatformGroupTerminalBlock) -> GroupTerminalBlock {
    GroupTerminalBlock {
        number: block.number,
        name: (!block.name.is_empty()).then(|| block.name.clone()),
        direction: match block.direction {
            0 => GroupTerminalBlockDirection::Bidirectional,
            1 => GroupTerminalBlockDirection::BlockInput,
            2 => GroupTerminalBlockDirection::BlockOutput,
            other => GroupTerminalBlockDirection::Other(other),
        },
        protocol: match block.protocol {
            0 => GroupTerminalBlockProtocol::Unknown,
            1 => GroupTerminalBlockProtocol::Midi1Message64,
            2 => GroupTerminalBlockProtocol::Midi1Message64WithJitterReduction,
            3 => GroupTerminalBlockProtocol::Midi1Message128,
            4 => GroupTerminalBlockProtocol::Midi1Message128WithJitterReduction,
            17 => GroupTerminalBlockProtocol::Midi2,
            18 => GroupTerminalBlockProtocol::Midi2WithJitterReduction,
            other => GroupTerminalBlockProtocol::Other(other),
        },
        first_group: MaybeReserved::from_raw(block.first_group),
        group_count: MaybeReserved::from_raw(block.group_count),
        max_device_input_bandwidth_in_4k_bits_per_second_units: block.max_input_bandwidth,
        max_device_output_bandwidth_in_4k_bits_per_second_units: block.max_output_bandwidth,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tutti_ump::function_block::{Count, Direction, Midi1Bandwidth};

    /// `MidiFunctionBlockDirection` as the service numbers it: M2-104's direction field, `0b01`
    /// input, `0b10` output, `0b11` bidirectional.
    const DIRECTION_INPUT: i32 = 1;
    const DIRECTION_OUTPUT: i32 = 2;
    const DIRECTION_BIDIRECTIONAL: i32 = 3;
    /// `MidiFunctionBlockRepresentsMidi10Connection`: the MIDI 1.0 port field.
    const MIDI1_UNRESTRICTED: i32 = 1;
    const MIDI1_RESTRICTED: i32 = 2;
    /// `MidiFunctionBlockUIHint`: the UI hint field's sender.
    const UI_HINT_SENDER: i32 = 2;

    fn info() -> PlatformEndpointInfo {
        PlatformEndpointInfo {
            midi1: false,
            midi2: false,
            rx_jr: false,
            tx_jr: false,
            static_blocks: false,
            block_count: 0,
            version_major: 0,
            version_minor: 0,
        }
    }

    fn block() -> PlatformFunctionBlockInfo {
        PlatformFunctionBlockInfo {
            number: 0,
            name: String::new(),
            active: true,
            direction: DIRECTION_BIDIRECTIONAL,
            ui_hint: UI_HINT_SENDER,
            midi1: 0,
            first_group: 0,
            groups: 1,
            ci_version: 0,
            max_sysex8_streams: 0,
        }
    }

    /// M2-104 §7.1.2: each flag of the service's endpoint info is the Endpoint Info
    /// Notification's flag of the same name, and the version and count are its bytes.
    #[test]
    fn each_endpoint_info_flag_is_the_notifications_flag_of_its_name() {
        let read = endpoint_info(&PlatformEndpointInfo {
            midi1: true,
            midi2: false,
            rx_jr: true,
            tx_jr: false,
            static_blocks: true,
            block_count: 3,
            version_major: 1,
            version_minor: 1,
        });
        assert_eq!(
            read,
            stream::EndpointInfo {
                version: UmpVersion { major: 1, minor: 1 },
                static_function_blocks: true,
                number_of_function_blocks: MaybeReserved::Value(Count::new(3).unwrap()),
                protocols: Protocols::from_bits(true, false),
                rx_jr: true,
                tx_jr: false,
            }
        );
        let other = endpoint_info(&PlatformEndpointInfo {
            midi2: true,
            tx_jr: true,
            ..info()
        });
        assert_eq!(other.protocols, Protocols::from_bits(false, true));
        assert!(other.tx_jr && !other.rx_jr);
    }

    /// M2-104 §7.1.2 reserves a count of Function Blocks above 32: it is kept as the raw the
    /// service reported, not clamped to a valid 32.
    /// Spec: m2-104/6.1.1#2
    #[test]
    fn a_block_count_above_32_is_reserved_not_clamped() {
        let count = |block_count| {
            endpoint_info(&PlatformEndpointInfo {
                block_count,
                ..info()
            })
            .number_of_function_blocks
        };
        assert_eq!(count(32), MaybeReserved::Value(Count::new(32).unwrap()));
        assert!(matches!(count(33), MaybeReserved::Reserved(r) if r.get() == 33));
        assert!(matches!(count(40), MaybeReserved::Reserved(r) if r.get() == 40));
    }

    /// The service's `MidiProtocol` is `Midi1` = 1 and `Midi2` = 2; `Default` = 0, which it
    /// reports until protocol negotiation has run, and any other number are no agreement, which
    /// is neither protocol.
    #[test]
    fn only_midi1_and_midi2_are_an_agreed_protocol() {
        assert_eq!(
            [0, 1, 2, 3, -1].map(agreed_protocol),
            [
                None,
                Some(Protocol::Midi1),
                Some(Protocol::Midi2),
                None,
                None
            ]
        );
    }

    /// M2-104 §7.1.8: the service's direction and MIDI 1.0 port numbers are the spec's, and a
    /// block's other fields and its name pass through, an empty name as none.
    /// Spec: m2-104/6.1.1#3
    #[test]
    fn a_blocks_numbers_read_as_the_specs_values() {
        let read = function_block(&PlatformFunctionBlockInfo {
            number: 9,
            name: "Keys".into(),
            active: false,
            direction: DIRECTION_OUTPUT,
            midi1: MIDI1_RESTRICTED,
            first_group: 5,
            groups: 1,
            ci_version: 2,
            max_sysex8_streams: 7,
            ..block()
        })
        .unwrap();
        assert_eq!(read.name.as_deref(), Some("Keys"));
        assert!(!read.info.active);
        assert_eq!(read.info.direction.value(), Some(Direction::Output));
        assert_eq!(
            read.info.midi1.and_then(|m| m.value()),
            Some(Midi1Bandwidth::Restricted)
        );
        assert_eq!(read.info.user_interface_hint, UserInterfaceHint::Sender);
        assert_eq!(read.info.number.value().map(|id| id.get()), Some(9));
        assert_eq!(read.info.first_group.value().map(|g| g.get()), Some(5));
        assert_eq!(read.info.max_sysex8_streams, MaxStreams::new(7));
        let nameless = function_block(&PlatformFunctionBlockInfo {
            direction: DIRECTION_INPUT,
            midi1: MIDI1_UNRESTRICTED,
            ..block()
        })
        .unwrap();
        assert_eq!(nameless.name, None);
        assert_eq!(nameless.info.direction.value(), Some(Direction::Input));
        assert_eq!(
            nameless.info.midi1.and_then(|m| m.value()),
            Some(Midi1Bandwidth::Unrestricted)
        );
    }

    /// M2-104 §7.1.8: a direction of `0b00`, which the spec reserves, and any other byte the
    /// table leaves open read as the reserved direction.
    #[test]
    fn a_reserved_direction_is_kept_as_read() {
        for direction in [0, 4, 255] {
            let read = function_block(&PlatformFunctionBlockInfo {
                direction,
                ..block()
            })
            .unwrap();
            assert!(
                matches!(read.info.direction, MaybeReserved::Reserved(r) if i32::from(r.get()) == direction),
                "{direction}: {:?}",
                read.info.direction
            );
        }
    }

    /// A number that is no byte is the service's fault, refused by the member that reported it:
    /// it is neither saturated to 255 nor read as its low byte.
    #[test]
    fn a_number_that_is_no_byte_is_refused_by_its_member() {
        for value in [-1, 256, 300] {
            let read = |edit: fn(&mut PlatformFunctionBlockInfo, i32)| {
                let mut b = block();
                edit(&mut b, value);
                function_block(&b)
            };
            let refused = |member| Err(OutOfField { member, value });
            assert_eq!(read(|b, v| b.direction = v), refused(Member::Direction));
            assert_eq!(
                read(|b, v| b.midi1 = v),
                refused(Member::RepresentsMidi10Connection)
            );
            assert_eq!(read(|b, v| b.ui_hint = v), refused(Member::UIHint));
        }
    }

    /// `0` is no MIDI 1.0 port and no MIDI-CI version, and a byte the tables leave open is the
    /// field's reserved raw.
    #[test]
    fn zero_is_no_port_and_no_ci_version_and_another_byte_is_a_value_or_reserved() {
        let none = function_block(&block()).unwrap().info;
        assert_eq!((none.midi1, none.midi_ci_version), (None, None));
        let reserved = function_block(&PlatformFunctionBlockInfo {
            midi1: 9,
            ci_version: 0x40,
            ..block()
        })
        .unwrap()
        .info;
        assert!(matches!(reserved.midi1, Some(MaybeReserved::Reserved(r)) if r.get() == 9));
        assert!(
            matches!(reserved.midi_ci_version, Some(MaybeReserved::Reserved(r)) if r.get() == 0x40)
        );
    }

    /// The UI hint is the two bits the wire carries: a number above 3 is the service's fault,
    /// refused and never read as its low two bits.
    #[test]
    fn a_ui_hint_above_3_is_refused_not_masked() {
        let read = |ui_hint| {
            function_block(&PlatformFunctionBlockInfo { ui_hint, ..block() })
                .map(|read| read.info.user_interface_hint)
        };
        assert_eq!(
            [0, 1, 2, 3].map(read),
            [
                Ok(UserInterfaceHint::Unknown),
                Ok(UserInterfaceHint::Receiver),
                Ok(UserInterfaceHint::Sender),
                Ok(UserInterfaceHint::Both)
            ]
        );
        for value in [4, 6, 0x102] {
            assert_eq!(
                read(value),
                Err(OutOfField {
                    member: Member::UIHint,
                    value
                })
            );
        }
    }

    fn identity() -> PlatformDeviceIdentity {
        PlatformDeviceIdentity {
            system_exclusive_id: vec![0x00, 0x20, 0x29],
            family: [0x01, 0x02],
            model_number: [0x03, 0x04],
            software_revision_level: vec![1, 2, 3, 4],
        }
    }

    /// MIDI 1.0 Device Inquiry (M2-104 §7.1.3): the service's bytes are the reply's fields, the
    /// family and model number least significant byte first.
    #[test]
    fn an_identity_reads_as_the_reply_with_those_bytes() {
        let read = device_identity(&identity()).expect("a valid identity");
        let u7 = |byte| U7::new(byte).unwrap();
        assert_eq!(
            read.manufacturer,
            ManufacturerId::new([0x00, 0x20, 0x29]).unwrap()
        );
        assert_eq!(read.family_code, [u7(1), u7(2)]);
        assert_eq!(read.family_member_code, [u7(3), u7(4)]);
        assert_eq!(
            read.software_revision_level,
            SoftwareRevisionLevel::from([1, 2, 3, 4].map(u7))
        );
    }

    /// "00 and 00 00 00 are not to be used" as a manufacturer id, and every byte is 7 bits: an
    /// identity that breaks either, or has a byte array of the wrong length, is none.
    #[test]
    fn an_identity_that_is_no_reply_is_none() {
        let none = [
            PlatformDeviceIdentity {
                system_exclusive_id: vec![0, 0, 0],
                ..identity()
            },
            PlatformDeviceIdentity {
                family: [0x80, 0],
                ..identity()
            },
            PlatformDeviceIdentity {
                software_revision_level: vec![1, 2, 3, 0x80],
                ..identity()
            },
            PlatformDeviceIdentity {
                system_exclusive_id: vec![0x20],
                ..identity()
            },
            PlatformDeviceIdentity {
                software_revision_level: vec![1, 2, 3],
                ..identity()
            },
        ];
        for identity in none {
            assert_eq!(device_identity(&identity), None, "{identity:?}");
        }
    }

    /// M2-104 §7.1.5: an Id is printable ASCII of at most 42 bytes, and may be empty.
    #[test]
    fn a_product_instance_id_is_printable_ascii_of_at_most_42_bytes() {
        assert_eq!(product_instance_id("SN-0001").unwrap().as_str(), "SN-0001");
        assert!(product_instance_id("").unwrap().is_empty());
        assert_eq!(product_instance_id("caf\u{e9}"), None);
        assert_eq!(product_instance_id(&"x".repeat(43)), None);
    }

    fn terminal_block() -> PlatformGroupTerminalBlock {
        PlatformGroupTerminalBlock {
            number: 1,
            name: String::new(),
            direction: 0,
            protocol: 17,
            first_group: 0,
            group_count: 4,
            max_input_bandwidth: 3,
            max_output_bandwidth: 5,
        }
    }

    /// The service's `MidiGroupTerminalBlockDirection` and `MidiGroupTerminalBlockProtocol`
    /// numbers read as the names Microsoft gives them; any other number is kept.
    #[test]
    fn a_terminal_blocks_numbers_read_as_their_names() {
        let read = |direction, protocol| {
            let block = group_terminal_block(&PlatformGroupTerminalBlock {
                direction,
                protocol,
                ..terminal_block()
            });
            (block.direction, block.protocol)
        };
        assert_eq!(
            read(1, 0),
            (
                GroupTerminalBlockDirection::BlockInput,
                GroupTerminalBlockProtocol::Unknown
            )
        );
        assert_eq!(
            read(2, 18),
            (
                GroupTerminalBlockDirection::BlockOutput,
                GroupTerminalBlockProtocol::Midi2WithJitterReduction
            )
        );
        assert_eq!(read(0, 3).1, GroupTerminalBlockProtocol::Midi1Message128);
        assert_eq!(
            read(7, 9),
            (
                GroupTerminalBlockDirection::Other(7),
                GroupTerminalBlockProtocol::Other(9)
            )
        );
    }

    /// A block's numbers pass through, an empty name as none, and its Groups read as the
    /// spec's Group and count fields.
    #[test]
    fn a_terminal_blocks_fields_pass_through() {
        let read = group_terminal_block(&PlatformGroupTerminalBlock {
            name: "Keys".into(),
            ..terminal_block()
        });
        assert_eq!(read.name.as_deref(), Some("Keys"));
        assert_eq!(read.number, 1);
        assert_eq!(read.first_group.value().map(|g| g.get()), Some(0));
        assert_eq!(read.group_count.value().map(|n| n.get()), Some(4));
        assert_eq!(
            read.max_device_input_bandwidth_in_4k_bits_per_second_units,
            3
        );
        assert_eq!(
            read.max_device_output_bandwidth_in_4k_bits_per_second_units,
            5
        );
        assert_eq!(group_terminal_block(&terminal_block()).name, None);
        let reserved = group_terminal_block(&PlatformGroupTerminalBlock {
            group_count: 17,
            ..terminal_block()
        });
        assert!(matches!(reserved.group_count, MaybeReserved::Reserved(_)));
    }
}
