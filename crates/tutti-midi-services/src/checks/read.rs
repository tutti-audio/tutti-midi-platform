//! What the service declares of an endpoint, read as a receiver reads what a device reports:
//! the service's numbers become `tutti-ump`'s Endpoint Info and Function Block fields, and a
//! number outside a field's table is the field's reserved raw.
//!
//! The numbers are the spec's (M2-104 §7.1.2, §7.1.8), so the mapping runs on every target.

use tutti_ump::discovery::Protocols;
use tutti_ump::function_block::{Info, UserInterfaceHint};
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::{EndpointInfo, Protocol, UmpVersion};
use tutti_ump::sysex8::MaxStreams;

use super::declared::{Block, PlatformBlock, PlatformInfo};

/// What the service declares of an endpoint: its Endpoint Info and its Function Blocks.
///
/// An endpoint whose discovery has not completed declares what the service defaulted from
/// its transport, and no blocks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Declared {
    /// The protocols it supports, its JR Timestamp capabilities, its UMP version and how
    /// many Function Blocks it declares.
    pub info: EndpointInfo,
    /// The Function Blocks it declares, in the service's order.
    pub blocks: Vec<Block>,
    /// The protocol the service and the endpoint agreed on, filled in by MIDI 2.0 protocol
    /// negotiation. `None` when they have agreed on none (yet), which is neither MIDI 1.0 nor
    /// MIDI 2.0.
    pub protocol: Option<Protocol>,
}

/// The Endpoint Info Notification `info` reads as. A count of Function Blocks above 32
/// saturates to the most the field holds, as a count read from ALSA does.
pub(crate) fn endpoint_info(info: &PlatformInfo) -> EndpointInfo {
    EndpointInfo {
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
pub(crate) fn function_block(block: &PlatformBlock) -> Block {
    let user_interface_hint = match block.ui_hint.cast_unsigned() & 0x3 {
        0 => UserInterfaceHint::Unknown,
        1 => UserInterfaceHint::Receiver,
        2 => UserInterfaceHint::Sender,
        _ => UserInterfaceHint::Both,
    };
    // `0` is no MIDI 1.0 port and no MIDI-CI version; any other number is the field's
    // value, or its reserved raw.
    Block {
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
mod tests;
