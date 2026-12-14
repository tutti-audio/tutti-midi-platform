//! The endpoints a process creates: a virtual source, a virtual destination, and a
//! virtual UMP Endpoint that declares Function Blocks.

use tutti_ump::function_block::{
    Direction, Info, Midi1Bandwidth, MidiCiVersion, UserInterfaceHint,
};
use tutti_ump::reserved::MaybeReserved;

/// `MIDIUMPFunctionBlockDirection` of `MIDIMessages.h`: the spec's direction field
/// (M2-104 §7.1.8) `0b01` input, `0b10` output, `0b11` bidirectional.
pub(crate) const DIRECTION_INPUT: i32 = 1;
pub(crate) const DIRECTION_OUTPUT: i32 = 2;
pub(crate) const DIRECTION_BIDIRECTIONAL: i32 = 3;

/// `MIDIUMPFunctionBlockMIDI1Info`: the spec's MIDI 1.0 port field.
pub(crate) const MIDI1_NOT_A_PORT: i32 = 0;
pub(crate) const MIDI1_UNRESTRICTED: i32 = 1;
pub(crate) const MIDI1_RESTRICTED: i32 = 2;

/// `MIDIUMPFunctionBlockUIHint`: the spec's UI hint field.
pub(crate) const UI_HINT_UNKNOWN: i32 = 0;
pub(crate) const UI_HINT_RECEIVER: i32 = 1;
pub(crate) const UI_HINT_SENDER: i32 = 2;
pub(crate) const UI_HINT_BOTH: i32 = 3;

/// The largest value of a `MIDIUInteger7`, the type of the groups spanned and of
/// the SysEx 8 streams.
const MAX_UINTEGER7: u8 = 0x7F;

/// A field of a Function Block that holds a reserved value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BlockField {
    /// The block number.
    Id,
    /// The direction.
    Direction,
    /// The MIDI 1.0 port status.
    Midi1,
    /// The first Group.
    FirstGroup,
    /// The number of Groups spanned.
    GroupSpan,
}

impl core::fmt::Display for BlockField {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::Id => "block number",
            Self::Direction => "direction",
            Self::Midi1 => "MIDI 1.0 port status",
            Self::FirstGroup => "first Group",
            Self::GroupSpan => "Groups spanned",
        })
    }
}

/// Why a Function Block cannot be created on a CoreMIDI endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BlockRefusal {
    /// A field holds a value the spec reserves, which has no CoreMIDI value.
    #[error("a Function Block's {0} is a reserved value")]
    Reserved(BlockField),
    /// CoreMIDI numbers an endpoint's blocks by position, so block `id` is
    /// the `id`th block and the blocks' numbers run 0, 1, 2 without a gap.
    #[error("CoreMIDI numbers blocks by position: block {id} is at position {position}")]
    IdIsNotPosition {
        /// The block's number.
        id: u8,
        /// Its position among the blocks, ordered by number.
        position: usize,
    },
    /// `MIDIUMPMutableFunctionBlock` has no MIDI-CI version, so a block that
    /// declares one cannot say so.
    #[error("CoreMIDI cannot declare a MIDI-CI version ({version:?}) on block {id}")]
    MidiCiVersion {
        /// The block's number.
        id: u8,
        /// The MIDI-CI message version it declares.
        version: MaybeReserved<MidiCiVersion>,
    },
    /// The number of SysEx 8 streams is past the 7 bits CoreMIDI holds.
    #[error("block {id} declares {streams} SysEx 8 streams, and CoreMIDI holds at most 127")]
    Sysex8Streams {
        /// The block's number.
        id: u8,
        /// The streams it declares.
        streams: u8,
    },
}

/// One Function Block as `initWithName:direction:firstGroup:totalGroupsSpanned:
/// maxSysEx8Streams:MIDI1Info:UIHint:isEnabled:` takes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct PlatformBlock {
    /// `name`: empty for a block with none.
    pub(crate) name: String,
    /// `direction`, `kMIDIUMPFunctionBlockDirection*`.
    pub(crate) direction: i32,
    /// `firstGroup`.
    pub(crate) first_group: u8,
    /// `totalGroupsSpanned`.
    pub(crate) groups_spanned: u8,
    /// `maxSysEx8Streams`.
    pub(crate) max_sysex8_streams: u8,
    /// `MIDI1Info`, `kMIDIUMPFunctionBlockMIDI1Info*`.
    pub(crate) midi1: i32,
    /// `UIHint`, `kMIDIUMPFunctionBlockUIHint*`.
    pub(crate) ui_hint: i32,
    /// `isEnabled`: the spec's active flag.
    pub(crate) enabled: bool,
}

/// The blocks as the platform creates them, in the order CoreMIDI numbers them.
///
/// # Errors
///
/// [`BlockRefusal`] for the first block (in number order) CoreMIDI cannot carry.
pub(crate) fn platform_blocks(
    blocks: &[(Info, Option<&str>)],
) -> Result<Vec<PlatformBlock>, BlockRefusal> {
    let mut numbered = Vec::with_capacity(blocks.len());
    for (info, name) in blocks {
        let id = info
            .number
            .value()
            .ok_or(BlockRefusal::Reserved(BlockField::Id))?;
        numbered.push((id.get(), info, *name));
    }
    numbered.sort_by_key(|(id, ..)| *id);
    numbered
        .into_iter()
        .enumerate()
        .map(|(position, (id, info, name))| {
            if usize::from(id) != position {
                return Err(BlockRefusal::IdIsNotPosition { id, position });
            }
            platform_block(id, info, name)
        })
        .collect()
}

fn platform_block(id: u8, info: &Info, name: Option<&str>) -> Result<PlatformBlock, BlockRefusal> {
    if let Some(version) = info.midi_ci_version {
        return Err(BlockRefusal::MidiCiVersion { id, version });
    }
    if info.max_sysex8_streams.get() > MAX_UINTEGER7 {
        return Err(BlockRefusal::Sysex8Streams {
            id,
            streams: info.max_sysex8_streams.get(),
        });
    }
    let direction = match info.direction {
        MaybeReserved::Value(Direction::Input) => DIRECTION_INPUT,
        MaybeReserved::Value(Direction::Output) => DIRECTION_OUTPUT,
        MaybeReserved::Value(Direction::Bidirectional) => DIRECTION_BIDIRECTIONAL,
        MaybeReserved::Reserved(_) => return Err(BlockRefusal::Reserved(BlockField::Direction)),
    };
    let midi1 = match info.midi1 {
        None => MIDI1_NOT_A_PORT,
        Some(MaybeReserved::Value(Midi1Bandwidth::Unrestricted)) => MIDI1_UNRESTRICTED,
        Some(MaybeReserved::Value(Midi1Bandwidth::Restricted)) => MIDI1_RESTRICTED,
        Some(MaybeReserved::Reserved(_)) => return Err(BlockRefusal::Reserved(BlockField::Midi1)),
    };
    let ui_hint = match info.user_interface_hint {
        UserInterfaceHint::Unknown => UI_HINT_UNKNOWN,
        UserInterfaceHint::Receiver => UI_HINT_RECEIVER,
        UserInterfaceHint::Sender => UI_HINT_SENDER,
        UserInterfaceHint::Both => UI_HINT_BOTH,
    };
    let first_group = info
        .first_group
        .value()
        .ok_or(BlockRefusal::Reserved(BlockField::FirstGroup))?;
    let groups = info
        .groups_spanned
        .value()
        .ok_or(BlockRefusal::Reserved(BlockField::GroupSpan))?;
    Ok(PlatformBlock {
        name: name.unwrap_or_default().to_owned(),
        direction,
        first_group: first_group.get(),
        groups_spanned: groups.get(),
        max_sysex8_streams: info.max_sysex8_streams.get(),
        midi1,
        ui_hint,
        enabled: info.active,
    })
}

/// The numbers CoreMIDI gave the blocks, in the order they were registered, from the
/// `(name, number)` pairs it lists: by name when every registered name is non-empty
/// and distinct, since a listing need not keep the order, and otherwise in the
/// listed order, which the count guards. `None` when the listing is not of the
/// registered blocks: another count, or a name that is not listed exactly once.
pub(crate) fn numbers_in_registered_order(
    registered: &[PlatformBlock],
    listed: &[(String, u8)],
) -> Option<Vec<u8>> {
    if registered.len() != listed.len() {
        return None;
    }
    let names: Vec<&str> = registered.iter().map(|b| b.name.as_str()).collect();
    let distinct = names
        .iter()
        .enumerate()
        .all(|(i, name)| !name.is_empty() && !names[..i].contains(name));
    if !distinct {
        return Some(listed.iter().map(|(_, number)| *number).collect());
    }
    names
        .iter()
        .map(|name| {
            let mut found = listed.iter().filter(|(listed, _)| listed == name);
            match (found.next(), found.next()) {
                (Some((_, number)), None) => Some(*number),
                _ => None,
            }
        })
        .collect()
}

#[cfg(test)]
mod blocks_tests {
    use super::*;
    use tutti_ump::sysex8::MaxStreams;

    use crate::test_support::OsFunctionBlock;

    fn os_block(id: u8) -> OsFunctionBlock {
        OsFunctionBlock::base(id)
    }

    fn info(block: OsFunctionBlock) -> Info {
        block.info()
    }

    /// M2-104 §7.1.8: the direction field's values `0b01`, `0b10` and `0b11` are
    /// the numbers `MIDIMessages.h` gives input, output and bidirectional, and the
    /// Group fields, the stream count and the active flag pass through.
    #[test]
    fn a_blocks_fields_become_the_platform_numbers_of_the_same_spec_values() {
        for (direction, platform) in [(1, 1), (2, 2), (3, 3)] {
            let blocks = platform_blocks(&[(
                info(OsFunctionBlock {
                    direction,
                    ..os_block(0)
                }),
                None,
            )])
            .unwrap();
            assert_eq!(blocks[0].direction, platform);
        }
        let block = OsFunctionBlock {
            active: false,
            direction: 2,
            ui_hint: UserInterfaceHint::Sender,
            midi1: 2,
            first_group: 5,
            groups_spanned: 3,
            max_sysex8_streams: MaxStreams::new(7),
            ..os_block(0)
        };
        let blocks = platform_blocks(&[(info(block), Some("Keys"))]).unwrap();
        assert_eq!(
            blocks,
            [PlatformBlock {
                name: "Keys".into(),
                direction: 2,
                first_group: 5,
                groups_spanned: 3,
                max_sysex8_streams: 7,
                midi1: 2,
                ui_hint: 2,
                enabled: false,
            }]
        );
    }

    /// The UI hint and MIDI 1.0 port fields are two bits on the wire (§7.1.8), and
    /// each of their defined values maps to the one number of that value.
    #[test]
    fn each_ui_hint_and_midi1_port_value_has_its_own_platform_number() {
        let hints = [
            UserInterfaceHint::Unknown,
            UserInterfaceHint::Receiver,
            UserInterfaceHint::Sender,
            UserInterfaceHint::Both,
        ]
        .map(|ui_hint| {
            platform_blocks(&[(
                info(OsFunctionBlock {
                    ui_hint,
                    ..os_block(0)
                }),
                None,
            )])
            .unwrap()[0]
                .ui_hint
        });
        assert_eq!(hints, [0, 1, 2, 3]);
        let ports = [0, 1, 2].map(|midi1| {
            platform_blocks(&[(
                info(OsFunctionBlock {
                    midi1,
                    ..os_block(0)
                }),
                None,
            )])
            .unwrap()[0]
                .midi1
        });
        assert_eq!(ports, [0, 1, 2]);
    }

    /// CoreMIDI numbers blocks by position, so blocks given out of order come out in
    /// number order, which is the number CoreMIDI will give each.
    #[test]
    fn blocks_are_ordered_by_their_number() {
        let blocks = platform_blocks(&[
            (info(os_block(1)), Some("second")),
            (info(os_block(0)), Some("first")),
        ])
        .unwrap();
        let names: Vec<&str> = blocks.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["first", "second"]);
    }

    /// A gap in the numbers is refused: CoreMIDI would number the second block 1, and
    /// a peer reading block 2 would find none.
    #[test]
    fn a_gap_in_the_block_numbers_is_refused_by_name() {
        assert_eq!(
            platform_blocks(&[(info(os_block(0)), None), (info(os_block(2)), None)]),
            Err(BlockRefusal::IdIsNotPosition { id: 2, position: 1 })
        );
        assert_eq!(
            platform_blocks(&[(info(os_block(3)), None)]),
            Err(BlockRefusal::IdIsNotPosition { id: 3, position: 0 })
        );
    }

    /// `MIDIUMPMutableFunctionBlock` has no MIDI-CI version: a block that declares
    /// one is refused, never created without it.
    #[test]
    fn a_midi_ci_version_is_refused_by_name() {
        let block = OsFunctionBlock {
            midi_ci_version: 2,
            ..os_block(0)
        };
        assert_eq!(
            platform_blocks(&[(info(block), None)]),
            Err(BlockRefusal::MidiCiVersion {
                id: 0,
                version: MaybeReserved::Value(MidiCiVersion::new(2).unwrap())
            })
        );
    }

    /// `maxSysEx8Streams` is a `MIDIUInteger7`: 127 fits and 128 is refused.
    #[test]
    fn sysex8_streams_past_seven_bits_are_refused() {
        let streams = |n| OsFunctionBlock {
            max_sysex8_streams: MaxStreams::new(n),
            ..os_block(0)
        };
        assert!(platform_blocks(&[(info(streams(127)), None)]).is_ok());
        assert_eq!(
            platform_blocks(&[(info(streams(128)), None)]),
            Err(BlockRefusal::Sysex8Streams {
                id: 0,
                streams: 128
            })
        );
    }

    /// A reserved direction (`0b00`) or MIDI 1.0 status (`0b11`) has no CoreMIDI
    /// value and is refused.
    #[test]
    fn a_reserved_direction_or_midi1_status_is_refused() {
        assert_eq!(
            platform_blocks(&[(
                info(OsFunctionBlock {
                    direction: 0,
                    ..os_block(0)
                }),
                None
            )]),
            Err(BlockRefusal::Reserved(BlockField::Direction))
        );
        assert_eq!(
            platform_blocks(&[(
                info(OsFunctionBlock {
                    midi1: 3,
                    ..os_block(0)
                }),
                None
            )]),
            Err(BlockRefusal::Reserved(BlockField::Midi1))
        );
    }

    /// No blocks is an endpoint with none: the empty list maps to the empty list.
    #[test]
    fn no_blocks_map_to_no_blocks() {
        assert_eq!(platform_blocks(&[]), Ok(Vec::new()));
    }

    fn named(name: &str) -> PlatformBlock {
        PlatformBlock {
            name: name.into(),
            direction: 3,
            first_group: 0,
            groups_spanned: 1,
            max_sysex8_streams: 0,
            midi1: 0,
            ui_hint: 0,
            enabled: true,
        }
    }

    fn listed(pairs: &[(&str, u8)]) -> Vec<(String, u8)> {
        pairs.iter().map(|(n, k)| ((*n).into(), *k)).collect()
    }

    /// Distinct names are matched by name, so a listing in another order still gives
    /// each registered block its own number.
    #[test]
    fn numbers_are_matched_to_registered_blocks_by_name() {
        let registered = [named("a"), named("b")];
        assert_eq!(
            numbers_in_registered_order(&registered, &listed(&[("b", 7), ("a", 6)])),
            Some(vec![6, 7])
        );
    }

    /// Names that repeat or are empty cannot identify a block, so the listed order is
    /// the registered order.
    #[test]
    fn numbers_of_unnamed_or_repeated_blocks_follow_the_listed_order() {
        let registered = [named(""), named("")];
        assert_eq!(
            numbers_in_registered_order(&registered, &listed(&[("", 4), ("", 5)])),
            Some(vec![4, 5])
        );
        let twins = [named("x"), named("x")];
        assert_eq!(
            numbers_in_registered_order(&twins, &listed(&[("x", 1), ("x", 2)])),
            Some(vec![1, 2])
        );
    }

    /// A listing of another count, or without a registered name, is not of the
    /// registered blocks.
    #[test]
    fn a_listing_that_is_not_of_the_registered_blocks_has_no_numbers() {
        let registered = [named("a"), named("b")];
        assert_eq!(
            numbers_in_registered_order(&registered, &listed(&[("a", 1)])),
            None
        );
        assert_eq!(
            numbers_in_registered_order(&registered, &listed(&[("a", 1), ("c", 2)])),
            None
        );
        assert_eq!(
            numbers_in_registered_order(&registered, &listed(&[("a", 1), ("a", 2)])),
            None
        );
        // Unnamed blocks are matched by order, so only the count can refuse a listing.
        let unnamed = [named(""), named("")];
        assert_eq!(
            numbers_in_registered_order(&unnamed, &listed(&[("", 1)])),
            None
        );
    }
}

/// How `registerFunctionBlocks:markAsStatic:error:` failed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RegisterFailure<E> {
    /// CoreMIDI returned an `NSError`.
    Refused(E),
    /// It returned `NO` with no `NSError`.
    Unreported,
}

/// The outcome of a registration that reported a failure.
///
/// A refusal is its error. A `NO` without an error is accepted when the endpoint
/// holds `count` blocks, which `held` reads, and is `unreported` otherwise: a
/// count that differs means the blocks were not registered.
pub(crate) fn settle_register<E>(
    result: Result<(), RegisterFailure<E>>,
    count: usize,
    held: impl FnOnce() -> usize,
    unreported: E,
) -> Result<(), E> {
    match result {
        Ok(()) => Ok(()),
        Err(RegisterFailure::Refused(error)) => Err(error),
        Err(RegisterFailure::Unreported) if held() == count => Ok(()),
        Err(RegisterFailure::Unreported) => Err(unreported),
    }
}

/// An object that is taken down when dropped unless it was released first.
///
/// An endpoint that is enabled must be disabled before it is released, so an
/// unfinished creation that is dropped, or fails, takes it down.
pub(crate) struct TakeDown<T> {
    held: Option<T>,
    dispose: fn(T),
}

impl<T> TakeDown<T> {
    /// Holds `held`; `dispose` takes it down.
    pub(crate) fn new(held: T, dispose: fn(T)) -> Self {
        Self {
            held: Some(held),
            dispose,
        }
    }

    /// The held object, until it is taken down or released.
    pub(crate) fn get(&self) -> Option<&T> {
        self.held.as_ref()
    }

    /// Takes the object down now.
    pub(crate) fn dispose(&mut self) {
        if let Some(held) = self.held.take() {
            (self.dispose)(held);
        }
    }

    /// The object, no longer taken down on drop: the creation finished.
    pub(crate) fn release(&mut self) -> Option<T> {
        self.held.take()
    }
}

impl<T> Drop for TakeDown<T> {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[cfg(test)]
mod endpoint_create_tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn an_unreported_registration_is_accepted_only_when_the_held_count_matches() {
        let unreported = || Err(RegisterFailure::<&str>::Unreported);
        assert_eq!(settle_register(unreported(), 2, || 2, "none"), Ok(()));
        assert_eq!(settle_register(unreported(), 2, || 1, "none"), Err("none"));
        assert_eq!(settle_register(unreported(), 2, || 3, "none"), Err("none"));
        assert_eq!(
            settle_register(Err(RegisterFailure::Refused("no")), 2, || 2, "none"),
            Err("no"),
            "a refusal is never accepted"
        );
    }

    #[test]
    fn an_unfinished_object_is_taken_down_on_drop_and_a_released_one_is_not() {
        thread_local!(static DOWN: Cell<u32> = const { Cell::new(0) });
        fn down(_: u8) {
            DOWN.with(|d| d.set(d.get() + 1));
        }
        drop(TakeDown::new(1, down));
        assert_eq!(DOWN.with(Cell::get), 1);
        let mut finished = TakeDown::new(2, down);
        assert_eq!(finished.release(), Some(2));
        drop(finished);
        assert_eq!(DOWN.with(Cell::get), 1);
        let mut failed = TakeDown::new(3, down);
        failed.dispose();
        drop(failed);
        assert_eq!(
            DOWN.with(Cell::get),
            2,
            "a disposed object is taken down once"
        );
    }
}

#[cfg(target_os = "macos")]
mod coremidi {
    use super::*;
    use crate::client::Client;
    use crate::error::{Error, Operation, catch};
    use crate::input::{Counts, Receiver};
    use crate::output::{EventList, capacity};
    use block2::DynBlock;
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use coremidi_sys::{
        MIDIDestinationCreateWithProtocol, MIDIEndpointDispose, MIDIEndpointRef, MIDIProtocolID,
        MIDIReceivedEventList, MIDISourceCreateWithProtocol, MIDITimeStamp, kMIDIProtocol_1_0,
        kMIDIProtocol_2_0,
    };
    use objc2::AnyThread;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyClass;
    use objc2_core_midi::{
        MIDI2DeviceInfo, MIDI2DeviceManufacturer, MIDI2DeviceRevisionLevel,
        MIDIProtocolID as Protocol_, MIDIUMPFunctionBlockDirection, MIDIUMPFunctionBlockMIDI1Info,
        MIDIUMPFunctionBlockUIHint, MIDIUMPMutableEndpoint, MIDIUMPMutableFunctionBlock,
    };
    use objc2_foundation::{NSArray, NSError, NSString};
    use std::fmt;
    use std::sync::Arc;
    use std::time::Duration;
    use tutti_midi1::U7;
    use tutti_midi1::device_inquiry::IdentityReply;
    use tutti_rt_lock::RwLock;
    use tutti_rt_main_thread::MainThreadMarker;
    use tutti_ump::Ump;
    use tutti_ump::function_block::{Info, Number};
    use tutti_ump::stream::{ProductInstanceId, Protocol};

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

    /// Send this timestamp to mean "now" (CoreMIDI treats 0 as immediate delivery).
    const MIDI_TIMESTAMP_NOW: MIDITimeStamp = 0;

    /// A CoreMIDI virtual source (`MIDISourceCreateWithProtocol`) that speaks the UMP protocol it was created with.
    ///
    /// It carries UMP words end to end, so JR Timestamps and other MIDI-2-only
    /// messages survive to the wire. Owns its endpoint, which is disposed on drop.
    ///
    /// `Send` and `Sync` without an `unsafe impl`: the endpoint is an opaque `u32`
    /// handle into CoreMIDI, whose objects are internally synchronised.
    #[derive(Debug)]
    #[must_use = "dropping it removes the virtual source"]
    pub struct VirtualSource {
        source: MIDIEndpointRef,
        protocol: MIDIProtocolID,
    }

    impl VirtualSource {
        /// Creates a virtual source named `name` carrying `protocol` on `client`,
        /// visible to other apps as a UMP-capable MIDI source.
        ///
        /// # Errors
        ///
        /// [`Error::Os`] when CoreMIDI refuses the endpoint.
        pub fn new(client: Client, name: &str, protocol: Protocol) -> Result<Self, Error> {
            let protocol = protocol_id(protocol);
            let source_name = CFString::new(name);
            let client = client.get();

            let mut source: MIDIEndpointRef = 0;
            // SAFETY: `client` is the live process-wide client; `source_name` outlives
            // the call and `source` is a valid out-pointer.
            let status = unsafe {
                MIDISourceCreateWithProtocol(
                    client,
                    source_name.as_concrete_TypeRef(),
                    protocol,
                    &mut source,
                )
            };
            Error::check(Operation::MIDISourceCreateWithProtocol, status)?;
            Ok(Self { source, protocol })
        }

        /// Publishes one UMP message to the endpoint's subscribers, delivered now.
        ///
        /// The message's words are its type's length (`Ump::words`: a JR Timestamp
        /// is 1 word, a note 1 to 2, SysEx8 4). CoreMIDI copies them, so no lifetime
        /// escapes this call.
        ///
        /// # Errors
        ///
        /// [`Error::Os`] when `MIDIReceivedEventList` returns a non-zero status, and
        /// [`Error::EventListFull`] when the message does not fit an event list (a
        /// message is at most 4 words, so it always does).
        pub fn send(&self, ump: &Ump) -> Result<(), Error> {
            publish(self.source, self.protocol, ump)
        }
    }

    /// Publishes one UMP message on the source `endpoint` in `protocol`, delivered now.
    ///
    /// `endpoint` is a live source: the caller keeps it alive across the call, and
    /// disposes it only when no call is running. The list CoreMIDI reads is built here and copied by the call.
    pub(crate) fn publish(
        endpoint: MIDIEndpointRef,
        protocol: MIDIProtocolID,
        ump: &Ump,
    ) -> Result<(), Error> {
        // A single message is at most 4 words, one packet.
        let mut buffer = [0u32; capacity(1, 4)];
        let list = EventList::new(&mut buffer, protocol, [(MIDI_TIMESTAMP_NOW, ump.words())])?;
        // SAFETY: `endpoint` is a live source (the caller's contract), and `list`
        // points to an initialised event list that outlives the call, which CoreMIDI
        // copies.
        let status = unsafe { MIDIReceivedEventList(endpoint, list.as_ptr()) };

        Error::check(Operation::MIDIReceivedEventList, status)
    }

    impl Drop for VirtualSource {
        fn drop(&mut self) {
            // SAFETY: the endpoint was created in `new` and is disposed exactly once,
            // here. Its client is process-wide and outlives it.
            unsafe { MIDIEndpointDispose(self.source) };
        }
    }

    #[cfg(test)]
    mod source_tests {
        use super::*;
        use crate::client::test_client;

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

        /// A message of every length reaches the endpoint: a 1-word JR Timestamp, a
        /// 2-word MIDI 2.0 note and a 4-word SysEx8 each fit the event list.
        #[test]
        fn a_message_of_each_length_is_sent() {
            let source = VirtualSource::new(test_client(), "tutti-core-midi-test", Protocol::Midi2)
                .expect("CoreMIDI");
            assert_eq!(source.send(&Ump::masked([0x0020_1234, 0, 0, 0])), Ok(()));
            assert_eq!(
                source.send(&Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0])),
                Ok(())
            );
            assert_eq!(source.send(&Ump::masked([0x5001_0000, 1, 2, 3])), Ok(()));
        }
    }

    /// A CoreMIDI virtual destination that speaks the **MIDI 2.0 (UMP) protocol**:
    /// other apps see a UMP-capable destination, and every UMP message sent to it is
    /// handed to the callback given at creation, on CoreMIDI's delivery thread, with
    /// its time. A packet carries several messages back to back, each one's length
    /// in its message type; the callback gets one call per message, in order, with
    /// its packet's time. The time is the Mach host clock's reading (the one
    /// [`host_ticks`](crate::host_ticks) reads) as the duration since that clock's
    /// origin, or `None` when the sender gave no time (a host time of 0: delivery
    /// now). A packet that ends inside a message drops that tail and counts it
    /// ([`truncated`](Self::truncated)). Owns its endpoint, which is disposed on
    /// drop.
    ///
    /// # A panic in the callback
    ///
    /// A panic out of the callback is contained and ends the delivery: the callback
    /// is not called again ([`panicked`](Self::panicked)).
    ///
    /// # Drop
    ///
    /// `MIDIServices.h` does not say whether a call already running on CoreMIDI's
    /// thread has returned when `MIDIEndpointDispose` does, nor whether one can
    /// start after it. The drop therefore disposes the endpoint, then takes the
    /// callback out of the state it shares with the block under the callback's lock:
    /// it waits for a call in progress, and afterwards the callback is neither
    /// running nor callable, and is dropped on the dropping thread. The block itself
    /// is never freed, so a call CoreMIDI still has in flight finds the state empty:
    /// each destination keeps a few dozen bytes for the life of the process.
    ///
    /// Dropping a destination from inside its own callback deadlocks, since the
    /// callback holds that lock.
    pub struct VirtualDestination {
        endpoint: MIDIEndpointRef,
        // Dropped after `endpoint` is disposed (see `Drop`).
        receiver: Receiver,
    }

    impl fmt::Debug for VirtualDestination {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("VirtualDestination")
                .field("endpoint", &self.endpoint)
                .finish_non_exhaustive()
        }
    }

    impl VirtualDestination {
        /// Publishes a virtual destination named `name` carrying `protocol` on
        /// `client`; `on_ump` gets each message sent to it.
        ///
        /// # Errors
        ///
        /// [`Error::Os`] when the endpoint cannot be created.
        pub fn new<F>(
            client: Client,
            name: &str,
            protocol: Protocol,
            on_ump: F,
        ) -> Result<Self, Error>
        where
            F: FnMut(Option<Duration>, Ump) + Send + 'static,
        {
            let protocol = protocol_id(protocol);
            let client = client.get();
            let receiver = Receiver::ump(on_ump);
            let name = CFString::new(name);
            let mut endpoint: MIDIEndpointRef = 0;
            // SAFETY: `client` is a live client, `name` outlives the call, `endpoint`
            // is a valid out-pointer, and the block is a valid Objective-C block
            // CoreMIDI copies (and so retains) before the call returns; the block
            // never reads its reference-constant argument.
            let status = unsafe {
                MIDIDestinationCreateWithProtocol(
                    client,
                    name.as_concrete_TypeRef(),
                    protocol,
                    &mut endpoint,
                    receiver.block(),
                )
            };
            Error::check(Operation::MIDIDestinationCreateWithProtocol, status)?;
            Ok(Self { endpoint, receiver })
        }

        /// How many packets ended inside a message, whose tail was dropped.
        #[must_use]
        pub fn truncated(&self) -> u64 {
            self.receiver.truncated()
        }

        /// Whether the callback panicked. The panic was contained, and the callback
        /// is not called again.
        #[must_use]
        pub fn panicked(&self) -> bool {
            self.receiver.panicked()
        }
    }

    impl Drop for VirtualDestination {
        fn drop(&mut self) {
            // SAFETY: the endpoint is ours, created above and disposed once. The
            // receiver, dropped after this, then empties the callback.
            unsafe {
                MIDIEndpointDispose(self.endpoint);
            }
        }
    }

    /// A 14-bit value as the two 7-bit bytes the wire holds it in, LSB first (M2-104
    /// §7.1.3): `MIDIUInteger14`.
    fn uinteger14(bytes: [U7; 2]) -> u16 {
        u16::from(bytes[0].get()) | (u16::from(bytes[1].get()) << 7)
    }

    /// A CoreMIDI virtual UMP Endpoint (`MIDIUMPMutableEndpoint`) that declares its
    /// Function Blocks.
    ///
    /// [`new`](Self::new) makes it: it registers the blocks as static, enables the
    /// endpoint and reads the blocks back, each CoreMIDI call once, in that order.
    ///
    /// Other apps see one UMP Endpoint with the blocks it was created with, a source
    /// they read from and a destination they write to. Its [`sender`](Self::sender)
    /// publishes on the source, and `on_ump` receives what is written to the
    /// destination, as [`VirtualDestination`](crate::VirtualDestination)'s callback does (the
    /// same receive block and drop order). Dropping it disables the
    /// endpoint, which removes it from other apps, and then releases it.
    ///
    /// It stays on the main thread that made it:
    ///
    /// ```compile_fail,E0277
    /// fn send<T: Send>() {}
    /// send::<tutti_core_midi::VirtualEndpoint>();
    /// ```
    #[must_use = "dropping it removes the endpoint"]
    pub struct VirtualEndpoint {
        // `None` only while `Drop` releases it.
        endpoint: Option<Retained<MIDIUMPMutableEndpoint>>,
        sender: UmpSender,
        blocks: Vec<Number>,
        // Makes the type `!Send` and `!Sync` whatever its fields are.
        _main: MainThreadMarker,
        // Dropped after the endpoint is disabled and released (see `Drop`).
        _receiver: Receiver,
    }

    impl core::fmt::Debug for VirtualEndpoint {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("VirtualEndpoint")
                .field("source", &self.sender.source)
                .field("blocks", &self.blocks)
                .finish_non_exhaustive()
        }
    }

    /// What may leave the main thread of an [`VirtualEndpoint`]: a send on its source and
    /// its callback's counters.
    ///
    /// ```
    /// fn crosses_threads<T: Clone + Send + Sync>() {}
    /// crosses_threads::<tutti_core_midi::UmpSender>();
    /// ```
    ///
    /// `Clone`, `Send` and `Sync` without an `unsafe impl`: the source is an opaque
    /// `u32` handle into CoreMIDI, whose objects are internally synchronised, and the
    /// rest is a lock and atomics. A send holds a read lock on whether the endpoint is
    /// live for the whole call, and dropping the endpoint takes the write lock before
    /// it disposes anything, so no send is in flight when the endpoint goes and none
    /// that follows reaches CoreMIDI: it is [`Error::EndpointGone`]. A send blocks for
    /// that drop only while it runs, and a sender is not used on the audio thread.
    #[derive(Clone, Debug)]
    pub struct UmpSender {
        source: MIDIEndpointRef,
        protocol: MIDIProtocolID,
        live: Arc<RwLock<bool>>,
        counts: Counts,
    }

    impl UmpSender {
        /// Publishes one UMP message to the endpoint's subscribers, delivered now, in
        /// the protocol the endpoint was created with.
        ///
        /// # Errors
        ///
        /// [`Error::EndpointGone`] once the endpoint is dropped, and [`Error::Os`]
        /// when `MIDIReceivedEventList` returns a non-zero status.
        pub fn send(&self, ump: &Ump) -> Result<(), Error> {
            let live = self.live.read();
            if !*live {
                return Err(Error::EndpointGone);
            }
            publish(self.source, self.protocol, ump)
        }

        /// How many packets ended inside a message, whose tail was dropped.
        #[must_use]
        pub fn truncated(&self) -> u64 {
            self.counts.truncated()
        }

        /// Whether the callback panicked. The panic was contained, and the callback
        /// is not called again.
        #[must_use]
        pub fn panicked(&self) -> bool {
            self.counts.panicked()
        }
    }

    /// What a creation owns of CoreMIDI: the endpoint and the blocks it registers.
    /// Both are Objective-C objects, so both are released inside the guarded disposal.
    struct Held {
        endpoint: Retained<MIDIUMPMutableEndpoint>,
        function_blocks: Retained<NSArray<MIDIUMPMutableFunctionBlock>>,
    }

    impl VirtualEndpoint {
        /// Creates the endpoint `name` on `client`, carrying `protocol`, identified as
        /// `device` (the Device Identity, M2-104 §7.1.3) with Product Instance Id
        /// `instance` (§7.1.5, `None` for none), registers `blocks` as its static
        /// Function Blocks and enables it. `on_ump` gets each message sent to it, on
        /// CoreMIDI's delivery thread. `main` proves the caller is on the main thread.
        ///
        /// Each CoreMIDI call is made once: a refusal is returned as it came, with the
        /// endpoint taken down, so no endpoint is left published. CoreMIDI has been seen
        /// to refuse the registration and the enable with `kMIDINotPermitted` while
        /// other processes create endpoints and to accept the same call a few
        /// milliseconds later; this call does not try again.
        ///
        /// `client` proves the process has a CoreMIDI client, so it has connected to the
        /// MIDI server. The endpoint API takes no client, and with no connection and the
        /// server gone, CoreMIDI raises an exception that the crate's exception catch
        /// cannot catch: the process aborts. The proof does not cover a server that dies
        /// after the client was made.
        ///
        /// CoreMIDI numbers the blocks itself, in registration order. `blocks` are
        /// given in number order with their numbers running from 0 without a gap, and
        /// [`blocks`](Self::blocks) reads back the numbers CoreMIDI gave them: those are
        /// the numbers other apps read.
        ///
        /// On macOS 15.8.2 the registration has been seen to report failure without an
        /// error after registering the blocks; that is accepted when the endpoint holds
        /// as many blocks as were registered.
        ///
        /// # Errors
        ///
        /// [`Error::Block`] for a block CoreMIDI cannot carry (checked before the class
        /// lookup, so it is the same on every macOS), [`Error::UmpEndpointUnsupported`]
        /// before macOS 15, [`Error::Exception`] when CoreMIDI raises an Objective-C
        /// exception, [`Error::Objc`] when it refuses a call (the registration and the
        /// enable, with the `NSError` code `kMIDINotPermitted`, -10844, in the refusal
        /// CoreMIDI gives while other processes create endpoints), [`Error::NoObject`]
        /// when it refuses to make the endpoint or the registration reports failure without an error,
        /// [`Error::BlockNumber`] for a number the spec cannot hold, and
        /// [`Error::BlockReadBack`] when CoreMIDI lists blocks other than the
        /// registered ones.
        #[allow(
            clippy::too_many_arguments,
            reason = "every one is a field of the endpoint's creation"
        )]
        pub fn new<F>(
            main: MainThreadMarker,
            _client: Client,
            name: &str,
            protocol: Protocol,
            device: &IdentityReply,
            instance: Option<&ProductInstanceId>,
            blocks: &[(Info, Option<&str>)],
            on_ump: F,
        ) -> Result<Self, Error>
        where
            F: FnMut(Option<Duration>, Ump) + Send + 'static,
        {
            let protocol = protocol_id(protocol);
            let blocks = platform_blocks(blocks)?;
            // `ClassType::class` panics on a missing class; the lookup by name is the
            // availability check.
            if AnyClass::get(c"MIDIUMPMutableEndpoint").is_none()
                || AnyClass::get(c"MIDIUMPMutableFunctionBlock").is_none()
            {
                return Err(Error::UmpEndpointUnsupported);
            }
            // Declared before `held`, so it drops after the endpoint is taken down: the
            // endpoint's callback reads it.
            let receiver = Receiver::ump(on_ump);
            // Nothing autoreleased escapes the pool: the endpoint and the array are
            // owned (+1).
            let (endpoint, function_blocks) = autoreleasepool(|_| {
                catch(|| allocate(name, protocol, device, instance, &blocks, &receiver))
            })
            .and_then(|inner| inner)?;
            // Taken down on an error return, since the endpoint may be enabled by then.
            let mut held = TakeDown::new(
                Held {
                    endpoint,
                    function_blocks,
                },
                take_down,
            );
            let (source, numbers) = held
                .get()
                .map_or(Err(Error::EndpointGone), |live| bring_up(live, &blocks))?;
            let Some(held) = held.release() else {
                return Err(Error::EndpointGone);
            };
            // The blocks were registered and are no longer needed: released with the
            // exceptions caught, as the endpoint's own release is.
            let function_blocks = held.function_blocks;
            let _ = autoreleasepool(|_| catch(|| drop(function_blocks)));
            Ok(Self {
                endpoint: Some(held.endpoint),
                sender: UmpSender {
                    source,
                    protocol,
                    live: Arc::new(RwLock::new(true)),
                    counts: receiver.counts(),
                },
                blocks: numbers,
                _main: main,
                _receiver: receiver,
            })
        }

        /// A handle that sends on the endpoint's source from any thread.
        pub fn sender(&self) -> UmpSender {
            self.sender.clone()
        }

        /// The numbers CoreMIDI gave the blocks, indexed by the number each was given:
        /// `blocks()[n]` is the number other apps read for the block created as number
        /// `n` (the given numbers run 0, 1, 2 without a gap).
        #[must_use]
        pub fn blocks(&self) -> &[Number] {
            &self.blocks
        }
    }

    /// The endpoint, allocated and initialised and not yet registered, with its blocks
    /// as the array to register.
    fn allocate(
        name: &str,
        protocol: MIDIProtocolID,
        device: &IdentityReply,
        instance: Option<&ProductInstanceId>,
        blocks: &[PlatformBlock],
        receiver: &Receiver,
    ) -> Result<
        (
            Retained<MIDIUMPMutableEndpoint>,
            Retained<NSArray<MIDIUMPMutableFunctionBlock>>,
        ),
        Error,
    > {
        let function_blocks = blocks
            .iter()
            .map(function_block)
            .collect::<Result<Vec<_>, _>>()?;
        let function_blocks = NSArray::from_retained_slice(&function_blocks);
        // SAFETY: every initialiser is sent to a freshly allocated object with valid
        // arguments, the strings and `info` live across their calls, and the callback
        // block is the receiver's, which CoreMIDI copies before `init` returns. The
        // block outlives the endpoint: the receiver outlives it (`VirtualEndpoint::new`
        // and `VirtualEndpoint` take the endpoint down first), and `Receiver::new` also
        // leaks one reference to the block.
        let endpoint = unsafe {
        let info = MIDI2DeviceInfo::initWithManufacturerID_family_modelNumber_revisionLevel(
            MIDI2DeviceInfo::alloc(),
            MIDI2DeviceManufacturer {
                sysExIDByte: device.manufacturer.to_bytes().map(U7::get),
            },
            uinteger14(device.family_code),
            uinteger14(device.family_member_code),
            MIDI2DeviceRevisionLevel {
                revisionLevel: device.software_revision_level.get().map(U7::get),
            },
        );
        MIDIUMPMutableEndpoint::initWithName_deviceInfo_productInstanceID_MIDIProtocol_destinationCallback(
            MIDIUMPMutableEndpoint::alloc(),
            &NSString::from_str(name),
            &info,
            &NSString::from_str(instance.map_or("", ProductInstanceId::as_str)),
            Protocol_(protocol),
            receiver.block().cast::<DynBlock<_>>(),
        )
    }
    .ok_or(Error::NoObject(Operation::MIDIUMPMutableEndpointInit))?;
        Ok((endpoint, function_blocks))
    }

    /// Registers the blocks, enables the endpoint and reads the blocks back, each once,
    /// in a pool and a [`catch`]: the source and the numbers CoreMIDI gave the blocks.
    fn bring_up(
        live: &Held,
        blocks: &[PlatformBlock],
    ) -> Result<(MIDIEndpointRef, Vec<Number>), Error> {
        // Nothing autoreleased escapes the pool: what leaves is a `u32` and bytes.
        autoreleasepool(|_| {
            catch(|| {
                register(&live.endpoint, &live.function_blocks, blocks.len())?;
                enable(&live.endpoint)?;
                read_back(&live.endpoint, blocks)
            })
        })
        .and_then(|inner| inner)
    }

    /// The source of the enabled `endpoint` and the numbers CoreMIDI gave its blocks,
    /// in the order of `blocks`. Called inside [`catch`].
    fn read_back(
        endpoint: &MIDIUMPMutableEndpoint,
        blocks: &[PlatformBlock],
    ) -> Result<(MIDIEndpointRef, Vec<Number>), Error> {
        // SAFETY: plain getters on the live endpoint and its blocks.
        let (source, listed) = unsafe {
            (
                endpoint.MIDISource(),
                endpoint
                    .functionBlocks()
                    .iter()
                    .map(|block| (block.name().to_string(), block.functionBlockID()))
                    .collect::<Vec<_>>(),
            )
        };
        let numbers = numbers_in_registered_order(blocks, &listed).ok_or(Error::BlockReadBack {
            registered: blocks.len(),
            listed: listed.len(),
        })?;
        let numbers = numbers
            .into_iter()
            .map(|number| Number::new(number).ok_or(Error::BlockNumber(number)))
            .collect::<Result<Vec<_>, _>>()?;
        Ok((source, numbers))
    }

    /// The failure of `registerFunctionBlocks:markAsStatic:error:` for an `NSError`
    /// with these fields: `Unreported` for the one objc2 makes when the method returns
    /// `NO` and leaves its error out, a refusal otherwise, which keeps its error.
    fn classify(
        operation: Operation,
        code: isize,
        domain: String,
        description: String,
    ) -> RegisterFailure<Error> {
        if is_missing_error(code, &domain) {
            RegisterFailure::Unreported
        } else {
            RegisterFailure::Refused(Error::from_ns_error(operation, code, domain, description))
        }
    }

    /// Whether the error is the one objc2 makes when a method returns `NO` and leaves
    /// its error out. objc2 exposes no other signal for it: the object is a plain
    /// `NSError` with code 0 and the domain `__objc2.missingError`, so this is the one
    /// place that names the domain. The match is pinned to objc2's
    /// `__macro_helpers/null_error.rs` (0.6.x) and is re-checked when objc2 is bumped;
    /// if it stops matching, a register without an error fails closed as
    /// `Objc { code: 0 }`.
    fn is_missing_error(code: isize, domain: &str) -> bool {
        code == 0 && domain == "__objc2.missingError"
    }

    /// Registers `function_blocks` (`count` of them) as static. A `NO`
    /// without an `NSError` is accepted when the endpoint holds `count` blocks, and is
    /// [`Error::NoObject`] otherwise. A refusal keeps its `NSError`. Called inside [`catch`].
    fn register(
        endpoint: &MIDIUMPMutableEndpoint,
        function_blocks: &NSArray<MIDIUMPMutableFunctionBlock>,
        count: usize,
    ) -> Result<(), Error> {
        let operation = Operation::MIDIUMPMutableEndpointRegisterFunctionBlocks;
        // SAFETY: plain messages to the live endpoint with an array of live blocks.
        let result =
            unsafe { endpoint.registerFunctionBlocks_markAsStatic_error(function_blocks, true) }
                .map_err(|e| {
                    classify(
                        operation,
                        e.code(),
                        e.domain().to_string(),
                        e.localizedDescription().to_string(),
                    )
                });
        settle_register(
            result,
            count,
            // SAFETY: a plain getter on the live endpoint.
            || unsafe { endpoint.mutableFunctionBlocks() }.count(),
            Error::NoObject(operation),
        )
    }

    /// Enables `endpoint`. A refusal keeps its `NSError` domain and description in the
    /// [`Error`]. Called inside [`catch`].
    fn enable(endpoint: &MIDIUMPMutableEndpoint) -> Result<(), Error> {
        // SAFETY: a plain message to the live endpoint.
        unsafe { endpoint.setEnabled_error(true) }
            .map_err(|e| objc(Operation::MIDIUMPMutableEndpointSetEnabled, &e))
    }

    /// The Objective-C Function Block for `block`.
    fn function_block(
        block: &PlatformBlock,
    ) -> Result<Retained<MIDIUMPMutableFunctionBlock>, Error> {
        // SAFETY: the initialiser is sent to a freshly allocated object with valid
        // arguments, and the name outlives the call.
        unsafe {
        MIDIUMPMutableFunctionBlock::initWithName_direction_firstGroup_totalGroupsSpanned_maxSysEx8Streams_MIDI1Info_UIHint_isEnabled(
            MIDIUMPMutableFunctionBlock::alloc(),
            &NSString::from_str(&block.name),
            MIDIUMPFunctionBlockDirection(block.direction),
            block.first_group,
            block.groups_spanned,
            block.max_sysex8_streams,
            MIDIUMPFunctionBlockMIDI1Info(block.midi1),
            MIDIUMPFunctionBlockUIHint(block.ui_hint),
            block.enabled,
        )
    }
    .ok_or(Error::NoObject(Operation::MIDIUMPMutableFunctionBlockInit))
    }

    /// `operation` failed with `error`. Called inside [`catch`].
    fn objc(operation: Operation, error: &NSError) -> Error {
        Error::from_ns_error(
            operation,
            error.code(),
            error.domain().to_string(),
            error.localizedDescription().to_string(),
        )
    }

    /// Takes a creation down: disables the endpoint and releases it and the blocks it
    /// registered, each release inside its own [`catch`] and pool.
    fn take_down(held: Held) {
        let Held {
            endpoint,
            function_blocks,
        } = held;
        disable_and_release(endpoint);
        let _ = autoreleasepool(|_| catch(|| drop(function_blocks)));
    }

    /// Disables `endpoint` and releases it, each in its own [`catch`] (releasing runs the
    /// object's dealloc), so a disable that raises still releases. A refusal or an
    /// exception has nowhere to go: the object is released either way, which removes
    /// the endpoint.
    fn disable_and_release(endpoint: Retained<MIDIUMPMutableEndpoint>) {
        let _ = autoreleasepool(|_| {
            catch(|| {
                // SAFETY: a plain message to the live endpoint, which this owns.
                unsafe { endpoint.setEnabled_error(false) }.ok();
            })
        });
        let _ = autoreleasepool(|_| catch(|| drop(endpoint)));
    }

    impl Drop for VirtualEndpoint {
        fn drop(&mut self) {
            // Waits for a send in flight, then sends are refused by name: nothing
            // reaches CoreMIDI once this releases the lock.
            *self.sender.live.write() = false;
            if let Some(endpoint) = self.endpoint.take() {
                disable_and_release(endpoint);
            }
            // `receiver` drops after this body, with its callback emptied.
        }
    }

    #[cfg(test)]
    mod ump_endpoint_tests {
        use super::*;
        use crate::virtual_endpoint::{
            DIRECTION_BIDIRECTIONAL, DIRECTION_INPUT, DIRECTION_OUTPUT, MIDI1_NOT_A_PORT,
            MIDI1_RESTRICTED, MIDI1_UNRESTRICTED, UI_HINT_BOTH, UI_HINT_RECEIVER, UI_HINT_SENDER,
            UI_HINT_UNKNOWN,
        };

        /// The numbers the spec's fields map to are the values of CoreMIDI's own
        /// enums, so a block created from them is the block the spec describes.
        #[test]
        fn the_mapped_numbers_are_the_platform_enum_values() {
            assert_eq!(MIDIUMPFunctionBlockDirection::Input.0, DIRECTION_INPUT);
            assert_eq!(MIDIUMPFunctionBlockDirection::Output.0, DIRECTION_OUTPUT);
            assert_eq!(
                MIDIUMPFunctionBlockDirection::Bidirectional.0,
                DIRECTION_BIDIRECTIONAL
            );
            assert_eq!(MIDIUMPFunctionBlockMIDI1Info::NotMIDI1.0, MIDI1_NOT_A_PORT);
            assert_eq!(
                MIDIUMPFunctionBlockMIDI1Info::UnrestrictedBandwidth.0,
                MIDI1_UNRESTRICTED
            );
            assert_eq!(
                MIDIUMPFunctionBlockMIDI1Info::RestrictedBandwidth.0,
                MIDI1_RESTRICTED
            );
            assert_eq!(MIDIUMPFunctionBlockUIHint::Unknown.0, UI_HINT_UNKNOWN);
            assert_eq!(MIDIUMPFunctionBlockUIHint::Receiver.0, UI_HINT_RECEIVER);
            assert_eq!(MIDIUMPFunctionBlockUIHint::Sender.0, UI_HINT_SENDER);
            assert_eq!(MIDIUMPFunctionBlockUIHint::SenderReceiver.0, UI_HINT_BOTH);
        }

        const OP: Operation = Operation::MIDIUMPMutableEndpointRegisterFunctionBlocks;

        fn classified(code: isize, domain: &str) -> RegisterFailure<Error> {
            classify(OP, code, domain.into(), "d".into())
        }

        #[test]
        fn objc2s_missing_error_is_an_unreported_failure() {
            assert_eq!(
                classified(0, "__objc2.missingError"),
                RegisterFailure::Unreported
            );
        }

        #[test]
        fn a_real_ns_error_is_refused_even_with_the_missing_error_domain_or_code() {
            assert!(matches!(
                classified(-10844, "NSOSStatusErrorDomain"),
                RegisterFailure::Refused(Error::Objc { code: -10844, .. })
            ));
            assert!(matches!(
                classified(-10843, "NSOSStatusErrorDomain"),
                RegisterFailure::Refused(Error::Objc { code: -10843, .. })
            ));
            assert!(matches!(
                classified(0, "NSOSStatusErrorDomain"),
                RegisterFailure::Refused(Error::Objc { code: 0, .. })
            ));
            assert!(matches!(
                classified(-10843, "__objc2.missingError"),
                RegisterFailure::Refused(_)
            ));
        }
    }
}

#[cfg(target_os = "macos")]
pub use coremidi::*;
