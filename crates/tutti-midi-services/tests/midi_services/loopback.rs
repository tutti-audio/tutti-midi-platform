//! The diagnostic loopback endpoints: the service always lists two, cross-wired, so what
//! is sent to one arrives at the other.

use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use crate::deadline::Deadline;
use crate::diagnostic::{Loopback, loopback, loopbacks};
use tutti_midi_services::{
    Connection, ConnectionSettings, EndpointDeviceEvent, Error, Message,
    MidiEndpointDeviceInformationFilters, Session, endpoint, endpoints,
};
use tutti_ump::Ump;
use tutti_units::Losses;

/// One message the receiving connection was handed, with its timestamp.
struct Received {
    timestamp: u64,
    ump: Ump,
}

/// A session with a connection that sends to `to` and one that receives what arrives at
/// `from`'s partner: what is sent on `to` arrives on the other loopback.
struct Pair {
    session: Session,
    sender: Connection,
    received: Receiver<Received>,
    // The receiving connection stays open for the test.
    _receiver: Connection,
}

fn pair(send_to: Loopback) -> Pair {
    let (receive_on, name) = match send_to {
        Loopback::A => (Loopback::B, "tutti-midi-services A to B"),
        Loopback::B => (Loopback::A, "tutti-midi-services B to A"),
    };
    let (send_to, receive_on) = (loopback(send_to), loopback(receive_on));
    let session = Session::create(name).expect("a session");
    let (tx, received) = channel();
    let receiver = session
        .connect(&receive_on.id, move |received| {
            // The test may have ended: a send to a dropped receiver is the end. A message
            // that cannot be read is no message, and the test then waits in vain for it.
            if let Ok(Message { timestamp, ump }) = received {
                let _ = tx.send(Received { timestamp, ump });
            }
        })
        .expect("a connection to the receiving loopback endpoint");
    let sender = session
        .connect_send_only(&send_to.id)
        .expect("a send-only connection to the sending loopback endpoint");
    Pair {
        session,
        sender,
        received,
        _receiver: receiver,
    }
}

/// The service's clock `by` from now, in ticks.
fn ahead(pair: &Pair, by: Duration) -> u64 {
    let now = pair.session.now().expect("the service's clock");
    let nanos = i64::try_from(by.as_nanos()).expect("a short time");
    now + pair
        .session
        .timestamp_frequency()
        .to_ticks(nanos)
        .expect("a time on the service's clock")
}

/// One message of each length a UMP has, then a run that differs in every word.
fn messages() -> Vec<Ump> {
    let mut messages = vec![
        // A System Real Time Timing Clock: 32 bits.
        Ump::masked([0x10F8_0000, 0, 0, 0]),
        // A MIDI 2.0 Note On: 64 bits.
        Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]),
        // A Flex Data Set Tempo: 128 bits.
        Ump::masked([0xD010_0000, 0x02FA_F080, 0, 0]),
    ];
    messages.extend((0..32).map(|i| Ump::masked([0x4091_0000 | (i << 8), 0xC000_0000 | i, 0, 0])));
    messages
}

fn receive_all(pair: &Pair, count: usize) -> Vec<Received> {
    let wait = Deadline::start();
    (0..count)
        .map(|n| {
            wait.recv(&pair.received)
                .unwrap_or_else(|e| panic!("message {n} of {count} never arrived: {e}"))
        })
        .collect()
}

fn every_word_arrives_unchanged_and_in_order(send_to: Loopback) {
    let pair = pair(send_to);
    let sent = messages();
    for ump in &sent {
        pair.sender
            .send(ump)
            .expect("the service takes the message");
    }
    let arrived: Vec<Ump> = receive_all(&pair, sent.len())
        .into_iter()
        .map(|received| received.ump)
        .collect();
    assert_eq!(arrived, sent);
    pair.session.close().expect("the session closes");
}

fn a_timestamp_is_no_earlier_than_the_send(send_to: Loopback) {
    let pair = pair(send_to);
    let sent = messages();
    let timestamps: Vec<u64> = sent
        .iter()
        .map(|ump| {
            let at = pair.session.now().expect("the service's clock");
            pair.sender
                .send_at(at, ump)
                .expect("the service takes the message");
            at
        })
        .collect();
    let arrived = receive_all(&pair, sent.len());
    for ((ump, sent_at), got) in sent.iter().zip(&timestamps).zip(&arrived) {
        assert_eq!(&got.ump, ump);
        assert!(
            got.timestamp >= *sent_at,
            "{ump:?} arrived stamped before it was sent"
        );
    }
}

/// **Every word sent on loopback A arrives at B unchanged and in order**, a message of each
/// length and a run of messages that differ in every word.
#[test]
fn every_word_sent_to_a_arrives_at_b_unchanged_and_in_order() {
    every_word_arrives_unchanged_and_in_order(Loopback::A);
}

/// **Every word sent on loopback B arrives at A unchanged and in order.**
#[test]
fn every_word_sent_to_b_arrives_at_a_unchanged_and_in_order() {
    every_word_arrives_unchanged_and_in_order(Loopback::B);
}

/// **A message sent at a timestamp arrives timestamped no earlier than it**, from A to B.
#[test]
fn a_message_sent_to_a_arrives_timestamped_no_earlier_than_its_send() {
    a_timestamp_is_no_earlier_than_the_send(Loopback::A);
}

/// **A message sent at a timestamp arrives timestamped no earlier than it**, from B to A.
#[test]
fn a_message_sent_to_b_arrives_timestamped_no_earlier_than_its_send() {
    a_timestamp_is_no_earlier_than_the_send(Loopback::B);
}

/// How far ahead a scheduled message is sent: only a point the service holds the message
/// until, never a speed asserted.
const AHEAD: Duration = Duration::from_millis(250);

/// **A message sent at a future timestamp is taken and arrives unchanged**. The service holds
/// it until then; that the hold is no shorter is not pinned here, because the handler reads no
/// service clock and the timestamp is the timestamp the sender gave, so no assertion on the
/// receive side could fail on an early delivery.
#[test]
fn a_message_sent_ahead_arrives_unchanged() {
    let pair = pair(Loopback::A);
    let ump = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    let at = ahead(&pair, AHEAD);
    pair.sender
        .send_at(at, &ump)
        .expect("the service takes the message");
    let [got] = receive_all(&pair, 1).try_into().ok().expect("one message");
    assert_eq!(got.ump, ump);
}

/// **A message sent at a timestamp that has passed is sent at once**: the service takes it
/// and delivers it, timestamped with the time it was sent at and no later than the clock read after it arrived.
#[test]
fn a_message_sent_at_a_past_instant_arrives() {
    let pair = pair(Loopback::A);
    let past = pair.session.now().expect("the service's clock");
    let ump = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    pair.sender
        .send_at(past, &ump)
        .expect("the service takes the message");
    let [got] = receive_all(&pair, 1).try_into().ok().expect("one message");
    assert_eq!(got.ump, ump);
    let after = pair.session.now().expect("the service's clock");
    assert!(
        got.timestamp >= past && got.timestamp <= after,
        "{past} {} {after}",
        got.timestamp
    );
}

/// **A send further ahead than the service schedules is refused as too far ahead**: the limit
/// is `MidiClock.TimestampConstantMessageQueueMaximumFutureTicks`, and the refusal is its
/// own error, not a refused message.
#[test]
fn a_send_far_ahead_is_refused_as_a_timestamp_out_of_range() {
    let pair = pair(Loopback::A);
    let ump = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    let now = pair.session.now().expect("the service's clock");
    let at = now + pair.session.maximum_future_ticks() + pair.session.timestamp_frequency().get();
    assert_eq!(
        pair.sender.send_at(at, &ump),
        Err(Error::TimestampOutOfRange)
    );
}

/// How far ahead the service takes a send on Windows 11 25H2 (build 26200.10251) with Windows
/// MIDI Services Preview 15: about 20 s (taken at 20.0 s and refused at 20.1 s, bisected on a
/// loopback, the same on every run). Microsoft's `MidiClock` page says of
/// `TimestampConstantMessageQueueMaximumFutureTicks`, which reads 3e9 ticks here, "How far
/// ahead you can schedule a message, in ticks. It's currently five minutes." so the service
/// does not do what the constant says. A service that honours the constant fails
/// `a_send_just_over_the_observed_limit_is_refused`, which says the limit moved.
const OBSERVED_LIMIT_SECONDS: u64 = 20;

/// **A send a few seconds ahead is taken**: the service holds the message; nothing waits for
/// it.
#[test]
fn a_send_a_few_seconds_ahead_is_taken() {
    let pair = pair(Loopback::A);
    let ump = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    let now = pair.session.now().expect("the service's clock");
    let at = now + 5 * pair.session.timestamp_frequency().get();
    assert!(at < now + pair.session.maximum_future_ticks());
    pair.sender
        .send_at(at, &ump)
        .expect("a time inside the limit is scheduled");
}

/// **A send half a second under the observed limit is taken** (`OBSERVED_LIMIT_SECONDS`).
#[test]
fn a_send_just_under_the_observed_limit_is_taken() {
    let pair = pair(Loopback::A);
    let ump = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    let ticks = pair.session.timestamp_frequency().get();
    let at = pair.session.now().expect("the service's clock") + OBSERVED_LIMIT_SECONDS * ticks
        - ticks / 2;
    pair.sender
        .send_at(at, &ump)
        .expect("a time under the observed limit is scheduled");
}

/// **A send half a second over the observed limit is refused as too far ahead**
/// (`OBSERVED_LIMIT_SECONDS`), though it is well inside the constant
/// `maximum_future_ticks` reports.
#[test]
fn a_send_just_over_the_observed_limit_is_refused() {
    let pair = pair(Loopback::A);
    let ump = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    let ticks = pair.session.timestamp_frequency().get();
    let at = pair.session.now().expect("the service's clock")
        + OBSERVED_LIMIT_SECONDS * ticks
        + ticks / 2;
    assert!(at < pair.session.now().expect("the clock") + pair.session.maximum_future_ticks());
    assert_eq!(
        pair.sender.send_at(at, &ump),
        Err(Error::TimestampOutOfRange)
    );
}

/// **A connection made with settings and a device handler opens, carries messages, and
/// reports no device event while its endpoint stays**: a diagnostic loopback endpoint lasts
/// as long as the service, so `EndpointDeviceDisconnected` is not raised. Both values of
/// `AutoReconnect` are accepted by `MidiEndpointConnectionSettings`.
#[test]
fn a_connection_with_settings_carries_messages_and_reports_no_device_event() {
    for auto_reconnect in [true, false] {
        let (send_to, receive_on) = (loopback(Loopback::A), loopback(Loopback::B));
        let session = Session::create("tutti-midi-services settings").expect("a session");
        let settings = ConnectionSettings {
            auto_reconnect,
            ..ConnectionSettings::default()
        };
        let (device_tx, device_events) = channel::<EndpointDeviceEvent>();
        let (tx, received) = channel();
        let _receiver = session
            .connection(&receive_on.id)
            .settings(settings)
            .on_message(move |received| {
                if let Ok(Message { ump, .. }) = received {
                    let _ = tx.send(ump);
                }
            })
            .on_device(move |event| {
                let _ = device_tx.send(event);
            })
            .open()
            .expect("a connection with settings and a device handler");
        let sender = session
            .connection(&send_to.id)
            .settings(settings)
            .on_device(|_| {})
            .open()
            .expect("a send-only connection with settings");
        let ump = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
        sender.send(&ump).expect("the service takes the message");
        let wait = Deadline::start();
        assert_eq!(wait.recv(&received).expect("the message arrives"), ump);
        assert!(
            device_events.try_recv().is_err(),
            "no device event while the endpoint stays (auto_reconnect {auto_reconnect})"
        );
        sender.close().expect("the sender closes");
        session.close().expect("the session closes");
    }
}

/// **Closing an open connection succeeds**: its handler is removed and the session
/// disconnects it.
#[test]
fn closing_an_open_connection_succeeds() {
    let Pair {
        session, sender, ..
    } = pair(Loopback::A);
    let ump = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    sender.send(&ump).expect("an open connection sends");
    sender.close().expect("an open connection closes");
    session.close().expect("the session closes");
}

/// **A connection whose session closed refuses a send as closed**
/// (`MidiSendMessageResults.EndpointConnectionClosedOrInvalid`: the connection was closed,
/// or stopped being valid).
#[test]
fn a_send_on_a_connection_of_a_closed_session_is_refused_as_closed() {
    let Pair {
        session, sender, ..
    } = pair(Loopback::A);
    let ump = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    sender.send(&ump).expect("an open connection sends");
    session.close().expect("the session closes");
    assert_eq!(sender.send(&ump), Err(Error::Closed));
}

/// **The `DiagnosticLoopback` filter lists both loopback endpoints, each with a name, and
/// `AllStandardEndpoints` lists neither.**
#[test]
fn the_filters_pick_the_loopback_endpoints() {
    let loopbacks = loopbacks();
    for endpoint in &loopbacks {
        assert!(!endpoint.name.is_empty() && !endpoint.id.is_empty());
    }
    let standard = endpoints(MidiEndpointDeviceInformationFilters::AllStandardEndpoints)
        .expect("the service lists its endpoints");
    for endpoint in &loopbacks {
        assert!(
            !standard.iter().any(|e| e.id == endpoint.id),
            "{endpoint:?} in {standard:?}"
        );
    }
}

/// **A lookup by id finds the endpoint the listing has under that id.**
#[test]
fn an_endpoint_is_found_by_its_id() {
    for listed in loopbacks() {
        let found = endpoint(&listed.id).expect("the lookup runs");
        assert_eq!(found, Some(listed));
    }
}

/// **A handler that panics loses its message and every later one, each counted one `lost`**,
/// and `panicked` reads the blown fuse. The connection is fed three messages; the handler
/// panics on the first.
#[test]
fn a_panicking_handler_loses_its_message_and_every_later_one() {
    let (receive_on, send_to) = (loopback(Loopback::B), loopback(Loopback::A));
    let session = Session::create("tutti-midi-services panicking handler").expect("a session");
    let (tx, called) = channel();
    let receiver = session
        .connect(&receive_on.id, move |_| {
            // The test may have ended: a send to a dropped receiver is the end.
            let _ = tx.send(());
            panic!("the handler of a test panics on its first message");
        })
        .expect("a connection to the receiving loopback endpoint");
    let sender = session
        .connect_send_only(&send_to.id)
        .expect("a send-only connection to the sending loopback endpoint");
    let ump = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    for _ in 0..3 {
        sender.send(&ump).expect("the service takes the message");
    }
    Deadline::start()
        .recv(&called)
        .expect("the handler is called once");
    // The two later messages never reach the handler, so the count is what is waited on, up
    // to a hang guard.
    let guard = Instant::now() + Duration::from_secs(60);
    while receiver.losses() != Losses::lost(3) {
        assert!(
            Instant::now() < guard,
            "the three messages are counted lost, got {:?}",
            receiver.losses()
        );
        std::thread::yield_now();
    }
    assert!(receiver.panicked());
    session.close().expect("the session closes");
}
