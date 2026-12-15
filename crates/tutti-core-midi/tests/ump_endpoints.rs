//! `endpoints` reads what a UMP Endpoint with Function Blocks declares.
//!
//! The test registers a virtual UMP Endpoint of its own (macOS 15's
//! `MIDIUMPMutableEndpoint`), so the read has a real endpoint to find. The class
//! exists from macOS 15: the test asserts it is there on 15 or later, and that
//! `endpoints` says `UmpEndpointUnsupported` before it.
#![cfg(target_os = "macos")]
#![allow(
    clippy::undocumented_unsafe_blocks,
    reason = "the calls are Objective-C initialisers with no preconditions beyond valid arguments"
)]

use std::ffi::c_void;
use std::ptr::NonNull;

use block2::RcBlock;
use objc2::AnyThread;
use objc2::runtime::AnyClass;
use objc2_core_midi::{
    MIDI2DeviceInfo, MIDI2DeviceManufacturer, MIDI2DeviceRevisionLevel, MIDIEventList,
    MIDIProtocolID, MIDIUMPFunctionBlockDirection, MIDIUMPFunctionBlockMIDI1Info,
    MIDIUMPFunctionBlockUIHint, MIDIUMPMutableEndpoint, MIDIUMPMutableFunctionBlock,
};
use objc2_foundation::{NSArray, NSString};
use tutti_core_midi::{Client, EndpointInfo, Error, endpoints};
use tutti_ump::Group;
use tutti_ump::function_block::{
    Count, Direction, GroupsSpanned, Info, Midi1Bandwidth, UserInterfaceHint,
};
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::Protocol;
use tutti_ump::sysex8::MaxStreams;

mod support;

const KEYS: &str = "tutti-core-midi-test Keys";
const PORT: &str = "tutti-core-midi-test Port";

/// A block as CoreMIDI reports it is the block that was registered: the Groups
/// it spans, its direction, UI hint and MIDI 1.0 port field are the spec's
/// numbers (M2-104 §7.1.8), and the endpoint's Protocol is the one it was
/// created in (§7.1.6.2).
#[test]
fn an_endpoint_lists_its_protocol_and_blocks() {
    let has_class = AnyClass::get(c"MIDIUMPMutableEndpoint").is_some();
    let major = support::macos_major().expect("sw_vers names the macOS version");
    assert_eq!(has_class, major >= 15, "the class exists from macOS 15");
    if !has_class {
        assert_eq!(endpoints().err(), Some(Error::UmpEndpointUnsupported));
        support::skip(
            "macOS before 15 has no MIDIUMPMutableEndpoint: only the refusal was checked",
        );
        return;
    }
    // The endpoint calls below reach the MIDI server: a process with no client that
    // calls it while it is gone aborts on an exception nothing can catch, so the
    // client, once made, is the proof the server is up. It is never disposed.
    let _client = Client::new("tutti-core-midi-test", |_| {}).expect("CoreMIDI client");

    // Nothing reads the manager before the endpoint exists: with no run loop in
    // this process the manager's list is the one it first took, and
    // listening for notifications with a run loop is what sees later changes.

    // Held until the end of the test: the endpoint calls it for as long as it lives.
    let callback = RcBlock::new(|_: NonNull<MIDIEventList>, _: *mut c_void| {});
    // SAFETY: every initialiser takes valid arguments, and `callback` outlives
    // the endpoint it is registered with.
    let endpoint = unsafe {
        let info = MIDI2DeviceInfo::initWithManufacturerID_family_modelNumber_revisionLevel(
            MIDI2DeviceInfo::alloc(),
            MIDI2DeviceManufacturer {
                sysExIDByte: [0x7D, 0, 0],
            },
            1,
            2,
            MIDI2DeviceRevisionLevel {
                revisionLevel: [0, 0, 0, 1],
            },
        );
        let endpoint =
            MIDIUMPMutableEndpoint::initWithName_deviceInfo_productInstanceID_MIDIProtocol_destinationCallback(
                MIDIUMPMutableEndpoint::alloc(),
                &NSString::from_str("tutti-core-midi-test"),
                &info,
                &NSString::from_str("tutti-core-midi-test-1"),
                MIDIProtocolID::Protocol_2_0,
                &*callback as *const _ as *mut _,
            )
            .expect("CoreMIDI creates the virtual endpoint");
        let block = |name: &str, direction, first, span, midi1, hint| {
            MIDIUMPMutableFunctionBlock::initWithName_direction_firstGroup_totalGroupsSpanned_maxSysEx8Streams_MIDI1Info_UIHint_isEnabled(
                MIDIUMPMutableFunctionBlock::alloc(),
                &NSString::from_str(name),
                direction,
                first,
                span,
                3,
                midi1,
                hint,
                true,
            )
        };
        let (keys, port) = (
            block(
                KEYS,
                MIDIUMPFunctionBlockDirection::Bidirectional,
                0,
                2,
                MIDIUMPFunctionBlockMIDI1Info::NotMIDI1,
                MIDIUMPFunctionBlockUIHint::SenderReceiver,
            ),
            block(
                PORT,
                MIDIUMPFunctionBlockDirection::Input,
                5,
                1,
                MIDIUMPFunctionBlockMIDI1Info::RestrictedBandwidth,
                MIDIUMPFunctionBlockUIHint::Sender,
            ),
        );
        let (keys, port) = (
            keys.expect("a block is created"),
            port.expect("a block is created"),
        );
        let blocks = NSArray::from_retained_slice(&[keys, port]);
        // CoreMIDI refuses an endpoint call with `kMIDINotPermitted` for a few
        // milliseconds while other processes create endpoints, and posts no event
        // to wait on: the call is repeated for a bounded time.
        let not_permitted =
            |error: &objc2::rc::Retained<objc2_foundation::NSError>| error.code() == -10844;
        let bound = std::time::Duration::from_secs(2);
        support::attempts(bound, not_permitted, || {
            endpoint.registerFunctionBlocks_markAsStatic_error(&blocks, true)
        })
        .expect("the blocks register");
        support::attempts(bound, not_permitted, || endpoint.setEnabled_error(true))
            .expect("the endpoint enables");
        endpoint
    };

    let ours = endpoints()
        .expect("the manager class exists and CoreMIDI raised no exception")
        .into_iter()
        .find(is_ours)
        .expect("the registered endpoint is listed");

    assert_eq!(
        ours.protocol,
        MaybeReserved::Value(Protocol::Midi2),
        "created in the MIDI 2.0 Protocol"
    );
    assert!(
        ours.protocols
            .is_some_and(|offered| offered.contains(Protocol::Midi2)),
        "an endpoint created in the MIDI 2.0 Protocol supports it"
    );
    assert!(
        ours.static_function_blocks,
        "the blocks were registered as static"
    );
    assert_eq!(
        ours.number_of_function_blocks,
        MaybeReserved::Value(Count::new(2).unwrap())
    );
    assert!(ours.source_unique_id.is_some() && ours.destination_unique_id.is_some());
    let named = |name: &str| {
        ours.blocks
            .iter()
            .find(|b| b.name.as_deref() == Some(name))
            .unwrap()
            .info
    };
    let groups = |info: Info| {
        (
            info.first_group.value().map(Group::get),
            info.groups_spanned.value().map(GroupsSpanned::get),
        )
    };
    let keys = named(KEYS);
    assert_eq!(
        keys.direction,
        MaybeReserved::Value(Direction::Bidirectional)
    );
    assert_eq!(groups(keys), (Some(0), Some(2)));
    assert_eq!(keys.midi1, None);
    assert_eq!(
        (
            keys.user_interface_hint,
            keys.max_sysex8_streams,
            keys.active
        ),
        (UserInterfaceHint::Both, MaxStreams::new(3), true)
    );
    let port = named(PORT);
    assert_eq!(port.direction, MaybeReserved::Value(Direction::Input));
    assert_eq!(groups(port), (Some(5), Some(1)));
    assert_eq!(
        port.midi1,
        Some(MaybeReserved::Value(Midi1Bandwidth::Restricted))
    );
    assert_eq!(port.user_interface_hint, UserInterfaceHint::Sender);
    assert_ne!(keys.number, port.number, "block numbers are distinct");

    // SAFETY: a plain setter on the live endpoint, so it leaves the cache.
    unsafe { endpoint.setEnabled_error(false).ok() };
    drop(callback);
}

fn is_ours(endpoint: &EndpointInfo) -> bool {
    endpoint
        .blocks
        .iter()
        .any(|b| b.name.as_deref() == Some(KEYS))
}
