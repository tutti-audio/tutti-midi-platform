//! A virtual device against the service: a connection of a second session is the peer that
//! another app would be.

use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, channel};

use crate::deadline::Deadline;
use tutti_midi_services::{
    Connection, Endpoint, EndpointDeviceMonitor, MidiEndpointDeviceInformationFilters,
    Notification, Session, VirtualDevice, VirtualDeviceCreationConfig, endpoints,
    ensure_service_available,
};
use tutti_ump::discovery::{Capabilities, Protocols};
use tutti_ump::function_block::{
    Builder, Direction, GroupRange, GroupsSpanned, Info, Midi1Bandwidth, UserInterfaceHint,
};
use tutti_ump::midi1::U14;
use tutti_ump::midi1::device_inquiry::{IdentityReply, SoftwareRevisionLevel};
use tutti_ump::midi1::sysex::ManufacturerId;
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::{
    BlockFilter, BlockSelect, EndpointName, FunctionBlockDiscovery, FunctionBlockName,
    ProductInstanceId, Protocol, Stream,
};
use tutti_ump::{Group, Message, Ump, discovery};

const FILTERS: MidiEndpointDeviceInformationFilters =
    MidiEndpointDeviceInformationFilters::AllStandardEndpoints;

/// An endpoint named `name` with an output over two Groups and a MIDI 1.0 port.
fn declared(name: &str) -> discovery::Endpoint {
    let group = |number| Group::new(number).unwrap();
    let output = GroupRange::new(group(1), GroupsSpanned::new(2).unwrap()).unwrap();
    let identity = IdentityReply {
        // The id for non-commercial use.
        manufacturer: ManufacturerId::new([0x7D, 0, 0]).unwrap(),
        family_code: U14::from_le_bytes([1, 2]).unwrap(),
        family_member_code: U14::from_le_bytes([3, 4]).unwrap(),
        software_revision_level: SoftwareRevisionLevel::from_bytes([5, 6, 7, 8]).unwrap(),
    };
    discovery::Endpoint::builder(Capabilities::new(Protocols::Both), Protocol::Midi2)
        .name(EndpointName::new(name).unwrap())
        .identity(identity)
        .product_instance_id(ProductInstanceId::new(name).unwrap())
        .static_function_blocks()
        .block(
            Builder::new(Direction::Output, output)
                .user_interface_hint(UserInterfaceHint::Sender)
                .name(FunctionBlockName::new("Out").unwrap()),
        )
        .block(
            Builder::midi1_port(
                Direction::Bidirectional,
                group(4),
                Midi1Bandwidth::Unrestricted,
            )
            .user_interface_hint(UserInterfaceHint::Both)
            .name(FunctionBlockName::new("Both").unwrap()),
        )
        .build()
        .unwrap()
}

/// A virtual device with a name of its own, and what other apps sent to it.
struct Created {
    declared: discovery::Endpoint,
    received: Receiver<Ump>,
    device: VirtualDevice,
    _session: Session,
}

fn create(test: &str) -> Created {
    ensure_service_available().expect("the MIDI service is available");
    let declared = declared(&format!("tutti-{}-{test}", std::process::id()));
    let session = Session::create("tutti virtual device").expect("a session");
    let (tx, received) = channel();
    let config = VirtualDeviceCreationConfig {
        endpoint: &declared,
        description: "A test device",
        manufacturer: "tutti",
    };
    let device = session
        .create_virtual_device(&config, move |message| {
            // The test may have ended: a send to a dropped receiver is the end.
            let _ = tx.send(message.expect("a message that can be read").ump);
        })
        .expect("the service creates the device");
    Created {
        declared,
        received,
        device,
        _session: session,
    }
}

/// The endpoint that other apps see, once its discovery is complete.
fn listed(created: &Created) -> (Endpoint, EndpointDeviceMonitor, Receiver<Notification>) {
    let name = created.declared.name().unwrap().as_str();
    let (tx, changes) = channel();
    let monitor = EndpointDeviceMonitor::start(FILTERS, move |change| {
        let _ = tx.send(change.expect("a change that can be read"));
    })
    .expect("the monitor starts");
    let deadline = Deadline::start();
    let mut seen = Vec::new();
    loop {
        let change = deadline
            .recv(&changes)
            .unwrap_or_else(|e| panic!("{name} is never listed among {seen:?}: {e}"));
        match change {
            Notification::Added(endpoint) | Notification::Updated(endpoint)
                if endpoint.name == name
                    && endpoint
                        .info
                        .as_ref()
                        .is_ok_and(|info| info.discovery_complete) =>
            {
                return (endpoint, monitor, changes);
            }
            change => seen.push(change),
        }
    }
}

/// Another app's connection to `endpoint`, and what arrives on it.
fn connect(session: &Session, endpoint: &Endpoint) -> (Connection, Receiver<Ump>) {
    let (tx, arrived) = channel();
    let connection = session
        .connect(&endpoint.id, move |message| {
            let _ = tx.send(message.expect("a message that can be read").ump);
        })
        .expect("a connection to the virtual device");
    (connection, arrived)
}

/// The messages of `sent` that arrive, in the order they do. The service sends some of its own.
fn receive(arrived: &Receiver<Ump>, sent: &[Ump]) -> Vec<Ump> {
    let deadline = Deadline::start();
    let mut received = Vec::new();
    while received.len() < sent.len() {
        let ump = deadline
            .recv(arrived)
            .unwrap_or_else(|e| panic!("{} of {} arrived: {e}", received.len(), sent.len()));
        if sent.contains(&ump) {
            received.push(ump);
        }
    }
    received
}

/// **The service lists the device once, with what it declares.**
#[test]
fn a_virtual_device_is_listed_once_as_declared() {
    let created = create("listed");
    let (endpoint, _monitor, _changes) = listed(&created);
    let name = &endpoint.name;
    let all = endpoints(FILTERS).expect("the service lists its endpoints");
    assert_eq!(all.iter().filter(|e| e.name == *name).count(), 1, "{all:?}");

    let info = endpoint.info.expect("the declaration can be read");
    assert_eq!(info.info, created.declared.endpoint_info());
    assert_eq!(info.identity.as_ref(), created.declared.identity());
    assert_eq!(
        info.product_instance_id.as_ref(),
        created.declared.product_instance_id()
    );
    let blocks: Vec<_> = created.declared.function_block_infos().collect();
    assert_eq!(info.blocks, blocks);
    created.device.close().expect("the device closes");
}

/// **The service answers another app's Function Block Discovery with the blocks as declared**
/// (M2-104 §7.1.7 to §7.1.9).
#[test]
fn another_app_discovers_the_function_blocks_as_declared() {
    let created = create("blocks");
    let (endpoint, _monitor, _changes) = listed(&created);
    let session = Session::create("tutti peer").expect("a session");
    let (connection, arrived) = connect(&session, &endpoint);
    let ask = Stream::FunctionBlockDiscovery(FunctionBlockDiscovery {
        block: MaybeReserved::Value(BlockSelect::All),
        filter: BlockFilter::ALL,
    });
    connection.send(&ask.into()).expect("the service takes it");

    let declared: Vec<_> = created.declared.function_block_infos().collect();
    let deadline = Deadline::start();
    let mut infos: BTreeMap<u8, Info> = BTreeMap::new();
    let mut names: BTreeMap<u8, String> = BTreeMap::new();
    while infos.len() < declared.len() || names.len() < declared.len() {
        let ump = deadline
            .recv(&arrived)
            .unwrap_or_else(|e| panic!("only {infos:?} and {names:?} arrived: {e}"));
        match ump.decode() {
            Ok(Message::Stream(Stream::FunctionBlockInfo(info))) => {
                infos.insert(info.number.value().unwrap().get(), info);
            }
            Ok(Message::Stream(Stream::FunctionBlockName(packet))) => {
                let text = packet.bytes.iter().copied().take_while(|byte| *byte != 0);
                let text = String::from_utf8(text.collect()).unwrap();
                names.insert(packet.block.value().unwrap().get(), text);
            }
            _ => {}
        }
    }
    for (number, block) in (0..).zip(&declared) {
        assert_eq!(infos.get(&number), Some(&block.info), "block {number}");
        assert_eq!(names.get(&number), block.name.as_ref(), "block {number}");
    }
}

/// **Messages arrive unchanged and in order, both ways.**
#[test]
fn messages_cross_a_virtual_device_both_ways() {
    let created = create("messages");
    let (endpoint, _monitor, _changes) = listed(&created);
    let session = Session::create("tutti peer").expect("a session");
    let (connection, arrived) = connect(&session, &endpoint);
    // MIDI 2.0 Note On messages in the Group of the port, each with its own note and velocity.
    let notes: Vec<Ump> = (0..16)
        .map(|note| Ump::masked([0x4490_0000 | (note << 8), 0xC000_0000 | (note << 16), 0, 0]))
        .collect();
    connection.send_all(&notes).expect("the service takes them");
    assert_eq!(receive(&created.received, &notes), notes);
    let device = created.device.connection();
    device.send_all(&notes).expect("the service takes them");
    assert_eq!(receive(&arrived, &notes), notes);
}

/// Waits until the service reports that `endpoint` left.
fn wait_until_removed(endpoint: &Endpoint, changes: &Receiver<Notification>) {
    let deadline = Deadline::start();
    loop {
        let change = deadline
            .recv(changes)
            .unwrap_or_else(|e| panic!("{} is never removed: {e}", endpoint.name));
        if matches!(change, Notification::Removed(id) if id.eq_ignore_ascii_case(&endpoint.id)) {
            return;
        }
    }
}

/// **A closed device leaves the service's list, and another can be created after it.**
#[test]
fn closing_a_virtual_device_removes_it() {
    for test in ["first", "second"] {
        let created = create(test);
        let (endpoint, _monitor, changes) = listed(&created);
        created.device.close().expect("the device closes");
        wait_until_removed(&endpoint, &changes);
    }
}

/// **A dropped device leaves the service's list, while its session goes on.**
#[test]
fn dropping_a_virtual_device_removes_it() {
    let created = create("dropped");
    let (endpoint, _monitor, changes) = listed(&created);
    let Created {
        device,
        _session: session,
        ..
    } = created;
    drop(device);
    wait_until_removed(&endpoint, &changes);
    drop(session);
}
