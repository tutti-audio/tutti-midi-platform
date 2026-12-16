//! The cases, on macOS.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use tutti_core_midi::{
    BlockRefusal, Client, EndpointInfo, Error, FunctionBlock, HostTime, Input, Message,
    Notification, Operation, Output, RunLoop, UmpEndpoint, VirtualDestination, VirtualEndpoint,
    VirtualSource, endpoints, find_destination, find_source, flush_all_output,
};
use tutti_midi1::device_inquiry::{IdentityReply, SoftwareRevisionLevel};
use tutti_midi1::sysex::ManufacturerId;
use tutti_midi1::{U7, U14};
use tutti_rt_main_thread::MainThreadMarker;
use tutti_ump::function_block::{
    Count, Direction, GroupsSpanned, Info, Midi1Bandwidth, MidiCiVersion, UserInterfaceHint,
};
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::{ProductInstanceId, Protocol};
use tutti_ump::sysex8::MaxStreams;
use tutti_ump::{Group, Ump};
use tutti_units::Losses;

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

use crate::support::attempts;

/// What the process's client was told, in order: the receiving end of the channel its closure
/// sends into.
static NOTIFICATIONS: std::sync::OnceLock<std::sync::Mutex<mpsc::Receiver<Notification>>> =
    std::sync::OnceLock::new();

/// The process's client, made once: an endpoint is created on it. Its notifications arrive on a
/// thread of its own that runs the client's loop for the life of the process, as an app's do, and
/// reach [`NOTIFICATIONS`].
fn client() -> Client {
    static CLIENT: std::sync::OnceLock<Client> = std::sync::OnceLock::new();
    *CLIENT.get_or_init(|| {
        let (notifications, received) = mpsc::channel();
        NOTIFICATIONS
            .set(std::sync::Mutex::new(received))
            .expect("the client is made once");
        let (made, client) = mpsc::channel();
        std::thread::spawn(move || {
            let client = Client::new("tutti-core-midi-test", move |notification| {
                let _ = notifications.send(notification);
            });
            let run_loop = RunLoop::current();
            made.send(client).expect("the process waits");
            run_loop.run();
        });
        client
            .recv_timeout(HANG_GUARD)
            .expect("the client thread answers")
            .expect("CoreMIDI client")
    })
}

/// Repeats `call` for a bounded time while CoreMIDI refuses it with `kMIDINotPermitted`
/// (-10844), which it gives for a few milliseconds while other processes create
/// endpoints and posts no event to wait on. Any other error is returned at once.
fn not_permitted_wait<T>(call: impl FnMut() -> Result<T, Error>) -> Result<T, Error> {
    attempts(
        Duration::from_secs(2),
        |error: &Error| error.raw_os_error() == Some(-10844),
        call,
    )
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
    on_ump: impl FnMut(Message) + Send + 'static,
) -> Result<(VirtualEndpoint, Vec<FunctionBlock>), Error> {
    let retry = |error: &Error| error.raw_os_error() == Some(-10844);
    let endpoint = VirtualEndpoint::builder(main_thread(), client(), name, &identity())
        .protocol(Protocol::Midi2)
        .instance(instance)
        .create(on_ump)?;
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
    on_ump: impl FnMut(Message) + Send + 'static,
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

/// The non-commercial manufacturer id, Special ID `7D`, "reserved for non-commercial use
/// (e.g. schools, research, etc.)" (MIDI 1.0 Detailed Specification, Manufacturer IDs), which
/// the Device Identity carries as three bytes, a one-byte id first and two zero bytes after
/// it (M2-104 §7.1.3), with a family, model and revision whose bytes differ, so a swapped
/// byte shows.
fn identity() -> IdentityReply {
    let u7 = |byte| U7::new(byte).unwrap();
    IdentityReply {
        manufacturer: ManufacturerId::NON_COMMERCIAL,
        family_code: U14::from_msb_lsb(u7(2), u7(1)),
        family_member_code: U14::from_msb_lsb(u7(4), u7(3)),
        software_revision_level: SoftwareRevisionLevel::from([1, 2, 3, 4].map(u7)),
    }
}

/// A JR Timestamp of 0x1234 ticks (M2-104 §7.2.2.2: "The JR Timestamp message defines the time
/// of the following message(s)").
fn jr() -> Ump {
    Ump::masked([0x0020_1234, 0, 0, 0])
}

/// Creates the endpoint of the cases, without waiting for the manager to announce it, with its Product Instance Id, the longest one (42
/// characters, M2-104 §7.1.5): `Some` on
/// macOS 15 or later, where it must be created, and `None` before it, where it
/// must be refused by name. The name and the id are unique on the machine, so a
/// case never meets an endpoint of another case or of another test run.
fn endpoint_unannounced(
    on_ump: impl FnMut(Message) + Send + 'static,
) -> Option<(VirtualEndpoint, Vec<FunctionBlock>, String)> {
    let major = crate::support::macos_major().expect("sw_vers names the macOS version");
    let id = format!("{:x<42}", crate::support::unique_name("t"));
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

/// Waits for the manager's `UmpEndpointAdded` for the endpoint whose source and destination are
/// `endpoint`'s, and returns it. The manager's cache takes the endpoint a moment after it is
/// enabled, and a listing read before the announcement may not hold it.
fn announced(endpoint: &VirtualEndpoint) -> Notification {
    let source = endpoint.source().expect("the endpoint has a source").id();
    let notifications = NOTIFICATIONS
        .get()
        .expect("the client was made")
        .lock()
        .unwrap();
    loop {
        let notification = notifications
            .recv_timeout(HANG_GUARD)
            .expect("the manager announces the endpoint");
        if matches!(&notification, Notification::UmpEndpointAdded(added) if added.source == Some(source))
        {
            return notification;
        }
    }
}

/// [`endpoint_unannounced`], once the manager has announced the endpoint, so a listing holds it.
fn endpoint(
    on_ump: impl FnMut(Message) + Send + 'static,
) -> Option<(VirtualEndpoint, Vec<FunctionBlock>, String)> {
    let created = endpoint_unannounced(on_ump)?;
    announced(&created.0);
    Some(created)
}

/// The listed endpoint whose Product Instance Id is `id`. Finding it is the
/// check that CoreMIDI lists the id as it was given: an empty or cut id is not
/// found, and the longest one (42 characters) is listed intact.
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
/// carries the name, Device Identity and Product Instance Id it was created with
/// (§7.1.3, §7.1.5), the Product Instance Id at its longest, 42 bytes ("shall not be any longer
/// than 42 bytes", §7.1.5).
pub(crate) fn an_endpoint_lists_the_blocks_it_was_created_with() {
    let Some((endpoint, _blocks, id)) = endpoint(|_| {}) else {
        // Before macOS 15 the listing is refused by name too.
        assert_eq!(endpoints().err(), Some(Error::UmpEndpointUnsupported));
        return;
    };
    let ours = listed(&id);
    assert!(
        ours.name
            .as_deref()
            .is_some_and(|name| name.starts_with("tutti-core-midi-test-endpoint")),
        "the endpoint reads the name it was created with"
    );
    assert_eq!(ours.protocol, MaybeReserved::Value(Protocol::Midi2));
    assert!(
        ours.protocols
            .is_some_and(|offered| offered.contains(Protocol::Midi2)),
        "an endpoint created in the MIDI 2.0 Protocol supports it"
    );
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
    // The listing carries a block's registered direction from macOS 26 and reads 0 before
    // it (`endpoints`).
    let direction = |info: Info, registered: Direction| {
        let major = crate::support::macos_major().expect("sw_vers names the macOS version");
        if major >= 26 {
            assert_eq!(info.direction, MaybeReserved::Value(registered));
        } else {
            assert_eq!(info.direction, MaybeReserved::from_raw(0));
        }
    };
    let keys = named(KEYS);
    direction(keys, Direction::Bidirectional);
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
    direction(port, Direction::Input);
    assert_eq!(groups(port), (Some(5), Some(1)));
    assert_eq!(
        port.midi1,
        Some(MaybeReserved::Value(Midi1Bandwidth::Restricted))
    );
    assert_eq!(port.user_interface_hint, UserInterfaceHint::Sender);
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
        |_| {},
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

/// What an output port sends to the endpoint's destination reaches the callback
/// it was created with, as it does for a bare virtual destination (M2-104 §1.6.1: a
/// UMP Endpoint is a MIDI Endpoint, "a Device which is an original source of MIDI messages or
/// final consumer of MIDI messages"). CoreMIDI sends the endpoint
/// messages of its own first (MIDI-CI Discovery), so the callback is read until
/// the one sent arrives.
pub(crate) fn an_endpoint_receives_what_is_sent_to_its_destination() {
    let (tx, rx) = mpsc::channel();
    let Some((endpoint, _blocks, id)) = endpoint(move |message| {
        let _ = tx.send(message.ump);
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
    out.send(&destination, Protocol::Midi2, &[jr()])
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
    let Some((endpoint, _blocks, id)) = endpoint(|_| {}) else {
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
        move |(), message| {
            let _ = tx.send(message.ump);
        },
    )
    .expect("an input port connected to the source");
    endpoint
        .sender()
        .send_at(HostTime::now(), &jr())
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
    let (tx, rx) = mpsc::channel();
    let _port = Input::connect(
        client(),
        "tutti-core-midi-test-in",
        Protocol::Midi2,
        &source.endpoint(),
        || (),
        move |(), message| {
            let _ = tx.send(message);
        },
    )
    .expect("an input port connected to the source");
    let stamped = HostTime::now();
    for at in [stamped, HostTime::new(0)] {
        source
            .send_at(at, &jr())
            .expect("the source accepts the send");
        let message = rx
            .recv_timeout(HANG_GUARD)
            .expect("the message published on the source arrives");
        assert_eq!(
            message,
            Message {
                timestamp: at,
                ump: jr()
            }
        );
    }
}

/// A virtual destination `name` whose callback sends each message and its time on the
/// returned channel.
fn destination(name: &str) -> (VirtualDestination, mpsc::Receiver<Message>) {
    let (tx, rx) = mpsc::channel();
    let made = VirtualDestination::new(client(), name, Protocol::Midi2, move |message| {
        let _ = tx.send(message);
    })
    .expect("a virtual destination");
    (made, rx)
}

/// Sends on drop the id of the thread that dropped it: it proves a callback's captured
/// state is dropped, and where.
struct DropSignal(mpsc::Sender<std::thread::ThreadId>);

impl Drop for DropSignal {
    fn drop(&mut self) {
        let _ = self.0.send(std::thread::current().id());
    }
}

/// **A dropped virtual source and a dropped virtual destination are not found by their
/// ids** (`MIDIEndpointDispose`): each id, read while the endpoint lives, is
/// `kMIDIObjectNotFound` (-10842) from `MIDIObjectFindByUniqueID` once its drop returns.
pub(crate) fn a_dropped_virtual_source_or_destination_is_not_found_by_its_id() {
    let name = crate::support::unique_name("tutti-core-midi-test-gone");
    let source = VirtualSource::new(client(), &name, Protocol::Midi2).expect("a virtual source");
    let source_id = source.endpoint().id();
    let (made, _rx) = destination(&name);
    let destination_id = made.endpoint().id();
    drop(source);
    drop(made);
    let missing = Error::Os {
        operation: Operation::MIDIObjectFindByUniqueID,
        code: -10842,
    };
    assert_eq!(find_source(source_id).map(drop), Err(missing.clone()));
    assert_eq!(find_destination(destination_id).map(drop), Err(missing));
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
    let made = VirtualDestination::new(client(), &name, Protocol::Midi2, move |message| {
        let _signal = &signal;
        counted.fetch_add(1, Ordering::SeqCst);
        let _ = tx.send(message.ump);
    })
    .expect("a virtual destination");
    let listed = made.endpoint();
    let mut out = Output::new(client(), "tutti-core-midi-test-out").expect("an output port");
    out.send(&listed, Protocol::Midi2, &[jr()])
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
    let _ = out.send(&listed, Protocol::Midi2, &[jr()]);
    let (alive, alive_rx) = destination(&crate::support::unique_name("tutti-core-midi-test-alive"));
    out.send(&alive.endpoint(), Protocol::Midi2, &[jr()])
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
    let listed = source.endpoint();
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
        move |(), message| {
            let _signal = &signal;
            counted.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send(message.ump);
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
        move |(), message| {
            let _ = kept_tx.send(message.ump);
        },
    )
    .expect("a second input port connected to the source");
    source
        .send_at(HostTime::now(), &jr())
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
        .send_at(HostTime::now(), &jr())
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
    let (made, rx) = destination(&crate::support::unique_name(
        "tutti-core-midi-test-destination",
    ));
    let listed = made.endpoint();
    let mut out = Output::new(client(), "tutti-core-midi-test-out").expect("an output port");
    let at = HostTime::now();
    out.send_at(&listed, Protocol::Midi2, at, &[jr()])
        .expect("the destination accepts the list");
    assert_eq!(
        rx.recv_timeout(HANG_GUARD),
        Ok(Message {
            timestamp: at,
            ump: jr()
        })
    );
    out.send(&listed, Protocol::Midi2, &[jr()])
        .expect("the destination accepts the list");
    assert_eq!(
        rx.recv_timeout(HANG_GUARD),
        Ok(Message {
            timestamp: HostTime::new(0),
            ump: jr()
        })
    );
}

/// **A list past 65 536 bytes is refused by name and the port still sends**
/// (`MIDIEventListAdd`): 4 000 messages of distinct, ascending times are refused with
/// `EventListFull` before any call to CoreMIDI, and a list that fits arrives.
pub(crate) fn an_event_list_past_65536_bytes_is_refused_and_the_port_still_sends() {
    let (made, rx) = destination(&crate::support::unique_name(
        "tutti-core-midi-test-destination",
    ));
    let listed = made.endpoint();
    let mut out = Output::new(client(), "tutti-core-midi-test-out").expect("an output port");
    let now = HostTime::now().get();
    let note = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    let many: Vec<_> = (0..4_000)
        .map(|i| Message {
            timestamp: HostTime::new(now + i),
            ump: note,
        })
        .collect();
    assert_eq!(
        out.send_messages(&listed, Protocol::Midi2, &many),
        Err(Error::EventListFull)
    );
    out.send(&listed, Protocol::Midi2, &[jr()])
        .expect("a list that fits is sent");
    assert_eq!(
        rx.recv_timeout(HANG_GUARD).map(|message| message.ump),
        Ok(jr())
    );
}

/// **`Endpoint::flush_output` and `flush_all_output` reach `MIDIFlushOutput` and map its
/// result** (`MIDIServices.h`, `MIDIFlushOutput`): flushing a destination this process
/// created, and flushing every destination, both succeed. Whether a message scheduled for
/// a virtual destination is still pending when the flush runs is Core MIDI's scheduling,
/// which this test does not assert.
pub(crate) fn flush_output_and_flush_all_output_succeed() {
    let (destination, _rx) =
        destination(&crate::support::unique_name("tutti-core-midi-test-flushed"));
    assert_eq!(destination.endpoint().flush_output(), Ok(()));
    assert_eq!(flush_all_output(), Ok(()));
}

/// **A panic in a callback, through the block CoreMIDI calls, ends the delivery and
/// does not unwind into CoreMIDI** (`Fuse`): the first message reaches the callback,
/// which panics; the destination reads `panicked`, a second message reaches no callback
/// and the process runs on. The panicking message and the skipped one are two losses.
pub(crate) fn a_panic_through_the_real_block_ends_the_delivery() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&calls);
    let name = crate::support::unique_name("tutti-core-midi-test-panics");
    let made = VirtualDestination::new(client(), &name, Protocol::Midi2, move |_| {
        counted.fetch_add(1, Ordering::SeqCst);
        panic!("the callback failed");
    })
    .expect("a virtual destination");
    let listed = made.endpoint();
    let mut out = Output::new(client(), "tutti-core-midi-test-out").expect("an output port");
    out.send(&listed, Protocol::Midi2, &[jr()])
        .expect("the destination accepts the list");
    // The panic is contained by the block, which then returns to CoreMIDI: the state it
    // leaves is read, polling it, since the block's return is the event.
    let start = Instant::now();
    while !made.panicked() {
        assert!(start.elapsed() < HANG_GUARD, "the panic was never reported");
        std::thread::yield_now();
    }
    let (alive, alive_rx) = destination(&crate::support::unique_name("tutti-core-midi-test-alive"));
    out.send(&listed, Protocol::Midi2, &[jr()])
        .expect("the destination still accepts the list");
    out.send(&alive.endpoint(), Protocol::Midi2, &[jr()])
        .expect("the live destination accepts the list");
    alive_rx
        .recv_timeout(HANG_GUARD)
        .expect("the live destination receives");
    assert_eq!(calls.load(Ordering::SeqCst), 1, "no call after the panic");
    // The skipped message is counted when the block runs for it: polled, as above.
    let start = Instant::now();
    while made.losses() != Losses::lost(2) {
        assert!(
            start.elapsed() < HANG_GUARD,
            "the panicked and the skipped message were not both counted"
        );
        std::thread::yield_now();
    }
}

/// A sender on another thread sees the endpoint go by name: it sends until the
/// drop, every send after the drop returned is `EndpointGone`, and none is any other
/// error. (A send racing the dispose is excluded by the sender's lock; it cannot be
/// observed, since CoreMIDI accepts a send on a disposed reference silently.)
pub(crate) fn a_sender_on_another_thread_sees_the_endpoint_go_by_name() {
    use std::sync::atomic::AtomicBool;
    let Some((endpoint, _, _)) = endpoint(|_| {}) else {
        return;
    };
    let sender = endpoint.sender();
    let dropped = Arc::new(AtomicBool::new(false));
    let (started_tx, started_rx) = mpsc::channel();
    let (done_tx, done_rx) = mpsc::channel();
    let worker = {
        let dropped = Arc::clone(&dropped);
        std::thread::spawn(move || {
            let mut started = false;
            loop {
                let after_drop = dropped.load(Ordering::SeqCst);
                let sent = sender.send_at(HostTime::now(), &jr());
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
    let Some((endpoint, _, _)) = endpoint(|_| {}) else {
        return;
    };
    let sender = endpoint.sender();
    assert_eq!(sender.send_at(HostTime::now(), &jr()), Ok(()));
    drop(endpoint);
    assert_eq!(
        sender.send_at(HostTime::now(), &jr()),
        Err(Error::EndpointGone)
    );
    assert_eq!(sender.losses(), Losses::ZERO);
}

/// **A change made to a non-static block reads back from the block** (M2-104 §7.1.8
/// for the fields): after `reconfigure` (first Group, direction, MIDI 1.0 field, UI
/// hint) `FunctionBlock::info` carries what was written, and after `set_enabled(false)`
/// its `active` is false; the Groups spanned and the SysEx 8 streams, which `reconfigure`
/// does not change, stay what `info` read before. A handle's `number` is the number
/// `info` reads, before and after, and the two blocks' numbers differ.
pub(crate) fn a_changed_non_static_block_reads_back_what_was_written() {
    let major = crate::support::macos_major().expect("sw_vers names the macOS version");
    if major < 15 {
        crate::support::skip(BEFORE_15);
        return;
    }
    let (endpoint, blocks) = create_with(
        &crate::support::unique_name("tutti-core-midi-test-endpoint"),
        &instance(&crate::support::unique_name("tutti-core-midi")),
        &[(keys(), Some(KEYS)), (port(), Some(PORT))],
        false,
        |_| {},
    )
    .expect("macOS 15 creates the endpoint with non-static blocks");
    let keys_before = blocks[0].info().expect("the block reads").info;
    let port_before = blocks[1].info().expect("the block reads").info;
    assert_eq!(
        [keys_before.number.value(), port_before.number.value()],
        [Some(blocks[0].number()), Some(blocks[1].number())]
    );
    assert_ne!(blocks[0].number(), blocks[1].number());

    not_permitted_wait(|| {
        blocks[0].reconfigure(
            Group::new(3).unwrap(),
            Direction::Output,
            Some(Midi1Bandwidth::Unrestricted),
            UserInterfaceHint::Receiver,
        )
    })
    .expect("a non-static block is reconfigured");
    not_permitted_wait(|| blocks[1].set_enabled(false)).expect("a non-static block is disabled");

    let keys_after = blocks[0].info().expect("the block reads").info;
    assert_eq!(
        keys_after.first_group,
        MaybeReserved::Value(Group::new(3).unwrap())
    );
    assert_eq!(
        keys_after.direction,
        MaybeReserved::Value(Direction::Output)
    );
    assert_eq!(
        keys_after.midi1,
        Some(MaybeReserved::Value(Midi1Bandwidth::Unrestricted))
    );
    assert_eq!(keys_after.user_interface_hint, UserInterfaceHint::Receiver);
    assert_eq!(keys_after.groups_spanned, keys_before.groups_spanned);
    assert_eq!(
        keys_after.max_sysex8_streams,
        keys_before.max_sysex8_streams
    );
    assert_eq!(keys_after.number, keys_before.number);
    assert_eq!(blocks[0].number(), keys_before.number.value().unwrap());

    let port_after = blocks[1].info().expect("the block reads").info;
    assert!(!port_after.active);
    assert_eq!(port_after.groups_spanned, port_before.groups_spanned);
    assert_eq!(
        port_after.max_sysex8_streams,
        port_before.max_sysex8_streams
    );
    assert_eq!(port_after.number, port_before.number);
    assert_eq!(blocks[1].number(), port_before.number.value().unwrap());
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
        |_| {},
    )
    .expect("macOS 15 creates the endpoint with non-static blocks");
    let block = &blocks[0];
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

/// **A sender follows the endpoint's visibility** (`MIDIUMPMutableEndpoint.h`: `setEnabled:`
/// adds the endpoint to or removes it from the system-wide cache, and the header does not say the
/// source survives): a send while the endpoint is hidden is `EndpointHidden` and reaches no source,
/// whether the sender was taken before the hide or while hidden, and after the endpoint is shown
/// again the same senders publish.
pub(crate) fn a_sender_is_refused_while_the_endpoint_is_hidden_and_publishes_when_shown() {
    let Some((endpoint, _blocks, _id)) = endpoint(|_| {}) else {
        return;
    };
    let before = endpoint.sender();
    assert_eq!(before.send_at(HostTime::now(), &jr()), Ok(()));
    not_permitted_wait(|| endpoint.set_enabled(false)).expect("the endpoint is hidden");
    let while_hidden = endpoint.sender();
    for sender in [&before, &while_hidden] {
        assert_eq!(
            sender.send_at(HostTime::now(), &jr()),
            Err(Error::EndpointHidden)
        );
    }
    not_permitted_wait(|| endpoint.set_enabled(true)).expect("the endpoint is published again");
    for sender in [&before, &while_hidden] {
        assert_eq!(sender.send_at(HostTime::now(), &jr()), Ok(()));
    }
    drop(endpoint);
    assert_eq!(
        before.send_at(HostTime::now(), &jr()),
        Err(Error::EndpointGone)
    );
}

/// A sender taken before the endpoint is first enabled is refused by name until it is.
pub(crate) fn a_sender_of_an_endpoint_never_enabled_is_refused_by_name() {
    let major = crate::support::macos_major().expect("sw_vers names the macOS version");
    if major < 15 {
        crate::support::skip(BEFORE_15);
        return;
    }
    let endpoint = VirtualEndpoint::builder(
        main_thread(),
        client(),
        &crate::support::unique_name("tutti-core-midi-test-endpoint"),
        &identity(),
    )
    .create(|_| {})
    .expect("macOS 15 creates the endpoint");
    let sender = endpoint.sender();
    assert_eq!(
        sender.send_at(HostTime::now(), &jr()),
        Err(Error::EndpointHidden)
    );
    not_permitted_wait(|| endpoint.set_enabled(true)).expect("the endpoint is published");
    assert_eq!(sender.send_at(HostTime::now(), &jr()), Ok(()));
}

/// **The UMP Endpoint manager announces an endpoint as it is published and as it goes**
/// (`MIDIUMPEndpointManager.h`: `MIDIUMPEndpointWasAddedNotification` and
/// `MIDIUMPEndpointWasRemovedNotification`): the closure of the client is told of the endpoint
/// by the ids of its source and destination once it is enabled, and of a removed endpoint once
/// it is dropped.
pub(crate) fn the_client_is_told_of_a_ump_endpoint_published_and_removed() {
    let Some((endpoint, _blocks, _id)) = endpoint_unannounced(|_| {}) else {
        return;
    };
    let source = endpoint.source().expect("the endpoint has a source").id();
    let destination = endpoint
        .destination()
        .expect("the endpoint has a destination")
        .id();
    assert_eq!(
        announced(&endpoint),
        Notification::UmpEndpointAdded(UmpEndpoint {
            source: Some(source),
            destination: Some(destination),
        })
    );
    drop(endpoint);
    let notifications = NOTIFICATIONS
        .get()
        .expect("the client was made")
        .lock()
        .unwrap();
    while !matches!(
        notifications
            .recv_timeout(HANG_GUARD)
            .expect("the manager announces the removal"),
        Notification::UmpEndpointRemoved(_)
    ) {}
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

/// **The endpoint's own source and destination are the listed ones**: the unique ids read from the
/// endpoint's `MIDISource` and `MIDIDestination` are the `source_unique_id` and `destination_unique_id`
/// CoreMIDI lists for it, they are found as a source and a destination by those ids, and the source is
/// the one the sender publishes on.
pub(crate) fn the_endpoints_source_and_destination_are_the_listed_ones() {
    let Some((endpoint, _blocks, id)) = endpoint(|_| {}) else {
        return;
    };
    let listing = listed(&id);
    let source = endpoint.source().expect("the endpoint has a source");
    let destination = endpoint
        .destination()
        .expect("the endpoint has a destination");
    assert_eq!(Some(source.id()), listing.source_unique_id);
    assert_eq!(Some(destination.id()), listing.destination_unique_id);
    assert_ne!(source.id(), destination.id());
    assert_eq!(
        find_source(source.id()).expect("the source is found by its id"),
        source
    );
    assert_eq!(
        find_destination(destination.id()).expect("the destination is found by its id"),
        destination
    );
    // What the sender publishes arrives at a port connected to this source.
    let (tx, rx) = mpsc::channel();
    let _port = Input::connect(
        client(),
        "tutti-core-midi-test-in",
        Protocol::Midi2,
        &source,
        || (),
        move |(), message| {
            let _ = tx.send(message.ump);
        },
    )
    .expect("an input port connected to the source");
    endpoint
        .sender()
        .send_at(HostTime::now(), &jr())
        .expect("the source accepts the send");
    while rx
        .recv_timeout(HANG_GUARD)
        .expect("the message published on the source arrives")
        != jr()
    {}
}

/// Runs every case on the main thread, as `harness = false` does.
pub(crate) fn cases() {
    crate::support::main_thread_cases(crate::support::cases![
        an_endpoint_lists_the_blocks_it_was_created_with,
        a_block_declaring_a_midi_ci_version_is_refused_by_name,
        an_endpoint_receives_what_is_sent_to_its_destination,
        what_the_sender_publishes_reaches_a_port_connected_to_the_source,
        the_endpoints_source_and_destination_are_the_listed_ones,
        a_sender_on_another_thread_sees_the_endpoint_go_by_name,
        a_sender_outlives_its_endpoint_and_refuses_by_name,
        a_second_client_is_refused_by_name,
        the_client_is_told_of_a_ump_endpoint_published_and_removed,
        a_sender_is_refused_while_the_endpoint_is_hidden_and_publishes_when_shown,
        a_sender_of_an_endpoint_never_enabled_is_refused_by_name,
        a_block_outlives_its_endpoint_and_refuses_by_name,
        a_virtual_sources_stamp_reaches_a_port_as_given,
        a_dropped_virtual_source_or_destination_is_not_found_by_its_id,
        a_dropped_virtual_destination_calls_back_no_more,
        a_dropped_input_port_calls_back_no_more,
        a_virtual_destination_receives_what_an_output_port_sends,
        an_event_list_past_65536_bytes_is_refused_and_the_port_still_sends,
        flush_output_and_flush_all_output_succeed,
        a_panic_through_the_real_block_ends_the_delivery,
        a_changed_non_static_block_reads_back_what_was_written,
    ]);
}
