//! The UMP Endpoints and Function Blocks CoreMIDI reports (macOS 15).

#[cfg(target_os = "macos")]
mod coremidi {
    use crate::UniqueId;
    use crate::error::{Error, catch};
    use coremidi_sys::{MIDIProtocolID, kMIDIProtocol_1_0, kMIDIProtocol_2_0};
    use objc2::rc::autoreleasepool;
    use objc2::runtime::AnyClass;
    use objc2_core_midi::{
        MIDI2DeviceInfo, MIDIUMPEndpoint, MIDIUMPEndpointManager, MIDIUMPFunctionBlock,
        MIDIUMPProtocolOptions,
    };
    use tutti_midi1::U7;
    use tutti_midi1::device_inquiry::{IdentityReply, SoftwareRevisionLevel};
    use tutti_midi1::sysex::ManufacturerId;
    use tutti_ump::discovery::Protocols;
    use tutti_ump::function_block::{Count, Info, UserInterfaceHint};
    use tutti_ump::reserved::MaybeReserved;
    use tutti_ump::stream::Protocol;
    use tutti_ump::sysex8::MaxStreams;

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
        /// Its Product Instance Id (`productInstanceID`), when it is not empty.
        pub instance: Option<String>,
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
    /// [`Error::UmpEndpointUnsupported`] before macOS 15, and
    /// [`Error::Exception`] when CoreMIDI raises an Objective-C
    /// exception.
    pub fn endpoints() -> Result<Vec<EndpointInfo>, Error> {
        // `ClassType::class` panics on a missing class; the lookup by name is the
        // availability check.
        if AnyClass::get(c"MIDIUMPEndpointManager").is_none() {
            return Err(Error::UmpEndpointUnsupported);
        }
        autoreleasepool(|_| {
            catch(|| {
                // SAFETY: the class exists (checked above), `sharedInstance` and
                // `UMPEndpoints` take no arguments, and the arrays they return are
                // owned (`Retained`), so they outlive the reads. The header names no
                // thread the manager may be read on: this relies on what was observed
                // (see the docs above), and takes no object the caller must keep.
                let endpoints = unsafe { MIDIUMPEndpointManager::sharedInstance().UMPEndpoints() };
                endpoints.iter().map(|e| endpoint_info(&e)).collect()
            })
        })
    }

    /// A CoreMIDI enum value as the byte the spec's field holds: one that is no
    /// byte is `u8::MAX`, which no field of an endpoint or block defines.
    fn byte(value: i32) -> u8 {
        u8::try_from(value).unwrap_or(u8::MAX)
    }

    fn endpoint_info(endpoint: &MIDIUMPEndpoint) -> EndpointInfo {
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
        let blocks: Vec<FunctionBlockInfo> = blocks.iter().map(|b| block_info(&b)).collect();
        EndpointInfo {
            name: (!name.is_empty()).then_some(name),
            protocol: MaybeReserved::from_raw(byte(protocol)),
            protocols: Protocols::from_bits(
                supported.contains(MIDIUMPProtocolOptions::MIDI1),
                supported.contains(MIDIUMPProtocolOptions::MIDI2),
            ),
            static_function_blocks: is_static,
            // An Endpoint has at most 32 blocks; more is as many as it can have.
            number_of_function_blocks: MaybeReserved::from_raw(
                u8::try_from(blocks.len().min(32)).unwrap_or(32),
            ),
            rx_jr,
            tx_jr,
            source_unique_id: UniqueId::of(source),
            destination_unique_id: UniqueId::of(destination),
            identity: identity_of(&device),
            instance: (!instance.is_empty()).then_some(instance),
            blocks,
        }
    }

    /// The Device Identity `info` holds, or `None` when a byte is not 7 bits or the
    /// manufacturer bytes are no id.
    fn identity_of(info: &MIDI2DeviceInfo) -> Option<IdentityReply> {
        let pair = |value: u16| {
            Some([
                U7::new(u8::try_from(value & 0x7F).ok()?)?,
                U7::new(u8::try_from(value >> 7).ok()?)?,
            ])
        };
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
            family_code: pair(family)?,
            family_member_code: pair(model)?,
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

    pub(crate) fn block_info(block: &MIDIUMPFunctionBlock) -> FunctionBlockInfo {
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
        FunctionBlockInfo {
            info: Info {
                active,
                number: MaybeReserved::from_raw(id),
                direction: MaybeReserved::from_raw(byte(direction)),
                // CoreMIDI's `UIHint` (`kMIDIUMPFunctionBlockUIHint*`) is the two bits the wire carries.
                user_interface_hint: match ui_hint.cast_unsigned() & 0x3 {
                    0 => UserInterfaceHint::Unknown,
                    1 => UserInterfaceHint::Receiver,
                    2 => UserInterfaceHint::Sender,
                    _ => UserInterfaceHint::Both,
                },
                midi1: match byte(midi1) {
                    0 => None,
                    raw => Some(MaybeReserved::from_raw(raw)),
                },
                first_group: MaybeReserved::from_raw(first_group),
                groups_spanned: MaybeReserved::from_raw(groups),
                midi_ci_version: None,
                max_sysex8_streams: MaxStreams::new(sysex8_streams),
            },
            name: (!name.is_empty()).then_some(name),
        }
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
