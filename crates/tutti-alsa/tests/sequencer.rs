//! A legacy client and a UMP client through the kernel's sequencer.
//!
//! What a legacy client sends reaches a UMP client as the UMP packet the kernel translates it
//! to, and what a UMP client sends reaches a legacy client as the event the kernel translates
//! it to. The expected words are written out from the UMP specification (M2-104 section 7.3 for
//! the MIDI 1.0 Channel Voice Messages, 7.6 for the System Common and System Real Time
//! Messages, Table 17, and 7.7 for System Exclusive 7), and the expected messages from MIDI 1.0
//! (Table I): neither is taken from what the crate computes.
//!
//! A machine has one sequencer, and its tables are small: 64 numbers for the clients of all
//! processes, 32 queues, and a FIFO of 200 events for a client that reads the announce port.
//! The suite cannot build a sequencer of its own, so each test keeps [`the_sequencer`] to
//! itself, and depends on other processes' clients only for leaving it some of each. A test
//! finds its clients and ports by the numbers it was given, never by name.
//!
//! The suite needs `snd-seq` loaded and `/dev/snd/seq` open to the user, and kernel 6.5 or
//! newer for the UMP client (`snd-ump`): run it with `--features sequencer-tests`.
#![cfg(all(target_os = "linux", feature = "sequencer-tests"))]

use std::fs::File;
use std::time::Duration;

use rustix::event::{PollFd, PollFlags, Timespec, poll};

use tutti_alsa::{
    Address, Client, ClientId, Event, LegacyEvent, MidiVersion, Notification, PortCaps, PortId,
    PortInfo, PortType, Queue,
};
use tutti_midi1::channel_voice::{Message as Voice, NoteNumber};
use tutti_midi1::control_change::ControllerNumber;
use tutti_midi1::system::{self, Common, QuarterFrame, RealTime};
use tutti_midi1::{MidiChannel, U7, U14};
use tutti_ump::discovery::{Capabilities, Endpoint, Protocols};
use tutti_ump::function_block::{
    Builder, Direction, GroupRange, GroupsSpanned, MidiCiVersion, UserInterfaceHint,
};
use tutti_ump::stream::{EndpointName, FunctionBlockName, Protocol};
use tutti_ump::{Group, Ump};

/// A bound that only guards a hang: the kernel delivers a direct event before the send returns.
const HANG_GUARD: Duration = Duration::from_secs(10);

/// The machine's sequencer, for one test at a time until the file drops: a lock on `/dev/snd`,
/// the directory of its device node, so that it is one lock for every thread (`cargo test`),
/// every process (nextest) and every checkout, and takes no file of its own. Tests running
/// together would share the client numbers, the queues (one test takes them all) and, through the
/// announce port, each other's notices.
fn the_sequencer() -> File {
    let file = File::open("/dev/snd").expect("/dev/snd");
    file.lock().expect("the lock");
    file
}

/// A client name no other test or process uses.
fn unique(role: &str) -> String {
    format!("tutti-alsa-{role}-{}", std::process::id())
}

/// Blocks until a descriptor of `client` is ready with `POLLIN` (`true`) or `HANG_GUARD` passes
/// (`false`).
fn wait_input(client: &Client) -> bool {
    let mut polls = client.poll_descriptors().expect("the descriptors");
    let timeout = i32::try_from(HANG_GUARD.as_millis()).expect("a timeout in milliseconds");
    loop {
        // SAFETY: `polls` is a live array of `polls.len()` `pollfd`s.
        let ready = unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, timeout) };
        if ready > 0 {
            let revents = client
                .poll_descriptors_revents(&mut polls)
                .expect("the returned events");
            assert_ne!(
                revents & libc::POLLIN as u16,
                0,
                "ready with no POLLIN: {revents:#x}"
            );
            return true;
        }
        if ready == 0 {
            return false;
        }
        let error = std::io::Error::last_os_error();
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::Interrupted,
            "poll: {error}"
        );
    }
}

/// The name `looker` finds for client `id` (`snd_seq_query_next_client`).
fn listed_client_name(looker: &Client, id: ClientId) -> Option<String> {
    looker
        .clients()
        .expect("the client query")
        .map(|client| client.expect("a client"))
        .find(|client| client.id == id)
        .map(|client| client.name)
}

/// The ports `looker` finds for client `id` (`snd_seq_query_next_port`).
fn listed_ports(looker: &Client, id: ClientId) -> Vec<PortInfo> {
    looker
        .ports(id)
        .expect("the port query")
        .map(|port| port.expect("a port"))
        .collect()
}

/// A legacy client whose port a UMP client reads, and the UMP client.
struct Pair {
    legacy: Client,
    legacy_port: PortId,
    ump: Client,
    ump_port: PortId,
}

impl Pair {
    /// A legacy sender subscribed to by a UMP client that is delivered `version`, and a UMP
    /// sender subscribed to by the legacy client.
    fn new(test: &str, version: MidiVersion) -> Self {
        let legacy =
            Client::open_legacy(&unique(&format!("{test}-legacy"))).expect("legacy client");
        let ump = Client::open(&unique(&format!("{test}-ump")), version).expect("UMP client");
        let kind = PortType::MIDI_GENERIC | PortType::APPLICATION;
        let duplex = PortCaps::READ | PortCaps::WRITE | PortCaps::SUBS_READ | PortCaps::SUBS_WRITE;
        let legacy_port = legacy
            .open_port("legacy", duplex, kind)
            .expect("legacy port");
        let ump_port = ump.open_port("ump", duplex, kind).expect("UMP port");
        let legacy_address = Address::new(legacy.id(), legacy_port);
        let ump_address = Address::new(ump.id(), ump_port);
        // Each side subscribes to the other's port: one subscription each way.
        ump.connect_from(ump_port, legacy_address)
            .expect("UMP reads legacy");
        legacy
            .connect_from(legacy_port, ump_address)
            .expect("legacy reads UMP");
        Self {
            legacy,
            legacy_port,
            ump,
            ump_port,
        }
    }

    fn legacy_address(&self) -> Address {
        Address::new(self.legacy.id(), self.legacy_port)
    }

    fn ump_address(&self) -> Address {
        Address::new(self.ump.id(), self.ump_port)
    }

    /// The UMP packet the UMP client reads next. It waits only once a read finds the client
    /// empty: a read takes everything the kernel had, which alsa-lib holds.
    fn next_ump(&self) -> Ump {
        loop {
            match self.ump.read_event().expect("a read") {
                Some(Event::Ump { ump, .. }) => return ump,
                Some(_) => {}
                None => assert!(wait_input(&self.ump), "no event reached the UMP client"),
            }
        }
    }

    /// The legacy event the legacy client reads next, as [`next_ump`](Self::next_ump) waits.
    fn next_legacy(&self) -> LegacyEvent {
        loop {
            match self.legacy.read_legacy_event().expect("a read") {
                Some(LegacyEvent::Notification { .. } | LegacyEvent::Other { .. }) => {}
                Some(event) => return event,
                None => assert!(
                    wait_input(&self.legacy),
                    "no event reached the legacy client"
                ),
            }
        }
    }
}

fn channel(n: u8) -> MidiChannel {
    MidiChannel::new(n).unwrap()
}
fn u7(n: u8) -> U7 {
    U7::new(n).unwrap()
}
fn key(n: u8) -> NoteNumber {
    NoteNumber::new(n).unwrap()
}

/// The channel voice messages with the MIDI 1.0 bytes of Table II and the UMP words of M2-104
/// 7.3: message type 2, group 0, then the status, data 1 and data 2 bytes (Figures 36 and 37), a
/// two-byte message with a zero fourth byte.
fn voice_rows() -> Vec<(u8, Voice, u32)> {
    vec![
        (
            3,
            Voice::NoteOn {
                note: key(60),
                velocity: u7(100),
            },
            0x2093_3C64,
        ),
        (
            15,
            Voice::NoteOff {
                note: key(127),
                velocity: u7(64),
            },
            0x208F_7F40,
        ),
        (
            0,
            Voice::PolyphonicKeyPressure {
                note: key(1),
                pressure: u7(33),
            },
            0x20A0_0121,
        ),
        (
            9,
            Voice::ControlChange {
                controller: ControllerNumber::new(7).unwrap(),
                value: u7(99),
            },
            0x20B9_0763,
        ),
        (2, Voice::ProgramChange(u7(127)), 0x20C2_7F00),
        (5, Voice::ChannelPressure(u7(12)), 0x20D5_0C00),
        // The wheel at rest, 0x2000: data bytes `00 40`.
        (1, Voice::PitchBend(U14::CENTER), 0x20E1_0040),
        (1, Voice::PitchBend(U14::new(0x0123).unwrap()), 0x20E1_2302),
        (1, Voice::PitchBend(U14::MAX), 0x20E1_7F7F),
    ]
}

/// The system messages with the UMP words of M2-104 7.6, Table 17: message type 1, group 0, the
/// status, then the data bytes, the unused ones zero.
fn system_rows() -> Vec<(system::Message, u32)> {
    vec![
        (
            system::Message::Common(Common::QuarterFrame(QuarterFrame::from_data(u7(0x35)))),
            0x10F1_3500,
        ),
        (
            system::Message::Common(Common::SongPositionPointer(U14::new(0x0123).unwrap())),
            0x10F2_2302,
        ),
        (
            system::Message::Common(Common::SongSelect(u7(5))),
            0x10F3_0500,
        ),
        (system::Message::Common(Common::TuneRequest), 0x10F6_0000),
        (
            system::Message::RealTime(RealTime::TimingClock),
            0x10F8_0000,
        ),
        (system::Message::RealTime(RealTime::Start), 0x10FA_0000),
        (system::Message::RealTime(RealTime::Continue), 0x10FB_0000),
        (system::Message::RealTime(RealTime::Stop), 0x10FC_0000),
        (
            system::Message::RealTime(RealTime::ActiveSensing),
            0x10FE_0000,
        ),
        (system::Message::RealTime(RealTime::Reset), 0x10FF_0000),
    ]
}

/// A channel voice message a legacy client sends is the type 2 packet of 7.3 at a UMP client
/// that asks for MIDI 1.0.
#[test]
fn a_legacy_channel_voice_message_is_a_midi_1_ump_packet() {
    let _sequencer = the_sequencer();
    let pair = Pair::new("voice", MidiVersion::Midi1);
    for (n, message, word) in voice_rows() {
        pair.legacy
            .send_channel_voice(pair.legacy_port, channel(n), &message)
            .expect("a send");
        assert_eq!(pair.next_ump().words(), [word], "{message:?}");
    }
}

/// A read takes every event the kernel holds into alsa-lib's buffer, so with one of two read the
/// descriptor shows nothing while the other is still to be read.
#[test]
fn an_input_descriptor_does_not_show_what_alsa_lib_already_holds() {
    let _sequencer = the_sequencer();
    let pair = Pair::new("buffered", MidiVersion::Midi1);
    // The kernel's notices of the new subscriptions are read first.
    while pair.ump.read_event().expect("a read").is_some() {}
    for note in [60, 61] {
        pair.legacy
            .send_channel_voice(
                pair.legacy_port,
                channel(0),
                &Voice::NoteOn {
                    note: key(note),
                    velocity: u7(100),
                },
            )
            .expect("a send");
    }
    pair.next_ump();
    let descriptors = pair.ump.input_descriptors().expect("the descriptors");
    let mut polls: Vec<_> = descriptors
        .iter()
        .map(|fd| PollFd::new(fd, PollFlags::IN))
        .collect();
    let now = Timespec::try_from(Duration::ZERO).expect("a timeout");
    assert_eq!(poll(&mut polls, Some(&now)).expect("poll"), 0);
    assert!(
        pair.ump.read_event().expect("a read").is_some(),
        "the second event is buffered"
    );
}

/// A descriptor of `input_descriptors` is readable once a peer has sent, and not before.
#[test]
fn an_input_descriptor_is_readable_when_a_peer_sends() {
    let _sequencer = the_sequencer();
    let pair = Pair::new("readable", MidiVersion::Midi1);
    let ready = |client: &Client, timeout: Duration| {
        let descriptors = client.input_descriptors().expect("the descriptors");
        assert!(!descriptors.is_empty(), "no descriptor");
        let mut polls: Vec<_> = descriptors
            .iter()
            .map(|fd| PollFd::new(fd, PollFlags::IN))
            .collect();
        let timeout = Timespec::try_from(timeout).expect("a timeout");
        poll(&mut polls, Some(&timeout)).expect("poll") > 0
            && polls.iter().any(|p| p.revents().contains(PollFlags::IN))
    };
    // The kernel's notices of the new subscriptions are read first.
    while pair.ump.read_event().expect("a read").is_some() {}
    assert!(!ready(&pair.ump, Duration::ZERO), "readable before a send");
    pair.legacy
        .send_channel_voice(
            pair.legacy_port,
            channel(0),
            &Voice::NoteOn {
                note: key(60),
                velocity: u7(100),
            },
        )
        .expect("a send");
    assert!(ready(&pair.ump, HANG_GUARD), "not readable after a send");
}

/// A system message a legacy client sends is the type 1 packet of 7.6.
#[test]
fn a_legacy_system_message_is_a_system_ump_packet() {
    let _sequencer = the_sequencer();
    let pair = Pair::new("system", MidiVersion::Midi1);
    for (message, word) in system_rows() {
        pair.legacy
            .send_system(pair.legacy_port, &message)
            .expect("a send");
        assert_eq!(pair.next_ump().words(), [word], "{message:?}");
    }
}

/// A System Exclusive message a legacy client sends is one System Exclusive 7 packet of M2-104
/// 7.7: type 3, group 0, status 0 (complete in one packet), the count of data bytes, then the
/// bytes, the `0xF0` and `0xF7` not among them.
#[test]
fn a_legacy_sysex_message_is_a_sysex7_ump_packet() {
    let _sequencer = the_sequencer();
    let pair = Pair::new("sysex", MidiVersion::Midi1);
    let payload = [0x7E, 0x7F, 0x09, 0x01].map(u7);
    pair.legacy
        .send_sysex(pair.legacy_port, &payload)
        .expect("a send");
    assert_eq!(pair.next_ump().words(), [0x3004_7E7F, 0x0901_0000]);
}

/// A MIDI 1.0 Channel Voice packet a UMP client sends reaches a legacy client as the channel
/// voice message of its bytes.
#[test]
fn a_midi_1_ump_packet_is_a_legacy_channel_voice_message() {
    let _sequencer = the_sequencer();
    let pair = Pair::new("ump-voice", MidiVersion::Midi1);
    for (n, message, word) in voice_rows() {
        let ump = Ump::from_words(&[word]).expect("a one-word packet");
        pair.ump
            .send_to_subscribers(pair.ump_port, &ump)
            .expect("a send");
        assert_eq!(
            pair.next_legacy(),
            LegacyEvent::ChannelVoice {
                channel: channel(n),
                message,
                timestamp: None,
                source: pair.ump_address(),
                dest: pair.legacy_address(),
            }
        );
    }
}

/// A system packet a UMP client sends reaches a legacy client as the system message of its
/// bytes.
#[test]
fn a_system_ump_packet_is_a_legacy_system_message() {
    let _sequencer = the_sequencer();
    let pair = Pair::new("ump-system", MidiVersion::Midi1);
    for (message, word) in system_rows() {
        let ump = Ump::from_words(&[word]).expect("a one-word packet");
        pair.ump
            .send_to_subscribers(pair.ump_port, &ump)
            .expect("a send");
        assert_eq!(
            pair.next_legacy(),
            LegacyEvent::System {
                message,
                timestamp: None,
                source: pair.ump_address(),
                dest: pair.legacy_address(),
            }
        );
    }
}

/// A System Exclusive 7 packet a UMP client sends reaches a legacy client as the bytes between
/// `0xF0` and `0xF7`.
#[test]
fn a_sysex7_ump_packet_is_the_legacy_sysex_bytes() {
    let _sequencer = the_sequencer();
    let pair = Pair::new("ump-sysex", MidiVersion::Midi1);
    let ump = Ump::from_words(&[0x3004_7E7F, 0x0901_0000]).expect("a two-word packet");
    pair.ump
        .send_to_subscribers(pair.ump_port, &ump)
        .expect("a send");
    assert_eq!(
        pair.next_legacy(),
        LegacyEvent::SysEx {
            bytes: vec![0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7],
            timestamp: None,
            source: pair.ump_address(),
            dest: pair.legacy_address(),
        }
    );
}

/// A UMP client sends every word of a packet to a UMP client: M2-104 Table 4 gives a message
/// of type 5 (Data 128, System Exclusive 8) four words, and all four arrive.
#[test]
fn a_ump_packet_of_four_words_arrives_whole() {
    let _sequencer = the_sequencer();
    let sender = Client::open(&unique("words-sender"), MidiVersion::Midi2).expect("sender");
    let receiver = Client::open(&unique("words-receiver"), MidiVersion::Midi2).expect("receiver");
    let kind = PortType::MIDI_GENERIC | PortType::APPLICATION;
    let out = sender
        .open_port("out", PortCaps::READ | PortCaps::SUBS_READ, kind)
        .expect("a port");
    let input = receiver
        .open_port("in", PortCaps::WRITE | PortCaps::SUBS_WRITE, kind)
        .expect("a port");
    receiver
        .connect_from(input, Address::new(sender.id(), out))
        .expect("a subscription");
    let words = [0x5001_0102, 0x0304_0506, 0x0708_090A, 0x0B0C_0D0E];
    sender
        .send_to_subscribers(out, &Ump::from_words(&words).expect("a four-word packet"))
        .expect("a send");
    loop {
        match receiver.read_event().expect("a read") {
            Some(Event::Ump { ump, .. }) => {
                assert_eq!(ump.words(), words);
                break;
            }
            Some(_) => {}
            None => assert!(wait_input(&receiver), "no event arrived"),
        }
    }
}

/// With the kernel's conversion off, a legacy event reaches a UMP client as the legacy event it
/// is (read as `Other`, never as words); with it on, as the type 2 packet of M2-104 7.3.
#[test]
fn a_ump_client_with_conversion_off_is_sent_the_legacy_event_unconverted() {
    let _sequencer = the_sequencer();
    let pair = Pair::new("unconverted", MidiVersion::Midi1);
    let note = Voice::NoteOn {
        note: key(60),
        velocity: u7(100),
    };
    pair.ump.set_ump_conversion(false).expect("conversion off");
    pair.legacy
        .send_channel_voice(pair.legacy_port, channel(3), &note)
        .expect("a send");
    loop {
        match pair.ump.read_event().expect("a read") {
            // The subscription made in `Pair::new` is announced to the client first.
            Some(Event::Notification { .. }) => {}
            Some(event) => {
                // `SND_SEQ_EVENT_NOTEON` is 6 in `seq_event.h`.
                assert_eq!(
                    event,
                    Event::Other {
                        event_type: 6,
                        source: pair.legacy_address(),
                        dest: pair.ump_address(),
                    }
                );
                break;
            }
            None => assert!(wait_input(&pair.ump), "no event reached the UMP client"),
        }
    }
    pair.ump.set_ump_conversion(true).expect("conversion on");
    pair.legacy
        .send_channel_voice(pair.legacy_port, channel(3), &note)
        .expect("a send");
    assert_eq!(pair.next_ump().words(), [0x2093_3C64]);
}

/// An Endpoint of one bidirectional block over Groups 1 and 2, speaking MIDI 2.0.
fn endpoint(name: &str) -> Endpoint {
    let groups = GroupRange::new(Group::new(0).unwrap(), GroupsSpanned::new(2).unwrap()).unwrap();
    Endpoint::builder(Capabilities::new(Protocols::Both), Protocol::Midi2)
        .name(EndpointName::new(name).unwrap())
        .static_function_blocks()
        .block(
            Builder::new(Direction::Bidirectional, groups)
                .user_interface_hint(UserInterfaceHint::Both)
                .midi_ci(MidiCiVersion::new(2).unwrap())
                .name(FunctionBlockName::new("block").unwrap()),
        )
        .build()
        .expect("an Endpoint")
}

/// alsa-lib's `snd_seq_create_ump_endpoint` makes the Endpoint port (port 0, `UMP_ENDPOINT`)
/// and a port per Group (ports 1 and 2) right after the client opens, and names the client for
/// the Endpoint; a packet sent to the Endpoint port reaches the client; a second Endpoint is
/// refused with `-EBUSY`.
#[test]
fn a_created_ump_endpoint_has_its_endpoint_and_group_ports_and_routes() {
    let _sequencer = the_sequencer();
    let device = Client::open(&unique("device"), MidiVersion::Midi2).expect("device");
    let name = unique("endpoint");
    let description = endpoint(&name);
    let port = device
        .create_ump_endpoint(&description)
        .expect("an Endpoint");
    let busy = device
        .create_ump_endpoint(&description)
        .expect_err("a second Endpoint");
    assert!(busy.is_busy(), "{busy}");
    assert_eq!(busy.raw_os_error(), Some(-libc::EBUSY));

    let sender = Client::open(&unique("device-peer"), MidiVersion::Midi2).expect("peer");
    let ports = listed_ports(&sender, device.id());
    assert_eq!(
        ports
            .iter()
            .map(|entry| entry.address.port().get())
            .collect::<Vec<_>>(),
        [0, 1, 2],
        "the Endpoint port, then Group 1 and Group 2"
    );
    assert_eq!(ports[0].address, Address::new(device.id(), port));
    let record = sender
        .endpoint_info(device.id())
        .expect("a query")
        .expect("the record");
    let declared = description.endpoint_info();
    assert_eq!(record.version, Some(declared.version));
    assert_eq!(
        record.static_function_blocks,
        declared.static_function_blocks
    );
    assert_eq!(
        record.number_of_function_blocks,
        declared.number_of_function_blocks
    );
    assert_eq!(record.protocols, declared.protocols);
    assert_eq!(
        (record.rx_jr, record.tx_jr),
        (declared.rx_jr, declared.tx_jr)
    );
    assert_eq!(
        record.blocks,
        description.function_block_infos().collect::<Vec<_>>()
    );
    assert_eq!(listed_client_name(&sender, device.id()), Some(name));
    assert_ne!(ports[0].caps.bits() & PortCaps::UMP_ENDPOINT.bits(), 0);
    assert_ne!(ports[0].port_type.bits() & PortType::MIDI_UMP.bits(), 0);
    assert!(ports[0].caps.can_write_to());
    assert!(
        ports[1..]
            .iter()
            .all(|entry| entry.caps.bits() & PortCaps::UMP_ENDPOINT.bits() == 0)
    );

    let out = sender
        .open_port(
            "out",
            PortCaps::READ | PortCaps::SUBS_READ,
            PortType::MIDI_GENERIC | PortType::APPLICATION,
        )
        .expect("a port");
    sender
        .connect_to(out, ports[0].address)
        .expect("a subscription to the Endpoint port");
    // M2-104 Table 4: type 0x4 is two words (MIDI 2.0 Note On, group 0, channel 0, key 60).
    let words = [0x4090_3C00, 0xC000_0000];
    sender
        .send_to_subscribers(out, &Ump::from_words(&words).expect("a two-word packet"))
        .expect("a send");
    loop {
        match device.read_event().expect("a read") {
            Some(Event::Ump { ump, .. }) => {
                assert_eq!(ump.words(), words);
                break;
            }
            Some(_) => {}
            None => assert!(wait_input(&device), "no packet reached the Endpoint port"),
        }
    }
}

/// The ports of an Endpoint are the Endpoint port and one per Group up to the last one any
/// block spans (Group `n` is port `n`), whatever the order of the blocks and however they
/// overlap; an Endpoint with no block has the one Group port.
#[test]
fn an_endpoint_has_a_group_port_up_to_the_last_group_a_block_spans() {
    let _sequencer = the_sequencer();
    // Each block as its first Group (0-based) and its span.
    let cases: [(&str, &[(u8, u8)], u8); 4] = [
        ("apart", &[(3, 2), (0, 1)], 5),
        ("overlapping", &[(0, 2), (1, 1)], 2),
        ("offset", &[(2, 2)], 4),
        ("none", &[], 1),
    ];
    let looker = Client::open(&unique("groups-looker"), MidiVersion::Midi2).expect("a looker");
    for (case, blocks, last) in cases {
        let device = Client::open(&unique(case), MidiVersion::Midi2).expect("a device");
        let mut description =
            Endpoint::builder(Capabilities::new(Protocols::Both), Protocol::Midi2)
                .name(EndpointName::new(&unique(case)).unwrap())
                .static_function_blocks();
        for &(first, span) in blocks {
            let groups = GroupRange::new(
                Group::new(first).unwrap(),
                GroupsSpanned::new(span).unwrap(),
            )
            .unwrap();
            description = description.block(
                Builder::new(Direction::Bidirectional, groups)
                    .name(FunctionBlockName::new("block").unwrap()),
            );
        }
        device
            .create_ump_endpoint(&description.build().expect("an Endpoint"))
            .expect("an Endpoint");
        assert_eq!(
            listed_ports(&looker, device.id())
                .iter()
                .map(|entry| entry.address.port().get())
                .collect::<Vec<_>>(),
            (0..=last).collect::<Vec<_>>(),
            "{case}"
        );
    }
}

/// A client's name is the one it was opened or renamed with, and a name past 63 bytes is
/// refused by name instead of being cut.
#[test]
fn a_client_name_is_kept_and_a_longer_one_is_refused() {
    let _sequencer = the_sequencer();
    let name = unique("name");
    let client = Client::open(&name, MidiVersion::Midi2).expect("a client");
    let long = "n".repeat(64);
    assert!(matches!(
        client.rename(&long),
        Err(tutti_alsa::Error::NameTooLong { len: 64, max: 63 })
    ));
    assert!(matches!(
        Client::open(&long, MidiVersion::Midi2),
        Err(tutti_alsa::Error::NameTooLong { .. })
    ));
    let renamed = unique("renamed");
    client.rename(&renamed).expect("a rename");
    let peer = Client::open(&unique("name-peer"), MidiVersion::Midi2).expect("peer");
    let port = client
        .open_port(
            "p",
            PortCaps::READ | PortCaps::SUBS_READ,
            PortType::MIDI_GENERIC,
        )
        .expect("a port");
    assert!(
        listed_ports(&peer, client.id())
            .iter()
            .any(|entry| entry.address == Address::new(client.id(), port)),
        "the port is listed"
    );
    assert_eq!(listed_client_name(&peer, client.id()), Some(renamed));
}

/// The queries list what the sequencer has, unfiltered and in its order: the system client 0 with
/// its Timer (port 0) and Announce (port 1) ports, a client's own ports with the name, caps and
/// type they were created with, and no port for a client that does not exist.
#[test]
fn the_queries_list_clients_and_ports_as_the_sequencer_has_them() {
    let _sequencer = the_sequencer();
    let name = unique("listed");
    let client = Client::open(&name, MidiVersion::Midi2).expect("a client");
    let kind = PortType::MIDI_GENERIC | PortType::APPLICATION;
    let caps = PortCaps::WRITE | PortCaps::SUBS_WRITE;
    let first = client.open_port("first", caps, kind).expect("a port");
    let second = client
        .open_port("second", PortCaps::READ | PortCaps::SUBS_READ, kind)
        .expect("a port");

    let clients: Vec<_> = client
        .clients()
        .expect("the client query")
        .map(|found| found.expect("a client"))
        .collect();
    assert!(clients.windows(2).all(|pair| pair[0].id < pair[1].id));
    assert_eq!(
        clients[0].id,
        ClientId::new(0).unwrap(),
        "the system client is first"
    );
    assert_eq!(clients[0].name, "System");
    assert!(
        clients
            .iter()
            .any(|found| found.id == client.id() && found.name == name)
    );

    let system = listed_ports(&client, ClientId::new(0).unwrap());
    assert_eq!(
        system.iter().map(|port| port.address).collect::<Vec<_>>(),
        [
            Address::new(ClientId::new(0).unwrap(), PortId::new(0).unwrap()),
            Address::ANNOUNCE
        ]
    );
    assert_eq!(
        (system[0].name.as_str(), system[1].name.as_str()),
        ("Timer", "Announce")
    );

    let own = listed_ports(&client, client.id());
    assert_eq!(
        own,
        [
            PortInfo {
                address: Address::new(client.id(), first),
                name: "first".to_owned(),
                caps,
                port_type: kind,
                keeps_midi1: Some(false),
            },
            PortInfo {
                address: Address::new(client.id(), second),
                name: "second".to_owned(),
                caps: PortCaps::READ | PortCaps::SUBS_READ,
                port_type: kind,
                keeps_midi1: Some(false),
            },
        ]
    );
    let absent = (0..192u8)
        .filter_map(ClientId::new)
        .find(|id| clients.iter().all(|found| found.id != *id))
        .expect("a client number nobody holds");
    let mut none = client.ports(absent).expect("the port query");
    let refused = none
        .next()
        .expect("the query's answer")
        .expect_err("no such client");
    assert_eq!(refused.raw_os_error(), Some(-libc::ENXIO));
    assert!(refused.is_no_such_address());
    for missing in [
        Address::new(absent, PortId::new(0).unwrap()),
        Address::new(client.id(), PortId::new(200).unwrap()),
    ] {
        let refused = client
            .disconnect_to(first, missing)
            .expect_err("a disconnection from nothing");
        assert!(refused.is_no_such_address(), "{refused}");
        // A subscription to nothing is -EINVAL, which says less.
        let refused = client
            .connect_to(first, missing)
            .expect_err("a subscription to nothing");
        assert_eq!(refused.raw_os_error(), Some(-libc::EINVAL));
    }
    assert!(none.next().is_none(), "the walk ends after its error");
}

/// A client is listed with the protocol it declared, no Endpoint record needed, and a legacy
/// client with none.
#[test]
fn a_client_is_listed_with_the_midi_version_it_declared() {
    let _sequencer = the_sequencer();
    let midi1 = Client::open(&unique("v1"), MidiVersion::Midi1).expect("MIDI 1");
    let midi2 = Client::open(&unique("v2"), MidiVersion::Midi2).expect("MIDI 2");
    let legacy = Client::open_legacy(&unique("v0")).expect("legacy");
    let listed: Vec<_> = midi2
        .clients()
        .expect("the client query")
        .map(|found| found.expect("a client"))
        .collect();
    let version_of = |id: ClientId| {
        listed
            .iter()
            .find(|found| found.id == id)
            .expect("the client is listed")
            .midi_version
    };
    assert_eq!(version_of(midi1.id()), Some(MidiVersion::Midi1));
    assert_eq!(version_of(midi2.id()), Some(MidiVersion::Midi2));
    assert_eq!(version_of(legacy.id()), None);
}

/// One client or port asked for by number is the record the listing has, and a client or port
/// that does not exist is `None`.
#[test]
fn a_client_and_a_port_are_looked_up_by_number() {
    let _sequencer = the_sequencer();
    let name = unique("lookup");
    let client = Client::open(&name, MidiVersion::Midi2).expect("a client");
    let caps = PortCaps::WRITE | PortCaps::SUBS_WRITE;
    let kind = PortType::MIDI_GENERIC | PortType::APPLICATION;
    let port = client.open_port("looked up", caps, kind).expect("a port");
    let address = Address::new(client.id(), port);

    let found = client
        .client_info(client.id())
        .expect("a lookup")
        .expect("this client");
    assert_eq!(found.id, client.id());
    assert_eq!(found.name, name);
    assert_eq!(found.midi_version, Some(MidiVersion::Midi2));
    assert_eq!(
        client.port_info(address).expect("a lookup"),
        Some(PortInfo {
            address,
            name: "looked up".to_owned(),
            caps,
            port_type: kind,
            keeps_midi1: Some(false),
        })
    );
    assert_eq!(
        client
            .client_info(ClientId::SYSTEM)
            .expect("a lookup")
            .map(|system| system.name),
        Some("System".to_owned())
    );

    // A client of this process that has no second port.
    let no_port = Address::new(client.id(), PortId::new(200).unwrap());
    assert_eq!(client.port_info(no_port).expect("a lookup"), None);

    let listed: Vec<_> = client
        .clients()
        .expect("the client query")
        .map(|found| found.expect("a client").id)
        .collect();
    let absent = (0..192u8)
        .filter_map(ClientId::new)
        .find(|id| !listed.contains(id))
        .expect("a client number nobody holds");
    assert_eq!(client.client_info(absent).expect("a lookup"), None);
    assert_eq!(
        client
            .port_info(Address::new(absent, PortId::new(0).unwrap()))
            .expect("a lookup"),
        None
    );
}

/// A client that reads the system announce port, and the notices it is told of until `wanted`
/// has matched one. Other clients' notices pass and are skipped; the wait is guarded only
/// against a hang. Its FIFO fills with every client's notices, and an overflow (`-ENOSPC`)
/// discards them, so a test [`drain`](Self::drain)s it just before the call it expects a notice
/// of: the kernel queues that notice before the call returns.
struct Announced {
    client: Client,
}

impl Announced {
    fn new(tag: &str) -> Self {
        let client = Client::open(&unique(tag), MidiVersion::Midi2).expect("an announce client");
        let port = client
            .open_port(
                "announce",
                PortCaps::WRITE | PortCaps::SUBS_WRITE,
                PortType::MIDI_GENERIC | PortType::APPLICATION,
            )
            .expect("a port");
        client
            .connect_from(port, Address::ANNOUNCE)
            .expect("a subscription to the announce port");
        Self { client }
    }

    /// Reads away the notices of what has happened so far, and the report that some of them
    /// overflowed the FIFO.
    fn drain(&self) {
        loop {
            match self.client.read_event() {
                Ok(Some(_)) => {}
                Ok(None) => break,
                Err(error) => assert!(error.is_overrun(), "{error}"),
            }
        }
    }

    /// Reads until a notice satisfies `wanted`.
    fn until(&self, wanted: impl Fn(Notification) -> bool) {
        loop {
            match self.client.read_event().expect("a read") {
                Some(Event::Notification { notification, .. }) if wanted(notification) => return,
                Some(_) => {}
                None => assert!(
                    wait_input(&self.client),
                    "the announced notice never arrived"
                ),
            }
        }
    }
}

/// Subscribing and unsubscribing, in both directions, is announced with the sender and then
/// the destination address; `disconnect_from` and `disconnect_to` undo `connect_from` and
/// `connect_to`.
#[test]
fn a_subscription_and_its_removal_are_announced_with_both_addresses() {
    let _sequencer = the_sequencer();
    let listener = Announced::new("listener");
    let a = Client::open(&unique("sub-a"), MidiVersion::Midi2).expect("a");
    let b = Client::open(&unique("sub-b"), MidiVersion::Midi2).expect("b");
    let caps = PortCaps::READ | PortCaps::WRITE | PortCaps::SUBS_READ | PortCaps::SUBS_WRITE;
    let kind = PortType::MIDI_GENERIC | PortType::APPLICATION;
    let pa = a.open_port("a", caps, kind).expect("a's port");
    let pb = b.open_port("b", caps, kind).expect("b's port");
    let (from_a, from_b) = (Address::new(a.id(), pa), Address::new(b.id(), pb));

    // `b` reads `a`: the sender is `a`'s port, the destination `b`'s.
    listener.drain();
    b.connect_from(pb, from_a).expect("b reads a");
    listener.until(|n| {
        n == Notification::PortSubscribed {
            sender: from_a,
            dest: from_b,
        }
    });
    listener.drain();
    b.disconnect_from(pb, from_a).expect("b stops reading a");
    listener.until(|n| {
        n == Notification::PortUnsubscribed {
            sender: from_a,
            dest: from_b,
        }
    });

    // `a` writes to `b`: the same subscription made from the sender's side.
    listener.drain();
    a.connect_to(pa, from_b).expect("a writes to b");
    listener.until(|n| {
        n == Notification::PortSubscribed {
            sender: from_a,
            dest: from_b,
        }
    });
    listener.drain();
    a.disconnect_to(pa, from_b).expect("a stops writing to b");
    listener.until(|n| {
        n == Notification::PortUnsubscribed {
            sender: from_a,
            dest: from_b,
        }
    });

    // Nothing is left to remove.
    assert!(b.disconnect_from(pb, from_a).is_err());
    assert!(a.disconnect_to(pa, from_b).is_err());
}

/// A deleted port is announced as exited and is no longer listed.
#[test]
fn a_deleted_port_is_announced_and_unlisted() {
    let _sequencer = the_sequencer();
    let listener = Announced::new("listener-port");
    let client = Client::open(&unique("del"), MidiVersion::Midi2).expect("client");
    let kind = PortType::MIDI_GENERIC | PortType::APPLICATION;
    let keep = client
        .open_port("keep", PortCaps::READ, kind)
        .expect("port");
    let gone = client
        .open_port("gone", PortCaps::READ, kind)
        .expect("port");
    let address = Address::new(client.id(), gone);
    listener.drain();
    client.delete_simple_port(gone).expect("a deletion");
    listener.until(|n| n == Notification::PortExit(address));
    let listed: Vec<_> = listed_ports(&client, client.id())
        .iter()
        .map(|port| port.address.port())
        .collect();
    assert_eq!(listed, [keep]);
    assert!(
        client.delete_simple_port(gone).is_err(),
        "a port is deleted once"
    );
}

/// The sequencer has 32 queues in all: a freed queue's slot is free again, and a
/// timestamping that fails (on a port that does not exist) leaves no queue behind.
#[test]
fn a_freed_queue_frees_its_slot_and_a_failed_timestamping_takes_none() {
    let _sequencer = the_sequencer();
    let client = Client::open(&unique("queue"), MidiVersion::Midi2).expect("a client");
    let mut kept: Vec<Queue> = Vec::new();
    while let Ok(queue) = client.start_queue() {
        kept.push(queue);
        assert!(kept.len() <= 32, "the sequencer has 32 queues");
    }
    assert!(client.start_queue().is_err(), "every slot is taken");
    client
        .free_queue(kept.pop().expect("a queue kept"))
        .expect("a free");
    // The one free slot: a timestamping on a port nobody has fails and gives it back.
    assert!(
        client
            .set_port_timestamping(PortId::new(200).unwrap())
            .is_err()
    );
    let again = client.start_queue().expect("the freed slot is free again");
    client.free_queue(again).expect("a free");
    for queue in kept {
        client.free_queue(queue).expect("a free");
    }
}

/// A send scheduled on a queue keeps a cell of the client's output pool until the queue delivers
/// it, so `output_free` reads one less.
#[test]
fn a_scheduled_send_holds_one_pool_cell_until_the_queue_delivers_it() {
    let _sequencer = the_sequencer();
    let sender = Client::open(&unique("pool-sender"), MidiVersion::Midi2).expect("sender");
    let receiver = Client::open(&unique("pool-receiver"), MidiVersion::Midi2).expect("receiver");
    let kind = PortType::MIDI_GENERIC | PortType::APPLICATION;
    let out = sender
        .open_port("out", PortCaps::READ | PortCaps::SUBS_READ, kind)
        .expect("a port");
    let input = receiver
        .open_port("in", PortCaps::WRITE | PortCaps::SUBS_WRITE, kind)
        .expect("a port");
    receiver
        .connect_from(input, Address::new(sender.id(), out))
        .expect("a subscription");
    let queue = sender.start_queue().expect("a queue");
    let before = sender.output_free().expect("the pool");
    assert!(before > 1, "the pool has room: {before}");
    // An hour ahead, so the queue does not deliver it while the test reads the pool.
    sender
        .send_to_subscribers_at(
            out,
            &Ump::from_words(&[0x2090_3C64]).expect("a packet"),
            &queue,
            Duration::from_secs(3600),
        )
        .expect("a scheduled send");
    assert_eq!(sender.output_free().expect("the pool"), before - 1);
    sender.free_queue(queue).expect("a free");
}

/// A queue holds the events scheduled on it until it delivers them: `events` counts them, and
/// reads none for a queue with nothing scheduled.
#[test]
fn a_queue_counts_the_events_scheduled_on_it() {
    let _sequencer = the_sequencer();
    let sender = Client::open(&unique("events-sender"), MidiVersion::Midi2).expect("sender");
    let receiver = Client::open(&unique("events-receiver"), MidiVersion::Midi2).expect("receiver");
    let kind = PortType::MIDI_GENERIC | PortType::APPLICATION;
    let out = sender
        .open_port("out", PortCaps::READ | PortCaps::SUBS_READ, kind)
        .expect("a port");
    let input = receiver
        .open_port("in", PortCaps::WRITE | PortCaps::SUBS_WRITE, kind)
        .expect("a port");
    receiver
        .connect_from(input, Address::new(sender.id(), out))
        .expect("a subscription");
    let mut queue = sender.start_queue().expect("a queue");
    assert_eq!(queue.events(&sender).expect("the status"), 0);
    let packet = Ump::from_words(&[0x2090_3C64]).expect("a packet");
    for count in 1..=3 {
        // An hour ahead, so the queue does not deliver while the test reads it.
        sender
            .send_to_subscribers_at(out, &packet, &queue, Duration::from_secs(3600))
            .expect("a scheduled send");
        assert_eq!(queue.events(&sender).expect("the status"), count);
    }
    sender.free_queue(queue).expect("a free");
}

/// A received event names the port that sent it and the port it was delivered to, both for a
/// UMP packet and for the system's own announcement.
#[test]
fn a_received_event_names_its_source_and_dest() {
    let _sequencer = the_sequencer();
    let pair = Pair::new("route", MidiVersion::Midi1);
    let note = Voice::NoteOn {
        note: key(60),
        velocity: u7(100),
    };
    pair.legacy
        .send_channel_voice(pair.legacy_port, channel(0), &note)
        .expect("a send");
    let event = loop {
        match pair.ump.read_event().expect("a read") {
            Some(event @ Event::Ump { .. }) => break event,
            Some(_) => {}
            None => assert!(wait_input(&pair.ump), "no event reached the UMP client"),
        }
    };
    assert_eq!(event.source(), pair.legacy_address());
    assert_eq!(event.dest(), pair.ump_address());

    // The announcement comes from the system client's Announce port, to the subscriber.
    let watcher = Announced::new("route-announce");
    watcher.drain();
    let late = Client::open(&unique("late"), MidiVersion::Midi2).expect("a client");
    let id = late.id();
    loop {
        match watcher.client.read_event().expect("a read") {
            Some(
                event @ Event::Notification {
                    notification: Notification::ClientStart(started),
                    ..
                },
            ) if started == id => {
                assert_eq!(event.source(), Address::ANNOUNCE);
                assert_eq!(event.dest().client(), watcher.client.id());
                break;
            }
            Some(_) => {}
            None => assert!(wait_input(&watcher.client), "no announcement arrived"),
        }
    }
}
