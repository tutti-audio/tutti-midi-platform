//! The diagnostic loopback endpoints: the service always lists two, cross-wired, so what
//! is sent to one arrives at the other.

use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use crate::deadline::Deadline;
use tutti_midi_services::{
    Connection, Endpoint, Error, Loopback, Session, endpoints, ensure_service_available,
};
use tutti_ump::Ump;

fn loopback(which: Loopback) -> Endpoint {
    ensure_service_available().expect("the MIDI service is available");
    endpoints()
        .expect("the service lists its endpoints")
        .into_iter()
        .find(|e| e.loopback == Some(which))
        .unwrap_or_else(|| panic!("the service lists diagnostic loopback {which:?}"))
}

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
            if let Ok((timestamp, ump)) = received {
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
            .send(None, ump)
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
                .send(Some(at), ump)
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
        .send(Some(at), &ump)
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
        .send(Some(past), &ump)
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

/// **A send more than 20 s ahead is refused as too far ahead**: the service schedules no
/// further (`MIDI_MAX_ALLOWED_SCHEDULER_SECONDS_INTO_FUTURE`), and the refusal is its own
/// error, not a refused message.
#[test]
fn a_send_far_ahead_is_refused_as_a_timestamp_out_of_range() {
    let pair = pair(Loopback::A);
    let ump = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    let at = ahead(&pair, Duration::from_secs(60));
    assert_eq!(
        pair.sender.send(Some(at), &ump),
        Err(Error::TimestampOutOfRange)
    );
}

/// **A run of messages sent in one call arrives unchanged and in order**, a message of each
/// length and a run that differs in every word.
#[test]
fn a_run_sent_with_send_all_arrives_unchanged_and_in_order() {
    let pair = pair(Loopback::A);
    let sent = messages();
    pair.sender
        .send_all(None, &sent)
        .expect("the service takes the run");
    let arrived: Vec<Ump> = receive_all(&pair, sent.len())
        .into_iter()
        .map(|received| received.ump)
        .collect();
    assert_eq!(arrived, sent);
}

/// **A run longer than one transmission is split between messages and every message
/// arrives whole and in order**: the service rejects a call over
/// `GetSupportedMaxMidiWordsPerTransmission` words and sends nothing of it, so a run of
/// more words than that arriving complete is the split working.
#[test]
fn a_run_longer_than_one_transmission_arrives_whole_and_in_order() {
    let pair = pair(Loopback::A);
    let max = pair
        .sender
        .max_words_per_transmission()
        .expect("the connection's limit");
    assert!(max > 0, "a transmission carries words");
    // Two-word messages that differ in every word, and one more than fits in a call.
    let count = max / 2 + 1;
    let sent: Vec<Ump> = (0..count)
        .map(|i| Ump::masked([0x4091_0000 | (i & 0xFFFF), 0xC000_0000 | i, 0, 0]))
        .collect();
    pair.sender
        .send_all(None, &sent)
        .expect("the service takes the run in several calls");
    let arrived: Vec<Ump> = receive_all(&pair, sent.len())
        .into_iter()
        .map(|received| received.ump)
        .collect();
    assert_eq!(arrived, sent);
}

/// **No message is nothing sent**: the service takes nothing and the call succeeds.
#[test]
fn an_empty_run_is_taken_and_sends_nothing() {
    let pair = pair(Loopback::A);
    pair.sender
        .send_all(None, &[])
        .expect("an empty run is not a failure");
    assert!(
        pair.received.try_recv().is_err(),
        "an empty run delivers no message"
    );
}

/// **A closed connection refuses a send**, and closing it again does nothing.
#[test]
fn a_closed_connection_refuses_a_send() {
    let pair = pair(Loopback::A);
    let ump = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    pair.sender
        .send(None, &ump)
        .expect("an open connection sends");
    pair.sender.close();
    pair.sender.close();
    assert_eq!(pair.sender.send(None, &ump), Err(Error::Closed));
}

/// **The service lists both loopback endpoints once, each with a name.**
#[test]
fn the_service_lists_each_loopback_endpoint_once() {
    ensure_service_available().expect("the MIDI service is available");
    let listed = endpoints().expect("the service lists its endpoints");
    for which in [Loopback::A, Loopback::B] {
        let found: Vec<&Endpoint> = listed
            .iter()
            .filter(|e| e.loopback == Some(which))
            .collect();
        assert_eq!(found.len(), 1, "{which:?} in {listed:?}");
        assert!(!found[0].name.is_empty() && !found[0].id.is_empty());
    }
}
