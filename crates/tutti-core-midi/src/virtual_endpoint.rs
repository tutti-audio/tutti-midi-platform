//! The endpoints a process creates: a virtual source, a virtual destination, and a
//! virtual UMP Endpoint that declares Function Blocks.

use tutti_ump::function_block::{
    Direction, FunctionBlockInfo, Info, Midi1Bandwidth, UserInterfaceHint,
};
use tutti_ump::reserved::MaybeReserved;

use crate::error::{BlockField, BlockRefusal};

/// The largest value of a `MIDIUInteger7`, the type of the groups spanned and of
/// the SysEx 8 streams.
const MAX_UINTEGER7: u8 = 0x7F;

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
    blocks: &[FunctionBlockInfo],
) -> Result<Vec<PlatformBlock>, BlockRefusal> {
    let mut numbered = Vec::with_capacity(blocks.len());
    for FunctionBlockInfo { info, name } in blocks {
        let id = info
            .number
            .value()
            .ok_or(BlockRefusal::Reserved(BlockField::Id))?;
        numbered.push((id.get(), info, name.as_deref()));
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

/// `MIDIUMPFunctionBlockDirection` of `direction`. CoreMIDI's numbers of a block's direction, MIDI 1.0
/// port and UI hint are the ones of the spec's own fields (M2-104 §7.1.8).
pub(crate) fn direction_number(direction: Direction) -> i32 {
    u8::from(direction).into()
}

/// `MIDIUMPFunctionBlockMIDI1Info` of `midi1` (`None`: not a MIDI 1.0 port).
pub(crate) fn midi1_number(midi1: Option<Midi1Bandwidth>) -> i32 {
    Midi1Bandwidth::to_raw(midi1.map(MaybeReserved::Value)).into()
}

/// `MIDIUMPFunctionBlockUIHint` of `hint`.
pub(crate) fn ui_hint_number(hint: UserInterfaceHint) -> i32 {
    u8::from(hint).into()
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

    fn named(block: OsFunctionBlock, name: &str) -> FunctionBlockInfo {
        FunctionBlockInfo {
            info: block.info(),
            name: Some(name.to_owned()),
        }
    }

    fn nameless(block: OsFunctionBlock) -> FunctionBlockInfo {
        FunctionBlockInfo {
            info: block.info(),
            name: None,
        }
    }

    /// M2-104 §7.1.8: the direction field's values `0b01`, `0b10` and `0b11` are
    /// the numbers `MIDIMessages.h` gives input, output and bidirectional, and the
    /// Group fields, the stream count and the active flag pass through.
    #[test]
    fn a_blocks_fields_become_the_platform_numbers_of_the_same_spec_values() {
        for (direction, platform) in [(1, 1), (2, 2), (3, 3)] {
            let blocks = platform_blocks(&[nameless(OsFunctionBlock {
                direction,
                ..os_block(0)
            })])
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
        let blocks = platform_blocks(&[named(block, "Keys")]).unwrap();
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
            platform_blocks(&[nameless(OsFunctionBlock {
                ui_hint,
                ..os_block(0)
            })])
            .unwrap()[0]
                .ui_hint
        });
        assert_eq!(hints, [0, 1, 2, 3]);
        let ports = [0, 1, 2].map(|midi1| {
            platform_blocks(&[nameless(OsFunctionBlock {
                midi1,
                ..os_block(0)
            })])
            .unwrap()[0]
                .midi1
        });
        assert_eq!(ports, [0, 1, 2]);
    }

    /// CoreMIDI numbers blocks by position, so blocks given out of order come out in
    /// number order, which is the number CoreMIDI will give each.
    #[test]
    fn blocks_are_ordered_by_their_number() {
        let blocks =
            platform_blocks(&[named(os_block(1), "second"), named(os_block(0), "first")]).unwrap();
        let names: Vec<&str> = blocks.iter().map(|b| b.name.as_str()).collect();
        assert_eq!(names, ["first", "second"]);
    }

    /// A gap in the numbers is refused: CoreMIDI would number the second block 1, and
    /// a peer reading block 2 would find none.
    #[test]
    fn a_gap_in_the_block_numbers_is_refused_by_name() {
        assert_eq!(
            platform_blocks(&[nameless(os_block(0)), nameless(os_block(2))]),
            Err(BlockRefusal::IdIsNotPosition { id: 2, position: 1 })
        );
        assert_eq!(
            platform_blocks(&[nameless(os_block(3))]),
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
            platform_blocks(&[nameless(block)]),
            Err(BlockRefusal::MidiCiVersion {
                id: 0,
                version: MaybeReserved::Value(
                    tutti_ump::function_block::MidiCiVersion::new(2).unwrap()
                )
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
        assert!(platform_blocks(&[nameless(streams(127))]).is_ok());
        assert_eq!(
            platform_blocks(&[nameless(streams(128))]),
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
            platform_blocks(&[nameless(OsFunctionBlock {
                direction: 0,
                ..os_block(0)
            })]),
            Err(BlockRefusal::Reserved(BlockField::Direction))
        );
        assert_eq!(
            platform_blocks(&[nameless(OsFunctionBlock {
                midi1: 3,
                ..os_block(0)
            })]),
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

#[cfg(test)]
mod endpoint_create_tests {
    use super::*;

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
}

#[cfg(target_os = "macos")]
mod coremidi {
    use super::*;
    use crate::client::Client;
    use crate::clock::HostTime;
    use crate::endpoint_info::protocol_id;
    use crate::error::{Error, Operation, catch};
    use crate::input::{Counts, Message, Receiver};
    use crate::ports::{Destination, Endpoint, Source};
    use crate::virtual_source::publish;
    use block2::DynBlock;
    use coremidi_sys::{MIDIEndpointRef, MIDIProtocolID};
    use objc2::AnyThread;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2_core_midi::{
        MIDI2DeviceInfo, MIDI2DeviceManufacturer, MIDI2DeviceRevisionLevel,
        MIDIProtocolID as Protocol_, MIDIUMPFunctionBlockDirection, MIDIUMPFunctionBlockMIDI1Info,
        MIDIUMPFunctionBlockUIHint, MIDIUMPMutableEndpoint, MIDIUMPMutableFunctionBlock,
    };
    use objc2_foundation::{NSArray, NSError, NSString};
    use std::mem::ManuallyDrop;
    use std::sync::Arc;
    use tutti_midi1::U7;
    use tutti_midi1::device_inquiry::IdentityReply;
    use tutti_rt_lock::RwLock;
    use tutti_rt_main_thread::MainThreadMarker;
    use tutti_ump::function_block::Number;
    use tutti_ump::stream::{ProductInstanceId, Protocol};
    use tutti_ump::{Group, Ump};
    use tutti_units::Losses;

    /// A MIDI 2.0 device that your program makes: a UMP Endpoint with Function Blocks
    /// (`MIDIUMPMutableEndpoint`).
    ///
    /// Other apps see one device, with a source they read from and a destination they write to. For a
    /// plain port without blocks, use [`VirtualSource`](crate::VirtualSource) or
    /// [`VirtualDestination`](crate::VirtualDestination).
    ///
    /// Bringing one up takes three steps, each one Core MIDI call that returns its own error:
    ///
    /// 1. [`build`](VirtualEndpointBuilder::build) makes the endpoint, disabled.
    /// 2. [`register_function_blocks`](Self::register_function_blocks) adds its parts, which Core MIDI
    ///    accepts only while it is disabled.
    /// 3. [`set_enabled`](Self::set_enabled) shows it to other apps.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_core_midi::{Client, RunLoop, VirtualEndpoint};
    /// use tutti_midi1::device_inquiry::{IdentityReply, SoftwareRevisionLevel};
    /// use tutti_midi1::sysex::ManufacturerId;
    /// use tutti_midi1::{U7, U14};
    /// use tutti_rt_main_thread::MainThreadMarker;
    /// use tutti_ump::Group;
    /// use tutti_ump::function_block::{Block, Direction, FunctionBlockInfo, GroupRange, Number};
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let main = MainThreadMarker::new().ok_or("not on the main thread")?;
    /// let client = Client::new("example", |_| {})?;
    /// // Who the device is. 0x7D is the manufacturer id for non-commercial use.
    /// let device = IdentityReply {
    ///     manufacturer: ManufacturerId::new([0x7D, 0, 0]).ok_or("no id")?,
    ///     family_code: U14::new(1).ok_or("no family")?,
    ///     family_member_code: U14::new(1).ok_or("no model")?,
    ///     software_revision_level: SoftwareRevisionLevel::from([U7::new(0).ok_or("no byte")?; 4]),
    /// };
    ///
    /// let endpoint = VirtualEndpoint::builder(main, client, "Tutti Piano", &device)
    ///     .build(|message| println!("{:?}", message.ump))?;
    ///
    /// // One part, in and out, on the first Group. Core MIDI numbers parts from 0.
    /// let block = Block::new(Direction::Bidirectional, GroupRange::single(Group::MIN));
    /// let number = Number::new(0).ok_or("no number")?;
    /// let _blocks = endpoint.register_function_blocks(&[FunctionBlockInfo::from((number, &block))], false)?;
    ///
    /// endpoint.set_enabled(true)?;
    /// RunLoop::current().run();
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// # Platform-specific behavior
    ///
    /// Core MIDI has been seen to refuse a step with `kMIDINotPermitted` (-10844) while other
    /// processes create endpoints, and to accept it a few milliseconds later. No step here tries
    /// again, so retry it yourself ([`Error::is_not_permitted`]).
    ///
    /// # Dropping
    ///
    /// Dropping it disables the endpoint and releases it. A later call on its [`UmpSender`] or
    /// [`FunctionBlock`]s returns [`Error::EndpointGone`]. When it leaves the listing
    /// ([`endpoints`](crate::endpoints)) is up to the system.
    ///
    /// Its callback and the drop order are those of [`VirtualDestination`](crate::VirtualDestination),
    /// so do not drop it inside its callback.
    ///
    /// # Threads
    ///
    /// Apple documents the class as main-thread only, so it holds the [`MainThreadMarker`] given to
    /// [`builder`](Self::builder) and stays on that thread:
    ///
    /// ```compile_fail,E0277
    /// fn send<T: Send>() {}
    /// send::<tutti_core_midi::VirtualEndpoint>();
    /// ```
    #[must_use = "dropping it removes the endpoint"]
    pub struct VirtualEndpoint {
        // Disabled and released by `Drop`, which takes it out once.
        endpoint: ManuallyDrop<Retained<MIDIUMPMutableEndpoint>>,
        protocol: MIDIProtocolID,
        live: Arc<RwLock<bool>>,
        // The source a sender publishes on: `Some` from an enable until the next disable.
        source: Arc<RwLock<Option<MIDIEndpointRef>>>,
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

    /// A handle that sends on a [`VirtualEndpoint`]'s source from any thread.
    ///
    /// Make one with [`VirtualEndpoint::sender`]. It is `Clone`, `Send` and `Sync`:
    ///
    /// ```
    /// fn crosses_threads<T: Clone + Send + Sync>() {}
    /// crosses_threads::<tutti_core_midi::UmpSender>();
    /// ```
    ///
    /// It follows the endpoint: a send fails while the endpoint is disabled or after it is dropped,
    /// and nothing reaches Core MIDI then.
    ///
    /// A send takes two read locks, and waits for a drop or a disable in progress. So do not use it on
    /// an audio thread.
    #[derive(Clone, Debug)]
    pub struct UmpSender {
        source: Arc<RwLock<Option<MIDIEndpointRef>>>,
        protocol: MIDIProtocolID,
        live: Arc<RwLock<bool>>,
        counts: Counts,
    }

    impl UmpSender {
        /// Sends one message to those reading the endpoint, stamped `at`, in the endpoint's protocol.
        ///
        /// As for [`VirtualSource::send_at`](crate::VirtualSource::send_at), 0 is not "now": pass
        /// [`HostTime::now`].
        ///
        /// # Errors
        ///
        /// Returns [`Error::EndpointGone`] once the endpoint is dropped, [`Error::EndpointDisabled`] while
        /// it is disabled, and [`Error::Os`] when `MIDIReceivedEventList` returns a non-zero status.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_core_midi::{Error, HostTime, UmpSender};
        /// use tutti_ump::Ump;
        ///
        /// fn play(sender: &UmpSender) -> Result<(), Error> {
        ///     let note_on = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
        ///     match sender.send_at(HostTime::now(), &note_on) {
        ///         // Hidden for now: nobody can be reading.
        ///         Err(Error::EndpointDisabled) => Ok(()),
        ///         other => other,
        ///     }
        /// }
        /// ```
        pub fn send_at(&self, at: HostTime, ump: &Ump) -> Result<(), Error> {
            let live = self.live.read();
            if !*live {
                return Err(Error::EndpointGone);
            }
            let source = self.source.read();
            let source = (*source).ok_or(Error::EndpointDisabled)?;
            publish(source, self.protocol, at, ump)
        }

        /// Returns how much of what was sent to the endpoint has been lost.
        ///
        /// Each packet that ended inside a message counts one [`lost`](Losses::lost). After a panic in the
        /// callback, so does the message it panicked on and each one after it.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_core_midi::UmpSender;
        ///
        /// fn check(sender: &UmpSender) {
        ///     if sender.has_panicked() || sender.losses().total() > 0 {
        ///         println!("lost: {:?}", sender.losses());
        ///     }
        /// }
        /// ```
        #[must_use]
        pub fn losses(&self) -> Losses {
            self.counts.losses()
        }

        /// Returns `true` if the endpoint's callback panicked. It is not called again. See
        /// [`losses`](Self::losses) for an example.
        #[must_use]
        pub fn has_panicked(&self) -> bool {
            self.counts.has_panicked()
        }
    }

    /// Runs one CoreMIDI call in a pool and a [`catch`]: nothing autoreleased escapes
    /// the pool, and an Objective-C exception is [`Error::Exception`].
    fn catch_in_pool<T>(f: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        autoreleasepool(|_| catch(f)).flatten()
    }

    /// The options of a [`VirtualEndpoint`], made by [`VirtualEndpoint::builder`].
    ///
    /// The protocol is MIDI 2.0 and there is no Product Instance Id, unless you set them.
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
        /// Sets the protocol the endpoint carries. The default is MIDI 2.0.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_core_midi::{Error, VirtualEndpoint, VirtualEndpointBuilder};
        /// use tutti_ump::stream::Protocol;
        ///
        /// fn midi1(builder: VirtualEndpointBuilder<'_>) -> Result<VirtualEndpoint, Error> {
        ///     builder.protocol(Protocol::Midi1).build(|_| {})
        /// }
        /// ```
        pub fn protocol(mut self, protocol: Protocol) -> Self {
            self.protocol = protocol;
            self
        }

        /// Sets the endpoint's Product Instance Id (M2-104 §7.1.5), which tells apart two units of one
        /// product.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_core_midi::{Error, VirtualEndpoint, VirtualEndpointBuilder};
        /// use tutti_ump::stream::ProductInstanceId;
        ///
        /// fn serial<'a>(
        ///     builder: VirtualEndpointBuilder<'a>,
        ///     id: &'a ProductInstanceId,
        /// ) -> Result<VirtualEndpoint, Error> {
        ///     builder.product_instance_id(id).build(|_| {})
        /// }
        /// ```
        pub fn product_instance_id(mut self, instance: &'a ProductInstanceId) -> Self {
            self.instance = Some(instance);
            self
        }

        /// Creates the endpoint, disabled and with no Function Blocks, calling `on_ump` with each message
        /// sent to it, on Core MIDI's delivery thread.
        ///
        /// See [`VirtualEndpoint`] for an example.
        ///
        /// # Errors
        ///
        /// Returns [`Error::Exception`] when Core MIDI raises an Objective-C exception, and
        /// [`Error::NoObject`] when it refuses to make the endpoint.
        pub fn build<F>(self, on_ump: F) -> Result<VirtualEndpoint, Error>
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
            // Declared before the endpoint, so it drops after the endpoint is taken
            // down: the endpoint's callback reads it.
            let mut receiver = Receiver::for_messages(on_ump);
            let endpoint = catch_in_pool(|| allocate(name, protocol, device, instance, &receiver))?;
            receiver.mark_handed_over();
            Ok(VirtualEndpoint {
                endpoint: ManuallyDrop::new(endpoint),
                protocol,
                live: Arc::new(RwLock::new(true)),
                source: Arc::new(RwLock::new(None)),
                counts: receiver.counts().clone(),
                _main: main,
                _receiver: receiver,
            })
        }
    }

    impl VirtualEndpoint {
        /// Returns a builder for an endpoint named `name` and identified as `device` (the Device Identity,
        /// M2-104 §7.1.3).
        ///
        /// `main` proves you are on the main thread. `client` proves the process is connected to the MIDI
        /// server: with no connection and the server gone, Core MIDI raises an exception that cannot be
        /// caught, and the process aborts. It does not prove the server is still there.
        ///
        /// See [`VirtualEndpoint`] for an example.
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

        /// Gives the endpoint its Function Blocks and returns a handle to each, in the order given.
        ///
        /// Core MIDI accepts this only while the endpoint is disabled, and numbers the blocks itself. So
        /// give them in number order, numbered from 0 without a gap. Each handle's
        /// [`number`](FunctionBlock::number) is the number Core MIDI gave, which other apps read.
        ///
        /// With `is_static`, the blocks cannot change afterwards, and a disabled block is refused.
        /// Without it, a block can be changed while the endpoint is up, through its
        /// [`FunctionBlock`]. Other apps see the blocks as the Function Block Info of M2-104 §7.1.8.
        ///
        /// See [`VirtualEndpoint`] for an example.
        ///
        /// # Errors
        ///
        /// Returns [`Error::Block`] for a block Core MIDI cannot carry, checked before any Core MIDI call.
        /// Returns [`Error::Exception`] when Core MIDI raises an Objective-C exception, and
        /// [`Error::Objc`] when it refuses the registration (`kMIDINotPermitted`, -10844, while other
        /// processes create endpoints). Returns [`Error::NoObject`] when it refuses to make a block or
        /// reports failure without an error, and [`Error::BlockNumber`] for a number the spec cannot hold.
        ///
        /// # Platform-specific behavior
        ///
        /// On macOS 26.6 (25G70) the call returned `YES`, the endpoint's `mutableFunctionBlocks` were the
        /// very objects passed, and each read its `functionBlockID` afterwards. So each handle is the
        /// object passed, matched by neither name nor order.
        ///
        /// On macOS 15.8.2 the registration has been seen to report failure with no `NSError` after
        /// registering the blocks. That is accepted when the endpoint has as many blocks as were
        /// registered.
        // Whether macOS 15 keeps the passed objects when the registration reports failure with no
        // `NSError` is what the macOS 15 leg of CI runs.
        pub fn register_function_blocks(
            &self,
            blocks: &[FunctionBlockInfo],
            is_static: bool,
        ) -> Result<Vec<FunctionBlock>, Error> {
            let blocks = platform_blocks(blocks)?;
            let endpoint = &*self.endpoint;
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
                        // SAFETY: `block` is the reference made above, on the main thread.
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

        /// Shows the endpoint to other apps, or hides it (`setEnabled:error:`).
        ///
        /// Function Blocks are registered while it is hidden. While it is hidden, its
        /// [`sender`](Self::sender)s return [`Error::EndpointDisabled`].
        ///
        /// The call waits for sends in progress, and a failed call leaves the senders as they were. On
        /// macOS 26.6 the source keeps its unique id when the endpoint is hidden and shown again, which
        /// this crate does not check.
        ///
        /// # Errors
        ///
        /// Returns [`Error::Exception`] when Core MIDI raises an Objective-C exception, and
        /// [`Error::Objc`] when it refuses (`kMIDINotPermitted`, -10844, while other processes create
        /// endpoints).
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_core_midi::{Error, VirtualEndpoint};
        ///
        /// fn publish(endpoint: &VirtualEndpoint) -> Result<(), Error> {
        ///     for _ in 0..10 {
        ///         match endpoint.set_enabled(true) {
        ///             // Refused while other programs create endpoints: try again.
        ///             Err(error) if error.is_not_permitted() => {
        ///                 std::thread::sleep(std::time::Duration::from_millis(5));
        ///             }
        ///             other => return other,
        ///         }
        ///     }
        ///     endpoint.set_enabled(true)
        /// }
        /// ```
        pub fn set_enabled(&self, enabled: bool) -> Result<(), Error> {
            let endpoint = &*self.endpoint;
            // Kept across the call, so no send is in flight while the source changes.
            let mut source = self.source.write();
            catch_in_pool(|| {
                // SAFETY: `self` owns a reference to the endpoint, and its `MainThreadMarker` keeps it
                // on the main thread, where Apple documents the class is to be used.
                unsafe { endpoint.setEnabled_error(enabled) }
                    .map_err(|e| objc_error(Operation::MIDIUMPMutableEndpointSetEnabled, &e))?;
                // SAFETY: as above.
                *source = enabled.then(|| unsafe { endpoint.MIDISource() });
                Ok(())
            })
        }

        /// Renames the endpoint (`setName:error:`).
        ///
        /// # Errors
        ///
        /// Returns [`Error::Exception`] when Core MIDI raises an Objective-C exception, and
        /// [`Error::Objc`] when it refuses.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_core_midi::{Error, VirtualEndpoint};
        ///
        /// fn rename(endpoint: &VirtualEndpoint) -> Result<(), Error> {
        ///     endpoint.set_name("Tutti Organ")
        /// }
        /// ```
        pub fn set_name(&self, name: &str) -> Result<(), Error> {
            let endpoint = &*self.endpoint;
            catch_in_pool(|| {
                // SAFETY: `self` owns a reference to the endpoint, and its `MainThreadMarker` keeps it
                // on the main thread, where Apple documents the class is to be used.
                unsafe { endpoint.setName_error(&NSString::from_str(name)) }
                    .map_err(|e| objc_error(Operation::MIDIUMPMutableEndpointSetName, &e))
            })
        }

        /// Returns a handle that sends on the endpoint's source from any thread.
        ///
        /// You may take it at any time: it follows the endpoint as it is enabled and disabled. It sends
        /// on the source the endpoint had when last enabled.
        ///
        /// `MIDIUMPMutableEndpoint.h` does not say the source survives a disable. On macOS 26.6 it keeps
        /// its reference and unique id.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use std::thread;
        /// use tutti_core_midi::{HostTime, VirtualEndpoint};
        /// use tutti_ump::Ump;
        ///
        /// fn play_elsewhere(endpoint: &VirtualEndpoint) {
        ///     let sender = endpoint.sender();
        ///     thread::spawn(move || {
        ///         let note_on = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
        ///         sender.send_at(HostTime::now(), &note_on)
        ///     });
        /// }
        /// ```
        pub fn sender(&self) -> UmpSender {
            UmpSender {
                source: Arc::clone(&self.source),
                protocol: self.protocol,
                live: Arc::clone(&self.live),
                counts: self.counts.clone(),
            }
        }

        /// Returns the endpoint's source as an [`Endpoint`], as a listing gives it.
        ///
        /// It is the source [`sender`](Self::sender) sends on, and its [`id`](Endpoint::id) is what
        /// [`find_source`](crate::find_source) takes. It is the one Core MIDI reports now, so ask once the
        /// endpoint is enabled. It is valid until this endpoint is dropped.
        ///
        /// # Errors
        ///
        /// Returns [`Error::Exception`] when Core MIDI raises an Objective-C exception, and
        /// [`Error::NoObject`] when there is no source or it has no unique id.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_core_midi::{Error, VirtualEndpoint};
        ///
        /// fn ids(endpoint: &VirtualEndpoint) -> Result<(), Error> {
        ///     println!("read from {}", endpoint.source()?.id());
        ///     println!("write to {}", endpoint.destination()?.id());
        ///     Ok(())
        /// }
        /// ```
        pub fn source(&self) -> Result<Endpoint<Source>, Error> {
            let endpoint = &*self.endpoint;
            // SAFETY: `self` owns a reference to the endpoint, and its `MainThreadMarker` keeps it
            // on the main thread, where Apple documents the class is to be used.
            let source = catch_in_pool(|| Ok(unsafe { endpoint.MIDISource() }))?;
            Endpoint::from_reference(source)
                .ok_or(Error::NoObject(Operation::MIDIUMPMutableEndpointMIDISource))
        }

        /// Returns the endpoint's destination as an [`Endpoint`], as a listing gives it.
        ///
        /// What other apps write to it arrives at the callback given to
        /// [`build`](VirtualEndpointBuilder::build). It is the one Core MIDI reports now, so ask once the
        /// endpoint is enabled. See [`source`](Self::source) for an example.
        ///
        /// # Errors
        ///
        /// Returns [`Error::Exception`] when Core MIDI raises an Objective-C exception, and
        /// [`Error::NoObject`] when there is no destination or it has no unique id.
        pub fn destination(&self) -> Result<Endpoint<Destination>, Error> {
            let endpoint = &*self.endpoint;
            // SAFETY: `self` owns a reference to the endpoint, and its `MainThreadMarker` keeps it
            // on the main thread, where Apple documents the class is to be used.
            let destination = catch_in_pool(|| Ok(unsafe { endpoint.MIDIDestination() }))?;
            Endpoint::from_reference(destination).ok_or(Error::NoObject(
                Operation::MIDIUMPMutableEndpointMIDIDestination,
            ))
        }
    }

    /// A Function Block of a [`VirtualEndpoint`], through which you change it while the endpoint is
    /// up.
    ///
    /// You get one from [`register_function_blocks`](VirtualEndpoint::register_function_blocks).
    /// A block of a static registration cannot be changed, and the system says so in the error. Once
    /// the endpoint is dropped, every change returns [`Error::EndpointGone`], though
    /// [`number`](Self::number) still reads.
    ///
    /// It stays on the endpoint's main thread:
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

        /// Returns the number Core MIDI gave the block, which other apps read.
        #[must_use]
        pub fn number(&self) -> Number {
            self.number
        }

        /// Marks the block active or not (`setEnabled:error:`), the Active flag of M2-104 §7.1.8.
        ///
        /// [`info`](Self::info) reads it back. On macOS 26.6 the system listing does not show the change:
        /// see [`reconfigure`](Self::reconfigure).
        ///
        /// # Errors
        ///
        /// Returns [`Error::EndpointGone`] once the endpoint is dropped, [`Error::Exception`] when Core
        /// MIDI raises an Objective-C exception, and [`Error::Objc`] when it refuses, as for a block of a
        /// static registration.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_core_midi::{Error, FunctionBlock};
        ///
        /// fn unplug_part(block: &FunctionBlock) -> Result<(), Error> {
        ///     block.set_enabled(false)?;
        ///     assert!(!block.info()?.info.active);
        ///     Ok(())
        /// }
        /// ```
        pub fn set_enabled(&self, enabled: bool) -> Result<(), Error> {
            self.call(|| {
                // SAFETY: `self` owns a reference to the block, and its `MainThreadMarker` keeps it on
                // the main thread.
                unsafe { self.block.setEnabled_error(enabled) }
                    .map_err(|e| objc_error(Operation::MIDIUMPMutableFunctionBlockSetEnabled, &e))
            })
        }

        /// Returns the block as this process holds it, changes included.
        ///
        /// It reads the `MIDIUMPMutableFunctionBlock` itself, not Core MIDI's listing
        /// ([`endpoints`](crate::endpoints)), which on macOS 26.6 keeps the values the block was
        /// registered with. See [`set_enabled`](Self::set_enabled) for an example.
        ///
        /// # Errors
        ///
        /// Returns [`Error::EndpointGone`] once the endpoint is dropped, [`Error::Exception`] when Core
        /// MIDI raises an Objective-C exception, and [`Error::OsValue`] for a number the spec's field
        /// cannot hold.
        pub fn info(&self) -> Result<FunctionBlockInfo, Error> {
            self.call(|| crate::endpoint_info::block_info(&self.block))
        }

        /// Renames the block (`setName:error:`).
        ///
        /// On macOS 26.6 Core MIDI refuses a rename (`kMIDINotPermitted`) for good on about 2% of
        /// endpoints. This returns that error and does not retry.
        ///
        /// # Errors
        ///
        /// Returns [`Error::EndpointGone`] once the endpoint is dropped, [`Error::Exception`] when Core
        /// MIDI raises an Objective-C exception, and [`Error::Objc`] when it refuses.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_core_midi::{Error, FunctionBlock};
        ///
        /// fn label(block: &FunctionBlock) -> Result<(), Error> {
        ///     block.set_name("Drum pads")
        /// }
        /// ```
        pub fn set_name(&self, name: &str) -> Result<(), Error> {
            self.call(|| {
                // SAFETY: `self` owns a reference to the block, and its `MainThreadMarker` keeps it on
                // the main thread.
                unsafe { self.block.setName_error(&NSString::from_str(name)) }
                    .map_err(|e| objc_error(Operation::MIDIUMPMutableFunctionBlockSetName, &e))
            })
        }

        /// Moves the block to `first_group` and changes its direction, MIDI 1.0 port field and UI hint
        /// (`reconfigureWithFirstGroup:direction:MIDI1Info:UIHint:error:`).
        ///
        /// `midi1` is `None` for a block that is not a MIDI 1.0 port. The number of Groups it spans stays.
        /// Core MIDI refuses a move that would end past the sixteenth Group, and a block of a static
        /// registration.
        ///
        /// [`info`](Self::info) reads the change back. On macOS 26.6 a change to a block (this,
        /// [`set_name`](Self::set_name) or [`set_enabled`](Self::set_enabled)) does not show in the system
        /// listing ([`endpoints`](crate::endpoints)), in any process, and
        /// `MIDIUMPFunctionBlockWasUpdatedNotification` is not posted. `MIDIUMPMutableFunctionBlock.h`
        /// says changes are propagated, so this crate does not assert either.
        ///
        /// # Errors
        ///
        /// Returns [`Error::EndpointGone`] once the endpoint is dropped, [`Error::Exception`] when Core
        /// MIDI raises an Objective-C exception, and [`Error::Objc`] when it refuses.
        ///
        /// # Examples
        ///
        /// Turning the part into an output on the second Group:
        ///
        /// ```no_run
        /// use tutti_core_midi::{Error, FunctionBlock};
        /// use tutti_ump::Group;
        /// use tutti_ump::function_block::{Direction, UserInterfaceHint};
        ///
        /// fn move_part(block: &FunctionBlock, second: Group) -> Result<(), Error> {
        ///     block.reconfigure(second, Direction::Output, None, UserInterfaceHint::Sender)
        /// }
        /// ```
        pub fn reconfigure(
            &self,
            first_group: Group,
            direction: Direction,
            midi1: Option<Midi1Bandwidth>,
            ui_hint: UserInterfaceHint,
        ) -> Result<(), Error> {
            self.call(|| {
                // SAFETY: `self` owns a reference to the block, and its `MainThreadMarker` keeps it on
                // the main thread.
                unsafe {
                    self.block
                        .reconfigureWithFirstGroup_direction_MIDI1Info_UIHint_error(
                            first_group.get(),
                            MIDIUMPFunctionBlockDirection(direction_number(direction)),
                            MIDIUMPFunctionBlockMIDI1Info(midi1_number(midi1)),
                            MIDIUMPFunctionBlockUIHint(ui_hint_number(ui_hint)),
                        )
                }
                .map_err(|e| objc_error(Operation::MIDIUMPMutableFunctionBlockReconfigure, &e))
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
                device.family_code.get(),
                device.family_member_code.get(),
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
        // SAFETY: the caller holds a reference to the endpoint and `function_blocks` one to each
        // block, and only the `!Send` endpoint's method calls this, so this is the main thread.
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
            // SAFETY: as above.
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
    fn objc_error(operation: Operation, error: &NSError) -> Error {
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
                // SAFETY: `endpoint` is an owned reference. Both callers, the `!Send` builder and
                // endpoint, are on the main thread.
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
            *self.source.write() = None;
            // SAFETY: `endpoint` is taken here only, and the field is not read after
            // `drop` returns.
            disable_and_release(unsafe { ManuallyDrop::take(&mut self.endpoint) });
            // `receiver` drops after this body, with its callback emptied.
        }
    }

    #[cfg(test)]
    mod ump_endpoint_tests {
        use super::*;
        /// The numbers the spec's fields map to are the values of CoreMIDI's own
        /// enums, so a block created from them is the block the spec describes.
        #[test]
        fn the_mapped_numbers_are_the_platform_enum_values() {
            assert_eq!(
                MIDIUMPFunctionBlockDirection::Input.0,
                direction_number(Direction::Input)
            );
            assert_eq!(
                MIDIUMPFunctionBlockDirection::Output.0,
                direction_number(Direction::Output)
            );
            assert_eq!(
                MIDIUMPFunctionBlockDirection::Bidirectional.0,
                direction_number(Direction::Bidirectional)
            );
            assert_eq!(
                MIDIUMPFunctionBlockMIDI1Info::NotMIDI1.0,
                midi1_number(None)
            );
            assert_eq!(
                MIDIUMPFunctionBlockMIDI1Info::UnrestrictedBandwidth.0,
                midi1_number(Some(Midi1Bandwidth::Unrestricted))
            );
            assert_eq!(
                MIDIUMPFunctionBlockMIDI1Info::RestrictedBandwidth.0,
                midi1_number(Some(Midi1Bandwidth::Restricted))
            );
            assert_eq!(
                MIDIUMPFunctionBlockUIHint::Unknown.0,
                ui_hint_number(UserInterfaceHint::Unknown)
            );
            assert_eq!(
                MIDIUMPFunctionBlockUIHint::Receiver.0,
                ui_hint_number(UserInterfaceHint::Receiver)
            );
            assert_eq!(
                MIDIUMPFunctionBlockUIHint::Sender.0,
                ui_hint_number(UserInterfaceHint::Sender)
            );
            assert_eq!(
                MIDIUMPFunctionBlockUIHint::SenderReceiver.0,
                ui_hint_number(UserInterfaceHint::Both)
            );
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
