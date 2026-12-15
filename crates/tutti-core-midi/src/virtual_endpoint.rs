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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
#[non_exhaustive]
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

/// `MIDIUMPFunctionBlockDirection` of the spec's direction.
pub(crate) fn direction_number(direction: Direction) -> i32 {
    match direction {
        Direction::Input => DIRECTION_INPUT,
        Direction::Output => DIRECTION_OUTPUT,
        Direction::Bidirectional => DIRECTION_BIDIRECTIONAL,
    }
}

/// `MIDIUMPFunctionBlockMIDI1Info` of the spec's MIDI 1.0 port field (`None`: not a
/// MIDI 1.0 port).
pub(crate) fn midi1_number(midi1: Option<Midi1Bandwidth>) -> i32 {
    match midi1 {
        None => MIDI1_NOT_A_PORT,
        Some(Midi1Bandwidth::Unrestricted) => MIDI1_UNRESTRICTED,
        Some(Midi1Bandwidth::Restricted) => MIDI1_RESTRICTED,
    }
}

/// `MIDIUMPFunctionBlockUIHint` of the spec's UI hint.
pub(crate) fn ui_hint_number(hint: UserInterfaceHint) -> i32 {
    match hint {
        UserInterfaceHint::Unknown => UI_HINT_UNKNOWN,
        UserInterfaceHint::Receiver => UI_HINT_RECEIVER,
        UserInterfaceHint::Sender => UI_HINT_SENDER,
        UserInterfaceHint::Both => UI_HINT_BOTH,
    }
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
        MaybeReserved::Value(direction) => direction_number(direction),
        MaybeReserved::Reserved(_) => return Err(BlockRefusal::Reserved(BlockField::Direction)),
    };
    let midi1 = match info.midi1 {
        None => midi1_number(None),
        Some(MaybeReserved::Value(bandwidth)) => midi1_number(Some(bandwidth)),
        Some(MaybeReserved::Reserved(_)) => return Err(BlockRefusal::Reserved(BlockField::Midi1)),
    };
    let ui_hint = ui_hint_number(info.user_interface_hint);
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
}

/// How `registerFunctionBlocks:markAsStatic:error:` failed.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum RegisterFailure<E> {
    /// CoreMIDI returned an `NSError`.
    Refused(E),
    /// It returned `NO` with no `NSError`.
    NoNsError,
}

/// The result of a registration that reported a failure.
///
/// A refusal is its error. A `NO` without an `NSError` is accepted when the endpoint
/// lists `count` blocks (`registered_count` reads that), and is `no_error` otherwise: a
/// count that differs means the blocks were not registered.
pub(crate) fn registration_result<E>(
    result: Result<(), RegisterFailure<E>>,
    count: usize,
    registered_count: impl FnOnce() -> usize,
    no_error: E,
) -> Result<(), E> {
    match result {
        Ok(()) => Ok(()),
        Err(RegisterFailure::Refused(error)) => Err(error),
        Err(RegisterFailure::NoNsError) if registered_count() == count => Ok(()),
        Err(RegisterFailure::NoNsError) => Err(no_error),
    }
}

/// An object that is disposed when dropped, unless it was taken out first.
///
/// An endpoint that is enabled must be disabled before it is released, so an
/// endpoint that is dropped is disposed.
pub(crate) struct DisposeOnDrop<T> {
    object: Option<T>,
    dispose: fn(T),
}

impl<T> DisposeOnDrop<T> {
    /// Holds `object`; `dispose` disposes it.
    pub(crate) fn new(object: T, dispose: fn(T)) -> Self {
        Self {
            object: Some(object),
            dispose,
        }
    }

    /// The object, until it is disposed or taken out.
    pub(crate) fn as_ref(&self) -> Option<&T> {
        self.object.as_ref()
    }

    /// Disposes the object now.
    pub(crate) fn dispose(&mut self) {
        if let Some(object) = self.object.take() {
            (self.dispose)(object);
        }
    }

    /// The object, no longer disposed on drop.
    #[cfg(test)]
    pub(crate) fn take(&mut self) -> Option<T> {
        self.object.take()
    }
}

impl<T> Drop for DisposeOnDrop<T> {
    fn drop(&mut self) {
        self.dispose();
    }
}

#[cfg(test)]
mod endpoint_create_tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn a_registration_with_no_ns_error_is_accepted_only_when_the_registered_count_matches() {
        let no_error = || Err(RegisterFailure::<&str>::NoNsError);
        assert_eq!(registration_result(no_error(), 2, || 2, "none"), Ok(()));
        assert_eq!(
            registration_result(no_error(), 2, || 1, "none"),
            Err("none")
        );
        assert_eq!(
            registration_result(no_error(), 2, || 3, "none"),
            Err("none")
        );
        assert_eq!(
            registration_result(Err(RegisterFailure::Refused("no")), 2, || 2, "none"),
            Err("no"),
            "a refusal is never accepted"
        );
    }

    #[test]
    fn an_object_still_held_is_disposed_on_drop_and_a_taken_out_one_is_not() {
        thread_local!(static DOWN: Cell<u32> = const { Cell::new(0) });
        fn down(_: u8) {
            DOWN.with(|d| d.set(d.get() + 1));
        }
        drop(DisposeOnDrop::new(1, down));
        assert_eq!(DOWN.with(Cell::get), 1);
        let mut finished = DisposeOnDrop::new(2, down);
        assert_eq!(finished.take(), Some(2));
        drop(finished);
        assert_eq!(DOWN.with(Cell::get), 1);
        let mut failed = DisposeOnDrop::new(3, down);
        failed.dispose();
        drop(failed);
        assert_eq!(
            DOWN.with(Cell::get),
            2,
            "a disposed object is disposed once"
        );
    }
}

#[cfg(target_os = "macos")]
mod coremidi {
    use super::*;
    use crate::client::Client;
    use crate::clock::HostTime;
    use crate::endpoint_info::FunctionBlockInfo;
    use crate::error::{Error, Operation, catch};
    use crate::input::{Counts, Message, Receiver};
    use crate::output::{EventList, capacity};
    use crate::ports::{Destination, Endpoint, Source};
    use block2::DynBlock;
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use coremidi_sys::{
        MIDIDestinationCreateWithProtocol, MIDIEndpointDispose, MIDIEndpointRef, MIDIProtocolID,
        MIDIReceivedEventList, MIDISourceCreateWithProtocol, kMIDIProtocol_1_0, kMIDIProtocol_2_0,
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
    use tutti_midi1::U7;
    use tutti_midi1::device_inquiry::IdentityReply;
    use tutti_rt_lock::RwLock;
    use tutti_rt_main_thread::MainThreadMarker;
    use tutti_ump::function_block::{Info, Number};
    use tutti_ump::stream::{ProductInstanceId, Protocol};
    use tutti_ump::{Group, Ump};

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

    /// A CoreMIDI virtual source (`MIDISourceCreateWithProtocol`) that speaks the UMP protocol it was created with.
    ///
    /// It carries UMP words end to end, so JR Timestamps and other MIDI-2-only
    /// messages survive to the wire. Owns its endpoint, which is disposed on drop.
    ///
    /// Whether and when the source is listed ([`sources`](crate::sources)) is Core MIDI's:
    /// the binding disposes the endpoint (`MIDIEndpointDispose`) on drop, and a lookup by
    /// its id ([`find_source`](crate::find_source)) then fails with `kMIDIObjectNotFound`
    /// (-10842) on macOS 26.6.
    ///
    /// `Send` and `Sync` without an `unsafe impl`: the endpoint is an opaque `u32`
    /// handle into CoreMIDI, whose objects are internally synchronised.
    #[derive(Debug)]
    #[must_use = "dropping it removes the virtual source"]
    pub struct VirtualSource {
        source: Endpoint<Source>,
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
            let Some(endpoint) = Endpoint::of(source) else {
                // SAFETY: `source` was created above and is disposed once, here.
                unsafe { MIDIEndpointDispose(source) };
                return Err(Error::NoObject(Operation::MIDISourceCreateWithProtocol));
            };
            Ok(Self {
                source: endpoint,
                protocol,
            })
        }

        /// The endpoint `MIDISourceCreateWithProtocol` made, as the [`Endpoint`] a
        /// listing or a find gives: its [`id`](Endpoint::id) is the key of
        /// [`find_source`](crate::find_source). It stays valid until this source is
        /// dropped; afterwards a read of it returns `None` and a find of its id fails.
        #[must_use]
        pub fn endpoint(&self) -> Endpoint<Source> {
            self.source
        }

        /// Publishes one UMP message to the endpoint's subscribers, stamped `at`.
        ///
        /// A virtual source puts the time on what it publishes: a timestamp of 0 is
        /// not "now" for `MIDIReceivedEventList`, and subscribers read it as the time
        /// 0 (`MIDIServices.h`: "the driver or virtual source is responsible for
        /// putting proper timestamps in the packets"). For "now" pass
        /// [`HostTime::now`].
        ///
        /// The message's words are its type's length (`Ump::words`: a JR Timestamp
        /// is 1 word, a note 1 to 2, SysEx8 4). CoreMIDI copies them, so no lifetime
        /// escapes this call.
        ///
        /// # Errors
        ///
        /// [`Error::Os`] when `MIDIReceivedEventList` returns a non-zero status. A
        /// message is at most 4 words, so it always fits an event list.
        pub fn send_at(&self, at: HostTime, ump: &Ump) -> Result<(), Error> {
            publish(self.source.reference(), self.protocol, at, ump)
        }
    }

    /// Publishes one UMP message on the source `endpoint` in `protocol`, stamped `at`.
    ///
    /// `endpoint` is a live source: the caller keeps it alive across the call, and
    /// disposes it only when no call is running. The list CoreMIDI reads is built here and copied by the call.
    pub(crate) fn publish(
        endpoint: MIDIEndpointRef,
        protocol: MIDIProtocolID,
        at: HostTime,
        ump: &Ump,
    ) -> Result<(), Error> {
        // A single message is at most 4 words, one packet.
        let mut buffer = [0u32; capacity(1, 4)];
        let list = EventList::new(&mut buffer, protocol, [(at.get(), ump.words())])?;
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
            unsafe { MIDIEndpointDispose(self.source.reference()) };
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
            assert_eq!(
                source.send_at(HostTime::now(), &Ump::masked([0x0020_1234, 0, 0, 0])),
                Ok(())
            );
            assert_eq!(
                source.send_at(
                    HostTime::now(),
                    &Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0])
                ),
                Ok(())
            );
            assert_eq!(
                source.send_at(HostTime::now(), &Ump::masked([0x5001_0000, 1, 2, 3])),
                Ok(())
            );
        }
    }

    /// A CoreMIDI virtual destination that receives UMP in the protocol given to
    /// [`new`](Self::new): other apps see a UMP-capable destination, and every UMP message sent to it is
    /// handed to the callback given at creation, on CoreMIDI's delivery thread, with
    /// its time. A packet carries several messages back to back, each one's length
    /// in its message type; the callback gets one call per message, in order, with
    /// its packet's time. The time is the packet's own timestamp as a [`HostTime`],
    /// the Mach host clock's reading ([`HostTime::now`] reads the same clock;
    /// [`Timebase`](crate::Timebase) converts it to a duration). A packet that ends inside a message drops that tail and counts it
    /// ([`truncated_packets`](Self::truncated_packets)). Owns its endpoint, which is disposed on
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
    ///
    /// Whether and when the destination is listed ([`destinations`](crate::destinations))
    /// is Core MIDI's: the binding disposes the endpoint on drop, and a lookup by its id
    /// ([`find_destination`](crate::find_destination)) then fails with
    /// `kMIDIObjectNotFound` (-10842) on macOS 26.6.
    #[must_use = "dropping it removes the virtual destination"]
    pub struct VirtualDestination {
        endpoint: Endpoint<Destination>,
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
            F: FnMut(Message) + Send + 'static,
        {
            let protocol = protocol_id(protocol);
            let client = client.get();
            let mut receiver = Receiver::ump(on_ump);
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
            receiver.handed_over();
            let Some(listed) = Endpoint::of(endpoint) else {
                // SAFETY: `endpoint` was created above and is disposed once, here; the
                // receiver, dropped on return, then empties the callback as `Drop` does.
                unsafe { MIDIEndpointDispose(endpoint) };
                return Err(Error::NoObject(
                    Operation::MIDIDestinationCreateWithProtocol,
                ));
            };
            Ok(Self {
                endpoint: listed,
                receiver,
            })
        }

        /// The endpoint `MIDIDestinationCreateWithProtocol` made, as the [`Endpoint`] a
        /// listing or a find gives: its [`id`](Endpoint::id) is the key of
        /// [`find_destination`](crate::find_destination), and an
        /// [`Output`](crate::Output) sends to it. It stays valid until this destination
        /// is dropped; afterwards a send to it fails or is ignored and a find of its id
        /// fails.
        #[must_use]
        pub fn endpoint(&self) -> Endpoint<Destination> {
            self.endpoint
        }

        /// How many packets ended inside a message, whose tail was dropped.
        #[must_use]
        pub fn truncated_packets(&self) -> u64 {
            self.receiver.truncated_packets()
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
                MIDIEndpointDispose(self.endpoint.reference());
            }
        }
    }

    /// A 14-bit value as the two 7-bit bytes the wire holds it in, LSB first (M2-104
    /// §7.1.3): `MIDIUInteger14`.
    fn uinteger14(bytes: [U7; 2]) -> u16 {
        u16::from(bytes[0].get()) | (u16::from(bytes[1].get()) << 7)
    }

    /// A CoreMIDI virtual UMP Endpoint (`MIDIUMPMutableEndpoint`).
    ///
    /// The type is the OS's object and its steps are the OS's, each one CoreMIDI call
    /// made once, returning that call's error:
    ///
    /// 1. [`create`](VirtualEndpointBuilder::create) makes the endpoint, disabled
    ///    (`initWithName:deviceInfo:productInstanceID:MIDIProtocol:destinationCallback:`);
    /// 2. [`register_function_blocks`](Self::register_function_blocks) registers its
    ///    Function Blocks (`registerFunctionBlocks:markAsStatic:error:`), which
    ///    CoreMIDI accepts only while the endpoint is disabled;
    /// 3. [`set_enabled`](Self::set_enabled) publishes it to other apps
    ///    (`setEnabled:error:`); [`set_name`](Self::set_name) renames it.
    ///
    /// A caller that wants all three composes them, and retries a refusal with
    /// `kMIDINotPermitted` (-10844), which CoreMIDI has been seen to give while
    /// other processes create endpoints and to accept a few milliseconds later; no
    /// step here tries again.
    ///
    /// Once enabled, other apps see one UMP Endpoint with its blocks, a source they
    /// read from and a destination they write to. Its [`sender`](Self::sender)
    /// publishes on the source, and `on_ump` receives what is written to the
    /// destination, as [`VirtualDestination`](crate::VirtualDestination)'s callback does (the
    /// same receive block and drop order). Dropping it disables the
    /// endpoint and then releases it. When the endpoint leaves Core MIDI's UMP listing
    /// ([`endpoints`](crate::endpoints)) is the OS's; the binding promises only that a later
    /// call on its handles ([`UmpSender`], [`FunctionBlock`]) returns
    /// [`Error::EndpointGone`].
    ///
    /// Every call is a main-thread call, as Apple documents the class: the type holds
    /// the [`MainThreadMarker`] given to [`builder`](Self::builder) and stays on that thread:
    ///
    /// ```compile_fail,E0277
    /// fn send<T: Send>() {}
    /// send::<tutti_core_midi::VirtualEndpoint>();
    /// ```
    #[must_use = "dropping it removes the endpoint"]
    pub struct VirtualEndpoint {
        // Disabled and released when dropped (see `Drop`), after the body below.
        endpoint: DisposeOnDrop<Retained<MIDIUMPMutableEndpoint>>,
        protocol: MIDIProtocolID,
        live: Arc<RwLock<bool>>,
        counts: Counts,
        // Makes the type `!Send` and `!Sync` whatever its fields are.
        _main: MainThreadMarker,
        // Dropped after the endpoint is disabled and released (see `Drop`).
        _receiver: Receiver,
    }

    impl core::fmt::Debug for VirtualEndpoint {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("VirtualEndpoint").finish_non_exhaustive()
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
        /// Publishes one UMP message to the endpoint's subscribers, stamped `at`, in
        /// the protocol the endpoint was created with. As for
        /// [`VirtualSource::send_at`](crate::VirtualSource::send_at), a stamp of 0 is not
        /// "now": pass [`HostTime::now`].
        ///
        /// # Errors
        ///
        /// [`Error::EndpointGone`] once the endpoint is dropped, and [`Error::Os`]
        /// when `MIDIReceivedEventList` returns a non-zero status.
        pub fn send_at(&self, at: HostTime, ump: &Ump) -> Result<(), Error> {
            let live = self.live.read();
            if !*live {
                return Err(Error::EndpointGone);
            }
            publish(self.source, self.protocol, at, ump)
        }

        /// How many packets ended inside a message, whose tail was dropped.
        #[must_use]
        pub fn truncated_packets(&self) -> u64 {
            self.counts.truncated_packets()
        }

        /// Whether the callback panicked. The panic was contained, and the callback
        /// is not called again.
        #[must_use]
        pub fn panicked(&self) -> bool {
            self.counts.panicked()
        }
    }

    /// Runs one CoreMIDI call in a pool and a [`catch`]: nothing autoreleased escapes
    /// the pool, and an Objective-C exception is [`Error::Exception`].
    fn catch_in_pool<T>(f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        autoreleasepool(|_| catch(f)).and_then(|inner| inner)
    }

    /// The options of a [`VirtualEndpoint`], made by [`VirtualEndpoint::builder`]: its
    /// protocol (MIDI 2.0 unless [`protocol`](Self::protocol) says otherwise) and its
    /// Product Instance Id (none unless [`instance`](Self::instance) gives one).
    #[derive(Debug)]
    #[must_use = "a builder does nothing until it is created"]
    pub struct VirtualEndpointBuilder<'a> {
        main: MainThreadMarker,
        _client: Client,
        name: &'a str,
        protocol: Protocol,
        device: &'a IdentityReply,
        instance: Option<&'a ProductInstanceId>,
    }

    impl<'a> VirtualEndpointBuilder<'a> {
        /// The protocol the endpoint carries.
        pub fn protocol(mut self, protocol: Protocol) -> Self {
            self.protocol = protocol;
            self
        }

        /// The endpoint's Product Instance Id (M2-104 §7.1.5).
        pub fn instance(mut self, instance: &'a ProductInstanceId) -> Self {
            self.instance = Some(instance);
            self
        }

        /// Creates the endpoint. It starts disabled and has no Function Blocks. `on_ump`
        /// gets each message sent to it, on CoreMIDI's delivery thread.
        ///
        /// # Errors
        ///
        /// [`Error::UmpEndpointUnsupported`] before macOS 15, [`Error::Exception`] when
        /// CoreMIDI raises an Objective-C exception, and [`Error::NoObject`] when it
        /// refuses to make the endpoint.
        pub fn create<F>(self, on_ump: F) -> Result<VirtualEndpoint, Error>
        where
            F: FnMut(Message) + Send + 'static,
        {
            let Self {
                main,
                name,
                protocol,
                device,
                instance,
                ..
            } = self;
            let protocol = protocol_id(protocol);
            // `ClassType::class` panics on a missing class; the lookup by name is the
            // availability check.
            if AnyClass::get(c"MIDIUMPMutableEndpoint").is_none()
                || AnyClass::get(c"MIDIUMPMutableFunctionBlock").is_none()
            {
                return Err(Error::UmpEndpointUnsupported);
            }
            // Declared before the endpoint, so it drops after the endpoint is taken
            // down: the endpoint's callback reads it.
            let mut receiver = Receiver::ump(on_ump);
            let endpoint = catch_in_pool(|| allocate(name, protocol, device, instance, &receiver))?;
            receiver.handed_over();
            Ok(VirtualEndpoint {
                endpoint: DisposeOnDrop::new(endpoint, disable_and_release),
                protocol,
                live: Arc::new(RwLock::new(true)),
                counts: receiver.counts(),
                _main: main,
                _receiver: receiver,
            })
        }
    }

    impl VirtualEndpoint {
        /// A builder for the endpoint `name` on `client`, identified as `device` (the Device
        /// Identity, M2-104 §7.1.3). `main` proves the caller is on the main thread. Its
        /// [`create`](VirtualEndpointBuilder::create) makes the endpoint
        /// (`initWithName:deviceInfo:productInstanceID:MIDIProtocol:destinationCallback:`).
        ///
        /// `client` proves the process has a CoreMIDI client, so it has connected to the
        /// MIDI server. The endpoint API takes no client, and with no connection and the
        /// server gone, CoreMIDI raises an exception that the crate's exception catch
        /// cannot catch: the process aborts. The proof does not cover a server that dies
        /// after the client was made.
        pub fn builder<'a>(
            main: MainThreadMarker,
            client: Client,
            name: &'a str,
            device: &'a IdentityReply,
        ) -> VirtualEndpointBuilder<'a> {
            VirtualEndpointBuilder {
                main,
                _client: client,
                name,
                protocol: Protocol::Midi2,
                device,
                instance: None,
            }
        }

        /// The live endpoint object.
        fn object(&self) -> Result<&Retained<MIDIUMPMutableEndpoint>, Error> {
            self.endpoint.as_ref().ok_or(Error::EndpointGone)
        }

        /// Registers `blocks` as the endpoint's Function Blocks
        /// (`registerFunctionBlocks:markAsStatic:error:`) and returns a handle to each,
        /// in the order given. With `is_static` the blocks cannot change afterwards, and
        /// the OS refuses a disabled block; without it a block's
        /// [`reconfigure`](FunctionBlock::reconfigure),
        /// [`set_enabled`](FunctionBlock::set_enabled) and
        /// [`set_name`](FunctionBlock::set_name) change it while the endpoint is up.
        /// Other apps see the endpoint's blocks as the Function Block Info the spec
        /// defines (M2-104 §7.1.8).
        ///
        /// CoreMIDI accepts the registration only while the endpoint is disabled, and
        /// numbers the blocks itself, in registration order. `blocks` are given in
        /// number order with their numbers running from 0 without a gap, and each
        /// handle's [`number`](FunctionBlock::number) is the number CoreMIDI gave the
        /// block object passed to it (the endpoint keeps those objects, as macOS 26.6
        /// was seen to): that is the number other apps read.
        ///
        /// On macOS 15.8.2 the registration has been seen to report failure without an
        /// error after registering the blocks; that is accepted when the endpoint holds
        /// as many blocks as were registered.
        ///
        /// # Errors
        ///
        /// [`Error::Block`] for a block CoreMIDI cannot carry (checked before any
        /// CoreMIDI call, so it is the same on every macOS), [`Error::Exception`] when
        /// CoreMIDI raises an Objective-C exception, [`Error::Objc`] when it refuses
        /// the registration (with the `NSError` code `kMIDINotPermitted`, -10844, in the
        /// refusal it gives while other processes create endpoints),
        /// [`Error::NoObject`] when it refuses to make a block or the registration
        /// reports failure without an error, and [`Error::BlockNumber`] for a number the
        /// spec cannot hold.
        pub fn register_function_blocks(
            &self,
            blocks: &[(Info, Option<&str>)],
            is_static: bool,
        ) -> Result<Vec<FunctionBlock>, Error> {
            let blocks = platform_blocks(blocks)?;
            let endpoint = self.object()?;
            let registered = catch_in_pool(|| {
                let function_blocks = blocks
                    .iter()
                    .map(function_block)
                    .collect::<Result<Vec<_>, _>>()?;
                let array = NSArray::from_retained_slice(&function_blocks);
                register(endpoint, &array, blocks.len(), is_static)?;
                // The endpoint keeps the objects passed, not copies, so each is its
                // own handle and reads the number CoreMIDI gave it.
                function_blocks
                    .into_iter()
                    .map(|block| {
                        // SAFETY: a plain getter on a live block.
                        let id = unsafe { block.functionBlockID() };
                        Ok((Number::new(id).ok_or(Error::BlockNumber(id))?, block))
                    })
                    .collect::<Result<Vec<_>, Error>>()
            })?;
            Ok(registered
                .into_iter()
                .map(|(number, block)| FunctionBlock {
                    block,
                    number,
                    live: Arc::clone(&self.live),
                    _main: self._main,
                })
                .collect())
        }

        /// Enables or disables the endpoint (`setEnabled:error:`): an enabled endpoint is
        /// visible to other apps (it is in the system-wide UMP endpoint cache); a
        /// disabled one is not. Function Blocks are registered while it is disabled.
        ///
        /// After `set_enabled(false)` then `set_enabled(true)` the source's unique id is
        /// the same on macOS 26.6, and a [`sender`](Self::sender) taken before keeps
        /// sending; the binding does not check either.
        ///
        /// # Errors
        ///
        /// [`Error::Exception`] when CoreMIDI raises an Objective-C exception, and
        /// [`Error::Objc`] when it refuses (`kMIDINotPermitted`, -10844, in the refusal
        /// it gives while other processes create endpoints).
        pub fn set_enabled(&self, enabled: bool) -> Result<(), Error> {
            let endpoint = self.object()?;
            catch_in_pool(|| {
                // SAFETY: a plain message to the live endpoint.
                unsafe { endpoint.setEnabled_error(enabled) }
                    .map_err(|e| objc(Operation::MIDIUMPMutableEndpointSetEnabled, &e))
            })
        }

        /// Renames the endpoint (`setName:error:`).
        ///
        /// # Errors
        ///
        /// [`Error::Exception`] when CoreMIDI raises an Objective-C exception, and
        /// [`Error::Objc`] when it refuses.
        pub fn set_name(&self, name: &str) -> Result<(), Error> {
            let endpoint = self.object()?;
            catch_in_pool(|| {
                // SAFETY: a plain message to the live endpoint.
                unsafe { endpoint.setName_error(&NSString::from_str(name)) }
                    .map_err(|e| objc(Operation::MIDIUMPMutableEndpointSetName, &e))
            })
        }

        /// A handle that sends on the endpoint's source from any thread. The source is
        /// the one CoreMIDI reports now: take the handle once the endpoint is enabled.
        /// `MIDIUMPMutableEndpoint.h` does not say the source survives
        /// [`set_enabled`](Self::set_enabled) `(false)`; on macOS 26.6 the source keeps its
        /// reference and unique id when the endpoint is hidden and shown again, and a
        /// handle taken before still publishes on it.
        ///
        /// # Errors
        ///
        /// [`Error::Exception`] when CoreMIDI raises an Objective-C exception.
        pub fn sender(&self) -> Result<UmpSender, Error> {
            let endpoint = self.object()?;
            // SAFETY: a plain getter on the live endpoint.
            let source = catch_in_pool(|| Ok(unsafe { endpoint.MIDISource() }))?;
            Ok(UmpSender {
                source,
                protocol: self.protocol,
                live: Arc::clone(&self.live),
                counts: self.counts.clone(),
            })
        }
    }

    /// A Function Block registered on a [`VirtualEndpoint`]
    /// (`MIDIUMPMutableFunctionBlock`), by which the block is changed while the
    /// endpoint is up. Each step is one CoreMIDI call and returns its error. A block
    /// of a static registration cannot be changed, and the OS says so in the error.
    ///
    /// A call after the endpoint is dropped is [`Error::EndpointGone`]: the block is no
    /// longer the endpoint's, and `MIDIUMPMutableFunctionBlock.h` says a change of a
    /// registered block is propagated to the system-wide cache. [`number`](Self::number)
    /// still reads.
    ///
    /// It stays on the main thread of the endpoint, as the class is documented to:
    ///
    /// ```compile_fail,E0277
    /// fn send<T: Send>() {}
    /// send::<tutti_core_midi::FunctionBlock>();
    /// ```
    pub struct FunctionBlock {
        block: Retained<MIDIUMPMutableFunctionBlock>,
        number: Number,
        // Whether the endpoint is still up: its drop sets it false, and a call on the
        // block after that is refused by name.
        live: Arc<RwLock<bool>>,
        // Makes the type `!Send` and `!Sync` whatever its fields are.
        _main: MainThreadMarker,
    }

    impl core::fmt::Debug for FunctionBlock {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("FunctionBlock")
                .field("number", &self.number)
                .finish_non_exhaustive()
        }
    }

    impl FunctionBlock {
        /// Runs one CoreMIDI call on the block in a pool and a [`catch`], once the
        /// endpoint is known to be up.
        fn call<T>(&self, f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
            let live = self.live.read();
            if !*live {
                return Err(Error::EndpointGone);
            }
            catch_in_pool(f)
        }

        /// The number CoreMIDI gave the block, which other apps read as its Function
        /// Block number.
        #[must_use]
        pub fn number(&self) -> Number {
            self.number
        }

        /// Enables or disables the block (`setEnabled:error:`): the Active flag of its
        /// Function Block Info (M2-104 §7.1.8). [`info`](Self::info) reads it back; the
        /// system listing does not show it on macOS 26.6, see
        /// [`reconfigure`](Self::reconfigure).
        ///
        /// # Errors
        ///
        /// [`Error::EndpointGone`] once the endpoint is dropped,
        /// [`Error::Exception`] when CoreMIDI raises an Objective-C exception, and
        /// [`Error::Objc`] when it refuses (a block of a static registration).
        pub fn set_enabled(&self, enabled: bool) -> Result<(), Error> {
            self.call(|| {
                // SAFETY: a plain message to the live block.
                unsafe { self.block.setEnabled_error(enabled) }
                    .map_err(|e| objc(Operation::MIDIUMPMutableFunctionBlockSetEnabled, &e))
            })
        }

        /// The block as this process holds it: the values of the
        /// `MIDIUMPMutableFunctionBlock` itself (`name`, `isEnabled`, `direction`,
        /// `firstGroup`, `totalGroupsSpanned`, `MIDI1Info`, `UIHint`,
        /// `maxSysEx8Streams`), which a successful
        /// [`reconfigure`](Self::reconfigure), [`set_name`](Self::set_name) or
        /// [`set_enabled`](Self::set_enabled) has changed. It is not CoreMIDI's listing
        /// ([`endpoints`](crate::endpoints)): on macOS 26.6 the listing keeps the values
        /// the block was registered with, see [`reconfigure`](Self::reconfigure).
        ///
        /// # Errors
        ///
        /// [`Error::EndpointGone`] once the endpoint is dropped, and
        /// [`Error::Exception`] when CoreMIDI raises an Objective-C exception.
        pub fn info(&self) -> Result<FunctionBlockInfo, Error> {
            self.call(|| Ok(crate::endpoint_info::block_info(&self.block)))
        }

        /// Renames the block (`setName:error:`).
        ///
        /// On macOS 26.6 Core MIDI refuses a rename (`kMIDINotPermitted`) permanently on
        /// about 2% of endpoints; this returns that error and does not retry.
        ///
        /// # Errors
        ///
        /// [`Error::EndpointGone`] once the endpoint is dropped,
        /// [`Error::Exception`] when CoreMIDI raises an Objective-C exception, and
        /// [`Error::Objc`] when it refuses.
        pub fn set_name(&self, name: &str) -> Result<(), Error> {
            self.call(|| {
                // SAFETY: a plain message to the live block.
                unsafe { self.block.setName_error(&NSString::from_str(name)) }
                    .map_err(|e| objc(Operation::MIDIUMPMutableFunctionBlockSetName, &e))
            })
        }

        /// Moves the block to `first_group` and changes its direction, MIDI 1.0 port
        /// field and UI hint
        /// (`reconfigureWithFirstGroup:direction:MIDI1Info:UIHint:error:`): the fields of
        /// its Function Block Info (M2-104 §7.1.8). `midi1` is `None` for a block that
        /// is not a MIDI 1.0 port. The Groups it spans do not change, and CoreMIDI
        /// refuses a move whose last Group is past the 16 the spec holds, and a block
        /// of a static registration.
        ///
        /// The change is applied to the block: [`info`](Self::info) reads it back, the
        /// direction included. On macOS 26.6 a change to a non-static block (this,
        /// [`set_name`](Self::set_name) or [`set_enabled`](Self::set_enabled)) is not
        /// reflected in the system listing ([`endpoints`](crate::endpoints)), in this
        /// process or another, and `MIDIUMPFunctionBlockWasUpdatedNotification` is not
        /// posted, although `MIDIUMPMutableFunctionBlock.h` says changes of a registered
        /// block are propagated to the system-wide cache (and documents only the first
        /// Group for `reconfigure`). The binding does not assert it.
        ///
        /// # Errors
        ///
        /// [`Error::EndpointGone`] once the endpoint is dropped,
        /// [`Error::Exception`] when CoreMIDI raises an Objective-C exception, and
        /// [`Error::Objc`] when it refuses.
        pub fn reconfigure(
            &self,
            first_group: Group,
            direction: Direction,
            midi1: Option<Midi1Bandwidth>,
            ui_hint: UserInterfaceHint,
        ) -> Result<(), Error> {
            self.call(|| {
                // SAFETY: a plain message to the live block.
                unsafe {
                    self.block
                        .reconfigureWithFirstGroup_direction_MIDI1Info_UIHint_error(
                            first_group.get(),
                            MIDIUMPFunctionBlockDirection(direction_number(direction)),
                            MIDIUMPFunctionBlockMIDI1Info(midi1_number(midi1)),
                            MIDIUMPFunctionBlockUIHint(ui_hint_number(ui_hint)),
                        )
                }
                .map_err(|e| objc(Operation::MIDIUMPMutableFunctionBlockReconfigure, &e))
            })
        }
    }

    /// The endpoint, allocated and initialised: disabled, with no Function Blocks.
    fn allocate(
        name: &str,
        protocol: MIDIProtocolID,
        device: &IdentityReply,
        instance: Option<&ProductInstanceId>,
        receiver: &Receiver,
    ) -> Result<Retained<MIDIUMPMutableEndpoint>, Error> {
        // SAFETY: every initialiser is sent to a freshly allocated object with valid
        // arguments, the strings and `info` live across their calls, and the callback
        // block is the receiver's, which CoreMIDI copies before `init` returns. The
        // block outlives the endpoint: the receiver outlives it (`VirtualEndpoint`
        // takes the endpoint down first), and the receiver's drop also leaks one
        // reference to the block once this call has succeeded.
        unsafe {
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
        .ok_or(Error::NoObject(Operation::MIDIUMPMutableEndpointInit))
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
            RegisterFailure::NoNsError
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

    /// Registers `function_blocks` (`count` of them), as static when `is_static`. A `NO`
    /// without an `NSError` is accepted when the endpoint holds `count` blocks, and is
    /// [`Error::NoObject`] otherwise. A refusal keeps its `NSError`. Called inside [`catch`].
    fn register(
        endpoint: &MIDIUMPMutableEndpoint,
        function_blocks: &NSArray<MIDIUMPMutableFunctionBlock>,
        count: usize,
        is_static: bool,
    ) -> Result<(), Error> {
        let operation = Operation::MIDIUMPMutableEndpointRegisterFunctionBlocks;
        // SAFETY: plain messages to the live endpoint with an array of live blocks.
        let result = unsafe {
            endpoint.registerFunctionBlocks_markAsStatic_error(function_blocks, is_static)
        }
        .map_err(|e| {
            classify(
                operation,
                e.code(),
                e.domain().to_string(),
                e.localizedDescription().to_string(),
            )
        });
        registration_result(
            result,
            count,
            // SAFETY: a plain getter on the live endpoint.
            || unsafe { endpoint.mutableFunctionBlocks() }.count(),
            Error::NoObject(operation),
        )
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
            *self.live.write() = false;
            // The endpoint is disabled and released by `endpoint`'s drop, after this
            // body; `receiver` drops after that, with its callback emptied.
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
        fn objc2s_missing_error_is_a_failure_with_no_ns_error() {
            assert_eq!(
                classified(0, "__objc2.missingError"),
                RegisterFailure::NoNsError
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
