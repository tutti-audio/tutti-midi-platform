//! winmm against a loopback pair of the Windows MIDI Services service: the service lists the
//! MIDI 1.0 port of each endpoint of a `midi loopback create` pair as a winmm input and
//! output, and what is sent to A's output arrives at B's input. (The service's diagnostic
//! loopbacks, "Service Test Loopback A" and "B", have no winmm port.) Each test creates its
//! own pair, named for its process, so no other test or package shares it.

use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use tutti_midi1::data_format::parse_exact;
use tutti_midi1::{Message, U7, channel_voice, system};
use tutti_ump::sysex7::Payload;
use tutti_units::Losses;
use tutti_winmm::{Direction, Event, Input, Output, Port, ports};
use windows_sys::Win32::Media::Audio::{
    CALLBACK_FUNCTION, HMIDIIN, MIDIINCAPSW, midiInClose, midiInGetDevCapsW, midiInGetNumDevs,
    midiInOpen,
};
use windows_sys::Win32::Media::{MM_MIM_CLOSE, MMSYSERR_NOERROR};

/// How long a wait for the service or a message lasts before the test calls it hung: it asserts
/// completion, never speed.
const HANG_GUARD: Duration = Duration::from_secs(30);

/// A loopback pair the service made for this test, removed on drop.
struct Pair {
    association: String,
    a: String,
    b: String,
}

/// Runs the service's `midi` tool with `args` and returns its output, or fails naming it.
fn midi(args: &[&str]) -> String {
    let out = Command::new("midi")
        .args(args)
        .output()
        .unwrap_or_else(|e| panic!("the `midi` tool of Windows MIDI Services runs: {e}"));
    assert!(out.status.success(), "midi {args:?}: {out:?}");
    String::from_utf8_lossy(&out.stdout).into_owned()
}

impl Pair {
    /// Creates a pair named for this process and `tag`, and waits until winmm lists both ports.
    /// A name is at most 31 characters, which is all winmm keeps of it.
    fn create(tag: &str) -> Self {
        let root = format!("tw{}{tag}", std::process::id());
        let (a, b) = (format!("{root}a"), format!("{root}b"));
        let out = midi(&["loopback", "create", "--name-a", &a, "--name-b", &b]);
        let association = out
            .lines()
            .find(|l| l.contains("Association Id"))
            .and_then(|l| l.split_whitespace().last())
            .unwrap_or_else(|| panic!("the tool names the association: {out}"))
            .to_owned();
        let pair = Self { association, a, b };
        pair.wait_for_ports();
        pair
    }

    fn wait_for_ports(&self) {
        let listed = |name: &str| {
            ports::<Input>().iter().any(|p| p.caps().name == name)
                && ports::<Output>().iter().any(|p| p.caps().name == name)
        };
        let mut waited = Duration::ZERO;
        while !(listed(&self.a) && listed(&self.b)) {
            assert!(
                waited < HANG_GUARD,
                "winmm lists the loopback ports {} and {}",
                self.a,
                self.b
            );
            std::thread::sleep(Duration::from_millis(50));
            waited += Duration::from_millis(50);
        }
    }
}

impl Drop for Pair {
    fn drop(&mut self) {
        midi(&["loopback", "remove", "--association-id", &self.association]);
    }
}

/// The port of direction `D` the driver reports as `name`.
fn port<D: Direction>(name: &str) -> Port<D> {
    ports::<D>()
        .into_iter()
        .find(|p| p.caps().name == name)
        .unwrap_or_else(|| panic!("winmm lists a port named {name}"))
}

/// What an input delivered, owned.
#[derive(Debug, PartialEq)]
enum Got {
    ChannelVoice(tutti_midi1::MidiChannel, channel_voice::Message),
    System(system::Message),
    Long(Vec<u8>),
    Other,
}

/// An input on `name` and the receiver of what it delivers, with its time since the input began.
fn listen(name: &str) -> (Input, Receiver<(Got, Duration)>) {
    let (mut input, rx) = open_unstarted(name);
    input.start().expect("the input starts");
    (input, rx)
}

/// As [`listen`], with the input opened and not started.
fn open_unstarted(name: &str) -> (Input, Receiver<(Got, Duration)>) {
    let (tx, rx) = channel();
    let input = Input::open(&port::<Input>(name), move |event| {
        let got = match event {
            Event::ChannelVoice {
                channel,
                message,
                timestamp: at,
            } => (Got::ChannelVoice(channel, message), at),
            Event::System {
                message,
                timestamp: at,
            } => (Got::System(message), at),
            Event::Long {
                data,
                timestamp: at,
            } => (Got::Long(data.to_vec()), at),
            Event::Error { timestamp: at, .. } | Event::LongError { timestamp: at, .. } => {
                (Got::Other, at)
            }
            _ => (Got::Other, Duration::ZERO),
        };
        // The test may have ended: a send to a dropped receiver is the end.
        let _ = tx.send(got);
    })
    .expect("the input opens");
    (input, rx)
}

fn next(rx: &Receiver<(Got, Duration)>) -> (Got, Duration) {
    rx.recv_timeout(HANG_GUARD)
        .expect("the message arrives at the input")
}

/// **A Note On, a System message and a SysEx sent to an output arrive at the loopback's other
/// input unchanged, in order, with times that do not run backwards.**
#[test]
fn a_note_on_a_system_message_and_a_sysex_arrive_unchanged() {
    let pair = Pair::create("m");
    let (input, rx) = listen(&pair.b);
    let mut out = Output::open(&port::<Output>(&pair.a)).expect("the output opens");

    let Some(Message::ChannelVoice(channel, note_on)) = parse_exact(&[0x90, 0x3C, 0x64]) else {
        panic!("a Note On");
    };
    // Song Position Pointer: a system common message with two data bytes.
    let Some(Message::System(song_position)) = parse_exact(&[0xF2, 0x10, 0x20]) else {
        panic!("a Song Position Pointer");
    };
    let payload: Vec<u8> = vec![0x7D, 0x01, 0x02, 0x03, 0x04, 0x05];
    let sysex: Vec<U7> = payload
        .iter()
        .map(|&b| U7::new(b).expect("a 7-bit byte"))
        .collect();

    out.send_channel_voice(channel, &note_on).expect("note on");
    out.send_system(&song_position).expect("song position");
    out.send_sysex(Payload::from(&sysex[..]))
        .expect("the sysex is queued whole");

    let (first, t0) = next(&rx);
    assert_eq!(first, Got::ChannelVoice(channel, note_on));
    let (second, t1) = next(&rx);
    assert_eq!(second, Got::System(song_position));
    // A SysEx may arrive in more than one buffer; this one is six bytes, so it is one.
    let (third, t2) = next(&rx);
    let mut framed = vec![0xF0];
    framed.extend(&payload);
    framed.push(0xF7);
    assert_eq!(third, Got::Long(framed));
    assert!(t0 <= t1 && t1 <= t2, "{t0:?} {t1:?} {t2:?}");
    // The input has run for less than the hang guard when its last message arrives.
    assert!(t2 < HANG_GUARD, "{t2:?}");
    drop(out);
    input.close(CLOSE_BOUND).expect("the input closes");
}

/// How long a close of an input waits for the driver: generous, since a driver closes in
/// milliseconds, and only a hang is what it guards.
const CLOSE_BOUND: Duration = Duration::from_secs(10);

/// **`Input::close` takes its bound from the caller**: a close with a bound of no time looks at
/// each wait once and never waits, so it ends in `Ok` or in the wait it did not make (the worker,
/// a callback or the driver's confirmation); and a close with room to wait ends in `Ok`.
#[test]
fn an_input_close_takes_its_bound_from_the_caller() {
    {
        let pair = Pair::create("b");
        let (input, _rx) = listen(&pair.b);
        use tutti_winmm::Error;
        match input.close(Duration::ZERO) {
            Ok(()) | Err(Error::WorkerBusy | Error::HandlerBusy | Error::CloseNotConfirmed) => {}
            Err(other) => panic!("a close that waits for nothing: {other:?}"),
        }
    }
    let pair = Pair::create("c");
    let (input, _rx) = listen(&pair.b);
    input.close(CLOSE_BOUND).expect("a close with room to wait");
}

/// **An input that was opened and never started closes cleanly**: the close is confirmed, and
/// a drop frees the input's state.
#[test]
fn an_input_never_started_closes_cleanly() {
    let pair = Pair::create("n");
    let port = port::<Input>(&pair.b);
    Input::open(&port, |_| {})
        .expect("the input opens")
        .close(CLOSE_BOUND)
        .expect("an input never started closes");
    let sentinel = Arc::new(());
    let kept = Arc::clone(&sentinel);
    let input = Input::open(&port, move |_| {
        let _ = &kept;
    })
    .expect("the input opens again");
    drop(input);
    assert_eq!(Arc::strong_count(&sentinel), 1, "the drop leaked its state");
}

/// **An input receives nothing until it is started, and a second start does nothing**: a Note
/// On sent before `start` is not delivered, so the first message of the input is the one sent
/// after it. A second input, started (the service's ports take several clients), says when the
/// first Note On has reached the port.
#[test]
fn an_input_receives_nothing_before_it_is_started() {
    let pair = Pair::create("s");
    let (mut input, rx) = open_unstarted(&pair.b);
    let (witness, witnessed) = listen(&pair.b);
    let mut out = Output::open(&port::<Output>(&pair.a)).expect("the output opens");
    let note_on = |note: u8| match parse_exact(&[0x90, note, 0x64]) {
        Some(Message::ChannelVoice(channel, message)) => (channel, message),
        other => panic!("a Note On: {other:?}"),
    };
    let ((channel, before), (_, after)) = (note_on(0x3C), note_on(0x3E));

    out.send_channel_voice(channel, &before).expect("note on");
    assert_eq!(next(&witnessed).0, Got::ChannelVoice(channel, before));
    input.start().expect("the input starts");
    input.start().expect("a second start does nothing");
    out.send_channel_voice(channel, &after).expect("note on");

    assert_eq!(next(&rx).0, Got::ChannelVoice(channel, after));
    drop(out);
    witness.close(CLOSE_BOUND).expect("the witness closes");
    input.close(CLOSE_BOUND).expect("the input closes");
}

/// How many cycles the close measurements run.
const CYCLES: usize = 200;

/// **Q1: after `midiInClose` returns, `MIM_CLOSE` has already arrived** — counted over
/// `CYCLES` open and close cycles of a raw winmm input, with the crate out of it. The numbers
/// are printed (`--no-capture`).
#[test]
fn midi_in_close_has_delivered_mim_close_when_it_returns() {
    static CLOSES: AtomicUsize = AtomicUsize::new(0);
    extern "system" fn callback(_: HMIDIIN, message: u32, _: usize, _: usize, _: usize) {
        if message == MM_MIM_CLOSE {
            CLOSES.fetch_add(1, Ordering::SeqCst);
        }
    }
    let pair = Pair::create("r");
    // SAFETY: a plain count query.
    let count = unsafe { midiInGetNumDevs() };
    let index = (0..count)
        .find(|&i| {
            let mut caps = MIDIINCAPSW::default();
            // SAFETY: `caps` is writable and the size passed is its size.
            let code = unsafe {
                midiInGetDevCapsW(i as usize, &raw mut caps, size_of::<MIDIINCAPSW>() as u32)
            };
            let name = caps.szPname;
            let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            code == MMSYSERR_NOERROR && String::from_utf16_lossy(&name[..end]) == pair.b
        })
        .expect("winmm lists the loopback's input");
    let mut early = 0;
    for _ in 0..CYCLES {
        let before = CLOSES.load(Ordering::SeqCst);
        let mut handle: HMIDIIN = std::ptr::null_mut();
        // SAFETY: `handle` is a live out-pointer and the callback has the `MIDIINPROC`
        // signature; the instance value names no memory.
        let code = unsafe {
            midiInOpen(
                &raw mut handle,
                index,
                callback as *const () as usize,
                0,
                CALLBACK_FUNCTION,
            )
        };
        assert_eq!(code, MMSYSERR_NOERROR, "midiInOpen");
        // SAFETY: `handle` is the input just opened, closed once.
        let code = unsafe { midiInClose(handle) };
        assert_eq!(code, MMSYSERR_NOERROR, "midiInClose");
        if CLOSES.load(Ordering::SeqCst) > before {
            early += 1;
        }
    }
    println!("Q1 raw midiInClose: MIM_CLOSE had arrived on return in {early} of {CYCLES} cycles");
    assert_eq!(
        early, CYCLES,
        "MIM_CLOSE had arrived on return in {early} of {CYCLES} cycles"
    );
}

/// **Q1: `Input::close` returns `Ok` and a plain drop frees the input's state at once**: over
/// `CYCLES` cycles of each, a close that was not confirmed is an `Err`, and a drop that leaked
/// leaves its handler alive. The numbers are printed (`--no-capture`).
#[test]
fn an_input_closes_confirmed_and_a_drop_frees_its_state() {
    let pair = Pair::create("c");
    let port = port::<Input>(&pair.b);
    let sentinel = Arc::new(());
    let (mut unconfirmed, mut leaked) = (0, 0);
    for _ in 0..CYCLES {
        let kept = Arc::clone(&sentinel);
        let mut input = Input::open(&port, move |_| {
            let _ = &kept;
        })
        .expect("the input opens");
        input.start().expect("the input starts");
        if input.close(CLOSE_BOUND).is_err() {
            unconfirmed += 1;
        }
    }
    // Each state a close leaked keeps its handler's clone of the sentinel.
    let close_leaks = Arc::strong_count(&sentinel) - 1;
    for _ in 0..CYCLES {
        let kept = Arc::clone(&sentinel);
        let mut input = Input::open(&port, move |_| {
            let _ = &kept;
        })
        .expect("the input opens");
        input.start().expect("the input starts");
        let before = Arc::strong_count(&sentinel);
        drop(input);
        if Arc::strong_count(&sentinel) >= before {
            leaked += 1;
        }
    }
    println!(
        "Q1 Input::close: {unconfirmed} of {CYCLES} not confirmed, {close_leaks} leaked; \
         drop: {leaked} of {CYCLES} leaked its state (handler still alive on return)"
    );
    assert_eq!(close_leaks, 0, "{close_leaks} of {CYCLES} closes leaked");
    assert_eq!(
        unconfirmed, 0,
        "{unconfirmed} of {CYCLES} closes were not confirmed"
    );
    assert_eq!(leaked, 0, "{leaked} of {CYCLES} drops leaked");
}

/// **A handler that panics loses its event and every later one, each counted one `lost`**, and
/// `panicked` reads the blown fuse. Three Note Ons are sent; the handler panics on the first.
#[test]
fn a_panicking_handler_loses_its_event_and_every_later_one() {
    let pair = Pair::create("p");
    let (tx, called) = channel();
    let mut input = Input::open(&port::<Input>(&pair.b), move |_| {
        // The test may have ended: a send to a dropped receiver is the end.
        let _ = tx.send(());
        panic!("the handler of a test panics on its first event");
    })
    .expect("the input opens");
    input.start().expect("the input starts");
    let mut out = Output::open(&port::<Output>(&pair.a)).expect("the output opens");
    let Some(Message::ChannelVoice(channel, note_on)) = parse_exact(&[0x90, 0x3C, 0x64]) else {
        panic!("a Note On");
    };
    for _ in 0..3 {
        out.send_channel_voice(channel, &note_on).expect("note on");
    }
    called
        .recv_timeout(HANG_GUARD)
        .expect("the handler is called once");
    // The two later events never reach the handler, so the count is what is waited on, up to
    // the hang guard.
    let guard = Instant::now() + HANG_GUARD;
    while input.losses() != Losses::lost(3) {
        assert!(
            Instant::now() < guard,
            "the three events are counted lost, got {:?}",
            input.losses()
        );
        std::thread::yield_now();
    }
    assert!(input.has_panicked());
    drop(out);
    input.close(CLOSE_BOUND).expect("the input closes");
}
