//! What the service declares of an endpoint, read as a receiver reads what a device reports:
//! the service's numbers become `tutti-ump`'s Endpoint Info and Function Block fields, and a
//! number outside a field's table is the field's reserved raw.
//!
//! The numbers are the spec's (M2-104 §7.1.2, §7.1.8), so the mapping runs on every target.

use tutti_ump::discovery::Protocols;
use tutti_ump::function_block::{Info, UserInterfaceHint};
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::{self, Protocol, UmpVersion};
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

/// The Endpoint Info Notification `info` reads as. A count of Function Blocks above 32
/// saturates to the most the field holds, as a count read from ALSA does.
///
/// M2-104 §7.1.2 reserves a count of 0x21-0x7F, so a service that reports one is at fault,
/// and the saturated 32 reads as a valid count. The service's count is a byte and the field
/// is seven bits, so keeping the reserved value needs `tutti-ump` to build a `MaybeReserved`
/// from an OS's count (`MaybeReserved::from_raw` is for a raw the field holds); until it does
/// this saturates.
pub(crate) fn endpoint_info(info: &PlatformEndpointInfo) -> stream::EndpointInfo {
    stream::EndpointInfo {
        version: UmpVersion {
            major: info.version_major,
            minor: info.version_minor,
        },
        static_function_blocks: info.static_blocks,
        number_of_function_blocks: MaybeReserved::from_raw(info.block_count.min(32)),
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

/// The service's number as the byte the spec's field holds: one that is no byte is
/// `u8::MAX`, which no field of a block defines.
fn byte(value: i32) -> u8 {
    u8::try_from(value).unwrap_or(u8::MAX)
}

/// The Function Block `block` reads as, its name `None` when empty. The UI hint is the two
/// bits the wire carries, so the bits above them are not part of it.
pub(crate) fn function_block(block: &PlatformFunctionBlockInfo) -> FunctionBlockInfo {
    let user_interface_hint = match block.ui_hint.cast_unsigned() & 0x3 {
        0 => UserInterfaceHint::Unknown,
        1 => UserInterfaceHint::Receiver,
        2 => UserInterfaceHint::Sender,
        _ => UserInterfaceHint::Both,
    };
    // `0` is no MIDI 1.0 port and no MIDI-CI version; any other number is the field's
    // value, or its reserved raw.
    FunctionBlockInfo {
        info: Info {
            active: block.active,
            number: MaybeReserved::from_raw(block.number),
            direction: MaybeReserved::from_raw(byte(block.direction)),
            user_interface_hint,
            midi1: (block.midi1 != 0).then(|| MaybeReserved::from_raw(byte(block.midi1))),
            first_group: MaybeReserved::from_raw(block.first_group),
            groups_spanned: MaybeReserved::from_raw(block.groups),
            midi_ci_version: (block.ci_version != 0)
                .then(|| MaybeReserved::from_raw(block.ci_version)),
            max_sysex8_streams: MaxStreams::new(block.max_sysex8_streams),
        },
        name: (!block.name.is_empty()).then(|| block.name.clone()),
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

    /// M2-104 §7.1.2: a count of Function Blocks above 32 is more than the field holds, and
    /// reads as the most it does, 32, as a count read from ALSA does.
    /// Spec: m2-104/6.1.1#2
    #[test]
    fn a_block_count_above_32_saturates_to_32() {
        let read = endpoint_info(&PlatformEndpointInfo {
            block_count: 40,
            ..info()
        });
        assert_eq!(
            read.number_of_function_blocks,
            MaybeReserved::Value(Count::new(32).unwrap())
        );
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
        });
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
        });
        assert_eq!(nameless.name, None);
        assert_eq!(nameless.info.direction.value(), Some(Direction::Input));
        assert_eq!(
            nameless.info.midi1.and_then(|m| m.value()),
            Some(Midi1Bandwidth::Unrestricted)
        );
    }

    /// M2-104 §7.1.8: a direction of `0b00`, which the spec reserves, reads as the reserved
    /// direction, and a number that is no byte reads as reserved too.
    #[test]
    fn a_reserved_direction_is_kept_as_read() {
        for direction in [0, -1, 300] {
            let read = function_block(&PlatformFunctionBlockInfo {
                direction,
                ..block()
            });
            assert!(
                matches!(read.info.direction, MaybeReserved::Reserved(_)),
                "{direction}: {:?}",
                read.info.direction
            );
        }
    }

    /// The UI hint is two bits: a service number above them reads as its low two bits.
    #[test]
    fn a_ui_hint_is_its_low_two_bits() {
        let read = |ui_hint| {
            function_block(&PlatformFunctionBlockInfo { ui_hint, ..block() })
                .info
                .user_interface_hint
        };
        assert_eq!(
            [0, 1, 2, 3, 6].map(read),
            [
                UserInterfaceHint::Unknown,
                UserInterfaceHint::Receiver,
                UserInterfaceHint::Sender,
                UserInterfaceHint::Both,
                UserInterfaceHint::Sender
            ]
        );
    }
}
