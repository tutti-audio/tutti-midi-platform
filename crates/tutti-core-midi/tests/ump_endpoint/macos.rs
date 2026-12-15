//! The cases, on macOS.

use block2::RcBlock;
use core_foundation::runloop::{CFRunLoop, kCFRunLoopDefaultMode};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_midi::{
    MIDIUMPEndpointWasAddedNotification, MIDIUMPEndpointWasRemovedNotification,
    MIDIUMPEndpointWasUpdatedNotification, MIDIUMPFunctionBlockWasUpdatedNotification,
};
use objc2_foundation::{
    NSNotification, NSNotificationCenter, NSNotificationName, NSObjectProtocol, NSOperationQueue,
};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;
use std::time::Instant;
use tutti_core_midi::{
    BlockRefusal, Client, Destination, Endpoint, EndpointInfo, Error, FunctionBlock,
    FunctionBlockInfo, HostTime, Input, Output, Source, VirtualDestination, VirtualEndpoint,
    VirtualSource, destinations, endpoints, find_destination, find_source, sources,
};
use tutti_midi1::U7;
use tutti_midi1::device_inquiry::{IdentityReply, SoftwareRevisionLevel};
use tutti_midi1::sysex::ManufacturerId;
use tutti_rt_main_thread::MainThreadMarker;
use tutti_ump::function_block::{
    Count, Direction, GroupsSpanned, Info, Midi1Bandwidth, MidiCiVersion, UserInterfaceHint,
};
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::{ProductInstanceId, Protocol};
use tutti_ump::sysex8::MaxStreams;
use tutti_ump::{Group, Ump};

use crate::support::OsFunctionBlock;

/// What a case that needs `MIDIUMPMutableEndpoint` reports on a macOS before 15, where
/// it checked the refusal by name and nothing else.
const BEFORE_15: &str =
    "macOS before 15 has no MIDIUMPMutableEndpoint: only its refusal was checked";

const KEYS: &str = "tutti-core-midi-test Keys";
const PORT: &str = "tutti-core-midi-test Port";

fn instance(text: &str) -> ProductInstanceId {
    ProductInstanceId::new(text).expect("printable ASCII, at most 42 bytes")
}

/// A bound that only guards a hang: each message arrives on CoreMIDI's thread.
const HANG_GUARD: Duration = Duration::from_secs(10);

/// How long the test waits for CoreMIDI's server to be reachable: it fails a client
/// creation while it exits, and a fresh one is up about five seconds later. The bound
/// only guards a hang.
const SERVER_WAIT: Duration = Duration::from_secs(30);

/// How long [`attempts`] waits between two calls.
const RETRY_PAUSE: Duration = Duration::from_millis(10);

/// Calls `attempt` until it succeeds, for at most `bound`: the test's own retry, since
/// the binding makes each call once. CoreMIDI is seen to refuse a creation for a
/// while (the server exiting, other processes creating endpoints) and accept it
/// later. An error `retry` rejects is returned at once.
fn attempts<T>(
    bound: Duration,
    retry: impl Fn(&Error) -> bool,
    mut attempt: impl FnMut() -> Result<T, Error>,
) -> Result<T, Error> {
    let start = Instant::now();
    loop {
        match attempt() {
            Err(error) if retry(&error) && start.elapsed() < bound => {
                std::thread::sleep(RETRY_PAUSE);
            }
            done => return done,
        }
    }
}

/// The process's client, made once: an endpoint is created on it.
fn client() -> Client {
    static CLIENT: std::sync::OnceLock<Client> = std::sync::OnceLock::new();
    *CLIENT.get_or_init(|| {
        attempts(
            SERVER_WAIT,
            |error| error.raw_os_error() == Some(-304),
            || Client::new("tutti-core-midi-test", |_| {}),
        )
        .expect("CoreMIDI client")
    })
}

/// The steps of an endpoint's creation, composed here by the test, which repeats each
/// step's refusal with `kMIDINotPermitted` for a bounded time, as CoreMIDI accepts the
/// same call a few milliseconds later: the endpoint, the blocks' registration (static
/// or not), and the enable. Returns the endpoint and a handle to each block.
fn create_with(
    name: &str,
    instance: &ProductInstanceId,
    blocks: &[(Info, Option<&str>)],
    is_static: bool,
    on_ump: impl FnMut(HostTime, Ump) + Send + 'static,
) -> Result<(VirtualEndpoint, Vec<FunctionBlock>), Error> {
    let retry = |error: &Error| error.raw_os_error() == Some(-10844);
    let endpoint = VirtualEndpoint::new(
        main_thread(),
        client(),
        name,
        Protocol::Midi2,
        &identity(),
        Some(instance),
        on_ump,
    )?;
    let handles = attempts(Duration::from_secs(2), retry, || {
        endpoint.register_function_blocks(blocks, is_static)
    })?;
    attempts(Duration::from_secs(2), retry, || endpoint.set_enabled(true))?;
    Ok((endpoint, handles))
}

/// [`create_with`] for the static blocks of most cases.
fn create(
    name: &str,
    instance: &ProductInstanceId,
    blocks: &[(Info, Option<&str>)],
    on_ump: impl FnMut(HostTime, Ump) + Send + 'static,
) -> Result<(VirtualEndpoint, Vec<FunctionBlock>), Error> {
    create_with(name, instance, blocks, true, on_ump)
}

fn main_thread() -> MainThreadMarker {
    MainThreadMarker::new().expect("a harness = false target runs on the main thread")
}

fn block(os: OsFunctionBlock) -> Info {
    os.info()
}

fn base(id: u8) -> OsFunctionBlock {
    OsFunctionBlock::base(id)
}

fn keys() -> Info {
    block(OsFunctionBlock {
        groups_spanned: 2,
        max_sysex8_streams: MaxStreams::new(3),
        ..base(0)
    })
}

fn port() -> Info {
    block(OsFunctionBlock {
        direction: 1,
        ui_hint: UserInterfaceHint::Sender,
        midi1: 2,
        first_group: 5,
        ..base(1)
    })
}

/// The non-commercial manufacturer id (M2-104 §7.10) with a family, model and
/// revision whose bytes differ, so a swapped byte shows.
fn identity() -> IdentityReply {
    let u7 = |byte| U7::new(byte).unwrap();
    IdentityReply {
        manufacturer: ManufacturerId::NON_COMMERCIAL,
        family_code: [u7(1), u7(2)],
        family_member_code: [u7(3), u7(4)],
        software_revision_level: SoftwareRevisionLevel::from([1, 2, 3, 4].map(u7)),
    }
}

/// A JR Timestamp of 0x1234 ticks (M2-104 §4.2).
fn jr() -> Ump {
    Ump::masked([0x0020_1234, 0, 0, 0])
}

/// Creates the endpoint of the cases with its Product Instance Id: `Some` on
/// macOS 15 or later, where it must be created, and `None` before it, where it
/// must be refused by name. The name and the id are unique on the machine, so a
/// case never meets an endpoint of another case or of another test run.
fn endpoint(
    on_ump: impl FnMut(HostTime, Ump) + Send + 'static,
) -> Option<(VirtualEndpoint, Vec<FunctionBlock>, String)> {
    let major = crate::support::macos_major().expect("sw_vers names the macOS version");
    let id = crate::support::unique_name("tutti-core-midi");
    let created = create(
        &crate::support::unique_name("tutti-core-midi-test-endpoint"),
        &instance(&id),
        &[(keys(), Some(KEYS)), (port(), Some(PORT))],
        on_ump,
    );
    if major >= 15 {
        let (endpoint, blocks) = created.expect("macOS 15 creates the endpoint");
        Some((endpoint, blocks, id))
    } else {
        assert_eq!(created.err(), Some(Error::UmpEndpointUnsupported));
        crate::support::skip(BEFORE_15);
        None
    }
}

/// The listed endpoint whose Product Instance Id is `id`. Finding it is the
/// check that CoreMIDI lists the id as it was given: an empty or cut id is not
/// found.
fn listed(id: &str) -> EndpointInfo {
    endpoints()
        .expect("CoreMIDI lists the endpoints")
        .into_iter()
        .find(|e| e.instance.as_deref() == Some(id))
        .expect("the created endpoint is listed")
}

/// **A block as CoreMIDI lists it is the block that was created** (M2-104
/// §7.1.8, §7.1.6.2): the endpoint is in the Protocol it was created in, its
/// blocks are static and counted, and each block's Groups, direction, UI hint,
/// MIDI 1.0 port field and SysEx 8 streams are the ones given. The endpoint
/// carries the Device Identity and Product Instance Id it was created with
/// (§7.1.3, §7.1.5).
pub(crate) fn an_endpoint_lists_the_blocks_it_was_created_with() {
    let Some((endpoint, _blocks, id)) = endpoint(|_, _| {}) else {
        return;
    };
    let ours = listed(&id);
    assert_eq!(ours.protocol, MaybeReserved::Value(Protocol::Midi2));
    assert!(ours.static_function_blocks);
    assert_eq!(
        ours.number_of_function_blocks,
        MaybeReserved::Value(Count::new(2).unwrap())
    );
    assert!(ours.source_unique_id.is_some() && ours.destination_unique_id.is_some());
    assert_eq!(ours.identity, Some(identity()));
    let named = |name: &str| {
        ours.blocks
            .iter()
            .find(|b| b.name.as_deref() == Some(name))
            .expect("the block is listed")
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
    drop(endpoint);
}

/// **The numbers the block handles report are the numbers CoreMIDI lists**: the first
/// block's absolute number, then the second's, in the order registered.
pub(crate) fn the_block_numbers_listed_are_the_numbers_coremidi_lists() {
    let Some((endpoint, blocks, id)) = endpoint(|_, _| {}) else {
        return;
    };
    let ours = listed(&id);
    let listed_number = |name: &str| {
        ours.blocks
            .iter()
            .find(|b| b.name.as_deref() == Some(name))
            .and_then(|b| b.info.number.value())
    };
    assert_eq!(
        [listed_number(KEYS), listed_number(PORT)],
        [Some(blocks[0].number()), Some(blocks[1].number())]
    );
    assert_ne!(blocks[0].number(), blocks[1].number());
    drop(endpoint);
}

/// A block that declares a MIDI-CI version is refused by name before any
/// CoreMIDI call of the registration: `MIDIUMPMutableFunctionBlock` has no such field.
pub(crate) fn a_block_declaring_a_midi_ci_version_is_refused_by_name() {
    let ci = block(OsFunctionBlock {
        midi_ci_version: 2,
        ..base(0)
    });
    let major = crate::support::macos_major().expect("sw_vers names the macOS version");
    let refused = create(
        "tutti-core-midi-test-ci",
        &instance("tutti-core-midi-test-ci"),
        &[(ci, None)],
        |_, _| {},
    );
    if major < 15 {
        // Before macOS 15 there is no endpoint to register on; the block's refusal is
        // checked without CoreMIDI in the unit tests of `platform_blocks`.
        assert_eq!(refused.err(), Some(Error::UmpEndpointUnsupported));
        crate::support::skip(BEFORE_15);
        return;
    }
    assert_eq!(
        refused.err(),
        Some(Error::Block(BlockRefusal::MidiCiVersion {
            id: 0,
            version: MaybeReserved::Value(MidiCiVersion::new(2).unwrap())
        }))
    );
}

/// **The longest Product Instance Id, 42 characters, is listed intact**
/// (M2-104 §7.1.5): `ProductInstanceId` makes a longer one unwritable, and
/// CoreMIDI accepts the longest.
pub(crate) fn a_42_character_instance_id_is_listed_intact() {
    let longest = format!("{:x<42}", crate::support::unique_name("t"));
    let major = crate::support::macos_major().expect("sw_vers names the macOS version");
    let created = create(
        &crate::support::unique_name("tutti-core-midi-test-instance"),
        &instance(&longest),
        &[(keys(), Some(KEYS))],
        |_, _| {},
    );
    if major < 15 {
        assert_eq!(created.err(), Some(Error::UmpEndpointUnsupported));
        crate::support::skip(BEFORE_15);
        return;
    }
    let _endpoint = created.expect("macOS 15 accepts 42 characters");
    listed(&longest);
}

/// What an output port sends to the endpoint's destination reaches the callback
/// it was created with, as it does for a bare virtual destination (M2-104 §3:
/// a UMP Endpoint is a source and a destination). CoreMIDI sends the endpoint
/// messages of its own first (MIDI-CI Discovery), so the callback is read until
/// the one sent arrives.
pub(crate) fn an_endpoint_receives_what_is_sent_to_its_destination() {
    let (tx, rx) = mpsc::channel();
    let Some((endpoint, _blocks, id)) = endpoint(move |_, ump| {
        let _ = tx.send(ump);
    }) else {
        return;
    };
    let destination = find_destination(
        listed(&id)
            .destination_unique_id
            .expect("the endpoint has a destination"),
    )
    .expect("the destination is listed");
    let client = client();
    let mut out = Output::new(client, "tutti-core-midi-test-out").expect("an output port");
    out.send(&destination, Protocol::Midi2, &[(None, jr())])
        .expect("the destination accepts the list");
    while rx
        .recv_timeout(HANG_GUARD)
        .expect("the message sent to the destination arrives")
        != jr()
    {}
    drop(endpoint);
}

/// What the sender publishes reaches an input port connected to the endpoint's
/// source. CoreMIDI sends messages of its own first, so the port is read until
/// the one sent arrives.
pub(crate) fn what_the_sender_publishes_reaches_a_port_connected_to_the_source() {
    let Some((endpoint, _blocks, id)) = endpoint(|_, _| {}) else {
        return;
    };
    let source = find_source(
        listed(&id)
            .source_unique_id
            .expect("the endpoint has a source"),
    )
    .expect("the source is listed");
    let client = client();
    let (tx, rx) = mpsc::channel();
    let _port = Input::connect(
        client,
        "tutti-core-midi-test-in",
        Protocol::Midi2,
        &source,
        || (),
        move |(), _, ump| {
            let _ = tx.send(ump);
        },
    )
    .expect("an input port connected to the source");
    endpoint
        .sender()
        .expect("the endpoint reports its source")
        .send(HostTime::now(), &jr())
        .expect("the source accepts the send");
    while rx
        .recv_timeout(HANG_GUARD)
        .expect("the message published on the source arrives")
        != jr()
    {}
}

/// **A virtual source's stamp reaches an input port as given** (`MIDIReceivedEventList`:
/// a timestamp of 0 is not "now", the source puts the time on what it publishes): a
/// message stamped with the host clock arrives with that time, and one stamped 0
/// arrives at 0, not replaced by the time of its delivery.
pub(crate) fn a_virtual_sources_stamp_reaches_a_port_as_given() {
    let name = crate::support::unique_name("tutti-core-midi-test-source");
    let source = VirtualSource::new(client(), &name, Protocol::Midi2).expect("a virtual source");
    let listed = sources()
        .into_iter()
        .find(|s| s.name().as_deref() == Some(name.as_str()))
        .expect("the virtual source is listed");
    let (tx, rx) = mpsc::channel();
    let _port = Input::connect(
        client(),
        "tutti-core-midi-test-in",
        Protocol::Midi2,
        &listed,
        || (),
        move |(), time, ump| {
            let _ = tx.send((time, ump));
        },
    )
    .expect("an input port connected to the source");
    let stamped = HostTime::now();
    for at in [stamped, HostTime::new(0)] {
        source.send(at, &jr()).expect("the source accepts the send");
        let (time, ump) = rx
            .recv_timeout(HANG_GUARD)
            .expect("the message published on the source arrives");
        assert_eq!((time, ump), (at, jr()));
    }
}

/// The listed source `name`, as another app finds it.
fn source_named(name: &str) -> Option<Endpoint<Source>> {
    sources()
        .into_iter()
        .find(|s| s.name().as_deref() == Some(name))
}

/// The listed destination `name`, as another app finds it.
fn destination_named(name: &str) -> Option<Endpoint<Destination>> {
    destinations()
        .into_iter()
        .find(|d| d.name().as_deref() == Some(name))
}

/// A virtual destination `name` whose callback sends each message and its time on the
/// returned channel, and the listed endpoint it is.
fn destination(
    name: &str,
) -> (
    VirtualDestination,
    Endpoint<Destination>,
    mpsc::Receiver<(HostTime, Ump)>,
) {
    let (tx, rx) = mpsc::channel();
    let made = VirtualDestination::new(client(), name, Protocol::Midi2, move |time, ump| {
        let _ = tx.send((time, ump));
    })
    .expect("a virtual destination");
    let listed = destination_named(name).expect("the virtual destination is listed");
    (made, listed, rx)
}

/// Sends on drop the id of the thread that dropped it: it proves a callback's captured
/// state is dropped, and where.
struct DropSignal(mpsc::Sender<std::thread::ThreadId>);

impl Drop for DropSignal {
    fn drop(&mut self) {
        let _ = self.0.send(std::thread::current().id());
    }
}

/// **A virtual source and a virtual destination leave the listing when dropped**
/// (`MIDIEndpointDispose`): each is listed under its name while it lives, and not after
/// its drop returns.
pub(crate) fn a_dropped_virtual_source_or_destination_leaves_the_listing() {
    let name = crate::support::unique_name("tutti-core-midi-test-gone");
    let source = VirtualSource::new(client(), &name, Protocol::Midi2).expect("a virtual source");
    assert!(source_named(&name).is_some(), "the source is listed");
    drop(source);
    assert!(source_named(&name).is_none(), "the source is gone");
    let (made, _, _rx) = destination(&name);
    assert!(destination_named(&name).is_some());
    drop(made);
    assert!(
        destination_named(&name).is_none(),
        "the destination is gone"
    );
}

/// **A dropped UMP endpoint leaves CoreMIDI's UMP listing** (`MIDIUMPMutableEndpoint`
/// disabled and released): the manager is taken first and the listing is read after
/// each notification, as another app would, until the endpoint is gone.
pub(crate) fn a_dropped_ump_endpoint_leaves_the_listing() {
    let major = crate::support::macos_major().expect("sw_vers names the macOS version");
    if major < 15 {
        crate::support::skip(BEFORE_15);
        return;
    }
    let _manager = endpoints().expect("CoreMIDI lists the endpoints");
    let notifications = Notifications::observe_listing();
    let Some((endpoint, _blocks, id)) = endpoint(|_, _| {}) else {
        return;
    };
    let is_listed = || {
        endpoints()
            .expect("CoreMIDI lists the endpoints")
            .iter()
            .any(|e| e.instance.as_deref() == Some(id.as_str()))
    };
    notifications.wait_for("the endpoint appears in the listing", is_listed);
    drop(endpoint);
    notifications.wait_for("the endpoint leaves the listing", || !is_listed());
}

/// **A dropped virtual destination calls back no more** (`Drop` of
/// `VirtualDestination`): its callback is gone, dropped on the dropping thread, as the
/// drop returns, and a message sent to the removed destination reaches no one. A second
/// destination, sent to after, shows the output port kept sending.
pub(crate) fn a_dropped_virtual_destination_calls_back_no_more() {
    let calls = Arc::new(AtomicUsize::new(0));
    let (dropped_tx, dropped_rx) = mpsc::channel();
    let (tx, rx) = mpsc::channel();
    let signal = DropSignal(dropped_tx);
    let counted = Arc::clone(&calls);
    let name = crate::support::unique_name("tutti-core-midi-test-counted");
    let made = VirtualDestination::new(client(), &name, Protocol::Midi2, move |_, ump| {
        let _signal = &signal;
        counted.fetch_add(1, Ordering::SeqCst);
        let _ = tx.send(ump);
    })
    .expect("a virtual destination");
    let listed = destination_named(&name).expect("the virtual destination is listed");
    let mut out = Output::new(client(), "tutti-core-midi-test-out").expect("an output port");
    out.send(&listed, Protocol::Midi2, &[(None, jr())])
        .expect("the destination accepts the list");
    while rx
        .recv_timeout(HANG_GUARD)
        .expect("the message sent to the destination arrives")
        != jr()
    {}
    assert!(
        dropped_rx.try_recv().is_err(),
        "the callback lives while the destination does"
    );
    drop(made);
    assert_eq!(
        dropped_rx.try_recv(),
        Ok(std::thread::current().id()),
        "the callback is dropped by the drop, on its thread"
    );
    let seen = calls.load(Ordering::SeqCst);
    // The removed destination refuses or ignores the send; the live one shows the
    // port is still delivering.
    let _ = out.send(&listed, Protocol::Midi2, &[(None, jr())]);
    let (_alive, alive, alive_rx) =
        destination(&crate::support::unique_name("tutti-core-midi-test-alive"));
    out.send(&alive, Protocol::Midi2, &[(None, jr())])
        .expect("the live destination accepts the list");
    alive_rx
        .recv_timeout(HANG_GUARD)
        .expect("the live destination receives");
    assert_eq!(calls.load(Ordering::SeqCst), seen, "no call after the drop");
}

/// **A dropped input port calls back no more** (`Drop` of `Input`): its callback is
/// dropped on the dropping thread as the drop returns, and a message the source
/// publishes after it reaches only the port still connected.
pub(crate) fn a_dropped_input_port_calls_back_no_more() {
    let name = crate::support::unique_name("tutti-core-midi-test-source");
    let source = VirtualSource::new(client(), &name, Protocol::Midi2).expect("a virtual source");
    let listed = source_named(&name).expect("the virtual source is listed");
    let calls = Arc::new(AtomicUsize::new(0));
    let (dropped_tx, dropped_rx) = mpsc::channel();
    let signal = DropSignal(dropped_tx);
    let counted = Arc::clone(&calls);
    let (tx, rx) = mpsc::channel();
    let dropping = Input::connect(
        client(),
        "tutti-core-midi-test-in-dropped",
        Protocol::Midi2,
        &listed,
        || (),
        move |(), _, ump| {
            let _signal = &signal;
            counted.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send(ump);
        },
    )
    .expect("an input port connected to the source");
    let (kept_tx, kept_rx) = mpsc::channel();
    let _kept = Input::connect(
        client(),
        "tutti-core-midi-test-in-kept",
        Protocol::Midi2,
        &listed,
        || (),
        move |(), _, ump| {
            let _ = kept_tx.send(ump);
        },
    )
    .expect("a second input port connected to the source");
    source
        .send(HostTime::now(), &jr())
        .expect("the source accepts the send");
    assert_eq!(rx.recv_timeout(HANG_GUARD), Ok(jr()));
    assert_eq!(kept_rx.recv_timeout(HANG_GUARD), Ok(jr()));
    drop(dropping);
    assert_eq!(
        dropped_rx.try_recv(),
        Ok(std::thread::current().id()),
        "the callback is dropped by the drop, on its thread"
    );
    let seen = calls.load(Ordering::SeqCst);
    source
        .send(HostTime::now(), &jr())
        .expect("the source accepts the send");
    assert_eq!(
        kept_rx.recv_timeout(HANG_GUARD),
        Ok(jr()),
        "the port still connected receives it"
    );
    assert_eq!(calls.load(Ordering::SeqCst), seen, "no call after the drop");
}

/// **An output port delivers to a virtual destination, with its time**
/// (`MIDISendEventList`): a message sent for a host time arrives with that time, and
/// one sent with none (the timestamp 0, "now" to the sender) arrives stamped 0: the
/// receiver reads the stamp as sent, and 0 is a time there, not "now".
pub(crate) fn a_virtual_destination_receives_what_an_output_port_sends() {
    let (_made, listed, rx) = destination(&crate::support::unique_name(
        "tutti-core-midi-test-destination",
    ));
    let mut out = Output::new(client(), "tutti-core-midi-test-out").expect("an output port");
    let at = HostTime::now();
    out.send(&listed, Protocol::Midi2, &[(Some(at), jr())])
        .expect("the destination accepts the list");
    assert_eq!(rx.recv_timeout(HANG_GUARD), Ok((at, jr())));
    out.send(&listed, Protocol::Midi2, &[(None, jr())])
        .expect("the destination accepts the list");
    assert_eq!(rx.recv_timeout(HANG_GUARD), Ok((HostTime::new(0), jr())));
}

/// **A list past 65 536 bytes is refused by name and the port still sends**
/// (`MIDIEventListAdd`): 4 000 messages of distinct, ascending times are refused with
/// `EventListFull` before any call to CoreMIDI, and a list that fits arrives.
pub(crate) fn an_event_list_past_65536_bytes_is_refused_and_the_port_still_sends() {
    let (_made, listed, rx) = destination(&crate::support::unique_name(
        "tutti-core-midi-test-destination",
    ));
    let mut out = Output::new(client(), "tutti-core-midi-test-out").expect("an output port");
    let now = HostTime::now().get();
    let note = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    let many: Vec<_> = (0..4_000)
        .map(|i| (Some(HostTime::new(now + i)), note))
        .collect();
    assert_eq!(
        out.send(&listed, Protocol::Midi2, &many),
        Err(Error::EventListFull)
    );
    out.send(&listed, Protocol::Midi2, &[(None, jr())])
        .expect("a list that fits is sent");
    assert_eq!(rx.recv_timeout(HANG_GUARD).map(|(_, ump)| ump), Ok(jr()));
}

/// **A panic in a callback, through the block CoreMIDI calls, ends the delivery and
/// does not unwind into CoreMIDI** (`Fuse`): the first message reaches the callback,
/// which panics; the destination reads `panicked`, a second message reaches no callback
/// and the process runs on.
pub(crate) fn a_panic_through_the_real_block_ends_the_delivery() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let name = crate::support::unique_name("tutti-core-midi-test-panics");
    let made = VirtualDestination::new(client(), &name, Protocol::Midi2, move |_, _| {
        counted.fetch_add(1, Ordering::SeqCst);
        panic!("the callback failed");
    })
    .expect("a virtual destination");
    let listed = destination_named(&name).expect("the virtual destination is listed");
    let mut out = Output::new(client(), "tutti-core-midi-test-out").expect("an output port");
    out.send(&listed, Protocol::Midi2, &[(None, jr())])
        .expect("the destination accepts the list");
    // The panic is contained by the block, which then returns to CoreMIDI: the state it
    // leaves is read, polling it, since the block's return is the event.
    let start = Instant::now();
    while !made.panicked() {
        assert!(start.elapsed() < HANG_GUARD, "the panic was never reported");
        std::thread::yield_now();
    }
    let (_alive, alive, alive_rx) =
        destination(&crate::support::unique_name("tutti-core-midi-test-alive"));
    out.send(&listed, Protocol::Midi2, &[(None, jr())])
        .expect("the destination still accepts the list");
    out.send(&alive, Protocol::Midi2, &[(None, jr())])
        .expect("the live destination accepts the list");
    alive_rx
        .recv_timeout(HANG_GUARD)
        .expect("the live destination receives");
    assert_eq!(calls.load(Ordering::SeqCst), 1, "no call after the panic");
}

/// A sender on another thread sees the endpoint go by name: it sends until the
/// drop, every send after the drop returned is `EndpointGone`, and none is any other
/// error. (A send racing the dispose is excluded by the sender's lock; it cannot be
/// observed, since CoreMIDI accepts a send on a disposed reference silently.)
pub(crate) fn a_sender_on_another_thread_sees_the_endpoint_go_by_name() {
    use std::sync::atomic::AtomicBool;
    let Some((endpoint, _, _)) = endpoint(|_, _| {}) else {
        return;
    };
    let sender = endpoint.sender().expect("the endpoint reports its source");
    let dropped = Arc::new(AtomicBool::new(false));
    let (started_tx, started_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let worker = {
        let dropped = Arc::clone(&dropped);
        std::thread::spawn(move || {
            let mut started = false;
            loop {
                let after_drop = dropped.load(Ordering::SeqCst);
                let sent = sender.send(HostTime::now(), &jr());
                if !started {
                    started = true;
                    let _ = started_tx.send(());
                }
                match sent {
                    Ok(()) => assert!(!after_drop, "a send after the drop was accepted"),
                    Err(Error::EndpointGone) => break,
                    Err(other) => panic!("a send failed with {other}"),
                }
            }
            let _ = done_tx.send(());
        })
    };
    started_rx
        .recv_timeout(HANG_GUARD)
        .expect("the sender sends before the drop");
    drop(endpoint);
    dropped.store(true, Ordering::SeqCst);
    done_rx
        .recv_timeout(HANG_GUARD)
        .expect("the sender sees the endpoint gone");
    worker.join().expect("the sender thread ends cleanly");
}

/// A send on a sender whose endpoint was dropped is refused by name, and its
/// counters still read.
pub(crate) fn a_sender_outlives_its_endpoint_and_refuses_by_name() {
    let Some((endpoint, _, _)) = endpoint(|_, _| {}) else {
        return;
    };
    let sender = endpoint.sender().expect("the endpoint reports its source");
    assert_eq!(sender.send(HostTime::now(), &jr()), Ok(()));
    drop(endpoint);
    assert_eq!(
        sender.send(HostTime::now(), &jr()),
        Err(Error::EndpointGone)
    );
    assert_eq!(sender.truncated_packets(), 0);
}

/// The notifications CoreMIDI posts for UMP Endpoints and Function Blocks, counted:
/// `MIDIUMPEndpointWasUpdatedNotification` and `MIDIUMPFunctionBlockWasUpdatedNotification`.
/// The observer runs on the main queue, which wakes the main run loop, and only counts; [`Notifications::wait_for`]
/// runs the main run loop and relists on each wake-up.
struct Notifications {
    count: Arc<AtomicUsize>,
    _observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

impl Notifications {
    /// The notifications of a change to an endpoint or a block.
    fn observe() -> Self {
        Self::observe_names([
            // SAFETY: statics CoreMIDI defines, read on macOS 15 or later.
            unsafe { MIDIUMPEndpointWasUpdatedNotification },
            // SAFETY: as above.
            unsafe { MIDIUMPFunctionBlockWasUpdatedNotification },
        ])
    }

    /// The notifications of an endpoint's coming and going.
    fn observe_listing() -> Self {
        Self::observe_names([
            // SAFETY: statics CoreMIDI defines, read on macOS 15 or later.
            unsafe { MIDIUMPEndpointWasAddedNotification },
            // SAFETY: as above.
            unsafe { MIDIUMPEndpointWasRemovedNotification },
        ])
    }

    fn observe_names(names: [&'static NSNotificationName; 2]) -> Self {
        let count = Arc::new(AtomicUsize::new(0));
        let center = NSNotificationCenter::defaultCenter();
        let _observers = names
            .into_iter()
            .map(|name| {
                let count = Arc::clone(&count);
                let block = RcBlock::new(move |_: NonNull<NSNotification>| {
                    count.fetch_add(1, Ordering::SeqCst);
                });
                // SAFETY: the block only counts, and it runs on the main queue.
                unsafe {
                    center.addObserverForName_object_queue_usingBlock(
                        Some(name),
                        None,
                        Some(&NSOperationQueue::mainQueue()),
                        &block,
                    )
                }
            })
            .collect();
        Self { count, _observers }
    }

    fn seen(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }

    /// Runs the main run loop until `done` holds, calling it first and after each
    /// wake-up. The bound only guards a hang.
    fn wait_for(&self, what: &str, mut done: impl FnMut() -> bool) {
        let start = Instant::now();
        while !done() {
            assert!(
                start.elapsed() < HANG_GUARD,
                "{what}: no notification arrived"
            );
            // SAFETY: the default mode is a static CoreFoundation defines.
            CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, HANG_GUARD, true);
        }
    }
}

/// What differs between the `(field, expected, actual)` readings of a block, as one
/// line per field: every mismatch is reported together.
fn mismatches(expected: &FunctionBlockInfo, actual: &FunctionBlockInfo) -> Vec<String> {
    let (e, a) = (&expected.info, &actual.info);
    let mut out = Vec::new();
    let mut check = |field: &str, same: bool, e: String, a: String| {
        if !same {
            out.push(format!("{field}: expected {e}, read {a}"));
        }
    };
    check(
        "name",
        expected.name == actual.name,
        format!("{:?}", expected.name),
        format!("{:?}", actual.name),
    );
    check(
        "enabled",
        e.active == a.active,
        e.active.to_string(),
        a.active.to_string(),
    );
    check(
        "direction",
        e.direction == a.direction,
        format!("{:?}", e.direction),
        format!("{:?}", a.direction),
    );
    check(
        "first group",
        e.first_group == a.first_group,
        format!("{:?}", e.first_group),
        format!("{:?}", a.first_group),
    );
    check(
        "groups spanned",
        e.groups_spanned == a.groups_spanned,
        format!("{:?}", e.groups_spanned),
        format!("{:?}", a.groups_spanned),
    );
    check(
        "MIDI 1.0",
        e.midi1 == a.midi1,
        format!("{:?}", e.midi1),
        format!("{:?}", a.midi1),
    );
    check(
        "UI hint",
        e.user_interface_hint == a.user_interface_hint,
        format!("{:?}", e.user_interface_hint),
        format!("{:?}", a.user_interface_hint),
    );
    check(
        "SysEx 8 streams",
        e.max_sysex8_streams == a.max_sysex8_streams,
        format!("{:?}", e.max_sysex8_streams),
        format!("{:?}", a.max_sysex8_streams),
    );
    out
}

/// **A change made to a non-static block is applied to the block and is not in
/// CoreMIDI's listing** (macOS 26.6; M2-104 §7.1.8 for the fields): after
/// `reconfigure` (first Group, direction, MIDI 1.0 field, UI hint), `set_name` and
/// `set_enabled`, the block's own reading (`FunctionBlock::info`) carries every
/// change, the Groups spanned and the SysEx 8 streams it was registered with stay, and
/// the listing another app reads keeps the values the blocks were registered with. The
/// header (`MIDIUMPMutableFunctionBlock.h`) says such changes are propagated to the
/// system-wide cache; on this OS neither this process's listing nor another process's
/// shows one, and `MIDIUMPFunctionBlockWasUpdatedNotification` is not posted.
///
/// The manager is taken before the changes (`endpoints`), and every read of the
/// listing follows a notification: the endpoint's appearance, then the two
/// `MIDIUMPEndpointWasUpdatedNotification` that the endpoint's own `set_enabled(false)`
/// and `set_enabled(true)` post after the changes, which CoreMIDI sends in order.
pub(crate) fn a_changed_non_static_block_reads_the_change_and_is_listed_as_registered() {
    let major = crate::support::macos_major().expect("sw_vers names the macOS version");
    if major < 15 {
        crate::support::skip(BEFORE_15);
        return;
    }
    let id = crate::support::unique_name("tutti-core-midi");
    let _manager = endpoints().expect("CoreMIDI lists the endpoints");
    let notifications = Notifications::observe();
    let (endpoint, blocks) = create_with(
        &crate::support::unique_name("tutti-core-midi-test-endpoint"),
        &instance(&id),
        &[(keys(), Some(KEYS)), (port(), Some(PORT))],
        false,
        |_, _| {},
    )
    .expect("macOS 15 creates the endpoint with non-static blocks");
    let blocks_of = |ours: &EndpointInfo| {
        let named = |name: &str| {
            ours.blocks
                .iter()
                .find(|b| b.name.as_deref() == Some(name))
                .expect("the block is listed")
                .clone()
        };
        [named(KEYS), named(PORT)]
    };
    let mut registered = None;
    notifications.wait_for("the endpoint appears in the listing", || {
        registered = endpoints()
            .expect("CoreMIDI lists the endpoints")
            .into_iter()
            .find(|e| e.instance.as_deref() == Some(id.as_str()));
        registered.is_some()
    });
    let registered = registered.expect("the wait ends with the endpoint listed");
    assert!(!registered.static_function_blocks);
    assert_eq!(
        registered.number_of_function_blocks,
        MaybeReserved::Value(Count::new(2).unwrap())
    );
    let [keys_registered, port_registered] = blocks_of(&registered);

    let seen_before = notifications.seen();
    blocks[0]
        .reconfigure(
            Group::new(3).unwrap(),
            Direction::Output,
            Some(Midi1Bandwidth::Unrestricted),
            UserInterfaceHint::Receiver,
        )
        .expect("a non-static block is reconfigured");
    blocks[1]
        .set_name("tutti-core-midi-test Renamed")
        .expect("a block is renamed");
    blocks[1]
        .set_enabled(false)
        .expect("a non-static block is disabled");
    endpoint.set_enabled(false).expect("the endpoint is hidden");
    endpoint
        .set_enabled(true)
        .expect("the endpoint is published");
    let mut listing = None;
    notifications.wait_for("the endpoint's own enable and disable", || {
        listing = endpoints()
            .expect("CoreMIDI lists the endpoints")
            .into_iter()
            .find(|e| e.instance.as_deref() == Some(id.as_str()));
        notifications.seen() >= seen_before + 2
    });
    let listing = listing.expect("the endpoint stays listed");

    // The control: the blocks as this process holds them carry every change.
    let mut keys_changed = keys_registered.clone();
    keys_changed.info.direction = MaybeReserved::Value(Direction::Output);
    keys_changed.info.first_group = MaybeReserved::Value(Group::new(3).unwrap());
    keys_changed.info.midi1 = Some(MaybeReserved::Value(Midi1Bandwidth::Unrestricted));
    keys_changed.info.user_interface_hint = UserInterfaceHint::Receiver;
    let mut port_changed = port_registered.clone();
    port_changed.name = Some("tutti-core-midi-test Renamed".to_owned());
    port_changed.info.active = false;
    let mut problems = mismatches(&keys_changed, &blocks[0].info().expect("the block reads"));
    problems.extend(mismatches(
        &port_changed,
        &blocks[1].info().expect("the block reads"),
    ));
    assert!(
        problems.is_empty(),
        "the blocks' own reading: {problems:#?}"
    );
    assert_eq!(
        blocks[1].number(),
        port_registered.info.number.value().unwrap()
    );

    // The listing keeps the registration.
    let [keys_listed, port_listed] = blocks_of(&listing);
    let mut problems = mismatches(&keys_registered, &keys_listed);
    problems.extend(mismatches(&port_registered, &port_listed));
    assert!(problems.is_empty(), "the listing: {problems:#?}");
    assert_eq!(
        listing.number_of_function_blocks,
        registered.number_of_function_blocks
    );
    drop(endpoint);
}

/// **A block outlives its endpoint and refuses by name**: after the endpoint is
/// dropped, a call on the block it registered is `EndpointGone`, and the block's
/// number still reads.
pub(crate) fn a_block_outlives_its_endpoint_and_refuses_by_name() {
    let major = crate::support::macos_major().expect("sw_vers names the macOS version");
    if major < 15 {
        crate::support::skip(BEFORE_15);
        return;
    }
    let (endpoint, blocks) = create_with(
        &crate::support::unique_name("tutti-core-midi-test-endpoint"),
        &instance(&crate::support::unique_name("tutti-core-midi")),
        &[(keys(), Some(KEYS))],
        false,
        |_, _| {},
    )
    .expect("macOS 15 creates the endpoint with non-static blocks");
    let block = &blocks[0];
    // CoreMIDI refuses a block's first change with `kMIDINotPermitted` until the
    // registration has settled, as it does `create_with`'s steps.
    attempts(
        Duration::from_secs(2),
        |e| e.raw_os_error() == Some(-10844),
        || block.set_name("before"),
    )
    .expect("a block is renamed");
    let number = block.number();
    drop(endpoint);
    assert_eq!(block.set_name("after"), Err(Error::EndpointGone));
    assert_eq!(block.set_enabled(false), Err(Error::EndpointGone));
    assert_eq!(
        block.reconfigure(
            Group::new(1).unwrap(),
            Direction::Input,
            None,
            UserInterfaceHint::Unknown
        ),
        Err(Error::EndpointGone)
    );
    assert_eq!(block.info().err(), Some(Error::EndpointGone));
    assert_eq!(block.number(), number);
}

/// **A sender taken before the endpoint is hidden and shown again still publishes on
/// its source** (`MIDIUMPMutableEndpoint.h`: `setEnabled:` adds the endpoint to or
/// removes it from the system-wide cache): the source's unique id is the same after,
/// and what the old sender publishes reaches a port connected to the source.
pub(crate) fn a_sender_still_publishes_after_the_endpoint_is_hidden_and_shown() {
    let Some((endpoint, _blocks, id)) = endpoint(|_, _| {}) else {
        return;
    };
    let before = listed(&id)
        .source_unique_id
        .expect("the endpoint has a source");
    let sender = endpoint.sender().expect("the endpoint reports its source");
    endpoint.set_enabled(false).expect("the endpoint is hidden");
    endpoint
        .set_enabled(true)
        .expect("the endpoint is published again");
    let after = listed(&id)
        .source_unique_id
        .expect("the endpoint has a source");
    assert_eq!(after, before, "the source keeps its unique id");
    let (tx, rx) = mpsc::channel();
    let _port = Input::connect(
        client(),
        "tutti-core-midi-test-in",
        Protocol::Midi2,
        &find_source(after).expect("the source is listed"),
        || (),
        move |(), _, ump| {
            let _ = tx.send(ump);
        },
    )
    .expect("an input port connected to the source");
    sender
        .send(HostTime::now(), &jr())
        .expect("the old sender still sends");
    while rx
        .recv_timeout(HANG_GUARD)
        .expect("the message published by the old sender arrives")
        != jr()
    {}
}

/// A second client is refused by name, and the clones of the first name the one
/// client: a process has one, which nothing disposes.
pub(crate) fn a_second_client_is_refused_by_name() {
    let first = client();
    assert_eq!(
        Client::new("tutti-core-midi-test second", |_| {}).err(),
        Some(Error::ClientExists)
    );
    let clone = first;
    assert_eq!(
        Client::new("tutti-core-midi-test third", |_| {}).err(),
        Some(Error::ClientExists),
        "a clone does not free the once"
    );
    assert_eq!(clone.panic_count(), first.panic_count());
}

/// Runs every case on the main thread, as `harness = false` does.
pub(crate) fn cases() {
    crate::support::main_thread_cases(crate::support::cases![
        an_endpoint_lists_the_blocks_it_was_created_with,
        the_block_numbers_listed_are_the_numbers_coremidi_lists,
        a_block_declaring_a_midi_ci_version_is_refused_by_name,
        a_42_character_instance_id_is_listed_intact,
        an_endpoint_receives_what_is_sent_to_its_destination,
        what_the_sender_publishes_reaches_a_port_connected_to_the_source,
        a_sender_on_another_thread_sees_the_endpoint_go_by_name,
        a_sender_outlives_its_endpoint_and_refuses_by_name,
        a_second_client_is_refused_by_name,
        a_sender_still_publishes_after_the_endpoint_is_hidden_and_shown,
        a_block_outlives_its_endpoint_and_refuses_by_name,
        a_virtual_sources_stamp_reaches_a_port_as_given,
        a_dropped_virtual_source_or_destination_leaves_the_listing,
        a_dropped_ump_endpoint_leaves_the_listing,
        a_dropped_virtual_destination_calls_back_no_more,
        a_dropped_input_port_calls_back_no_more,
        a_virtual_destination_receives_what_an_output_port_sends,
        an_event_list_past_65536_bytes_is_refused_and_the_port_still_sends,
        a_panic_through_the_real_block_ends_the_delivery,
        a_changed_non_static_block_reads_the_change_and_is_listed_as_registered,
    ]);
}
