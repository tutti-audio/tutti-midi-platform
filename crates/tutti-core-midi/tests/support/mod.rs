//! What the tests share: the macOS release, unique names
//! and the cases of a test that runs on the process's main thread. Each test binary
//! (and the unit tests, through `#[path]`) takes the pieces it uses.
#![allow(
    dead_code,
    unreachable_pub,
    unused_macros,
    unused_imports,
    reason = "each test uses some of the pieces"
)]

use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Why the running case did no check, when it did none: set by [`skip`], reported and
/// cleared by [`main_thread_cases`].
static SKIPPED: Mutex<Option<String>> = Mutex::new(None);

/// Records that the running case checked nothing, because `reason`. A case that
/// returns early passes, so the line it prints is the only sign that nothing ran: it
/// goes to the output of the run as `test <case> ... ok (skipped: <reason>)`.
pub fn skip(reason: &str) {
    println!("skipped: {reason}");
    *SKIPPED.lock().unwrap_or_else(|e| e.into_inner()) = Some(reason.to_owned());
}

/// The major version of the macOS the process runs on (15 for macOS 15.x), from
/// `sw_vers -productVersion`; `None` off macOS, where the command does not exist.
pub fn macos_major() -> Option<u32> {
    let out = Command::new("sw_vers")
        .arg("-productVersion")
        .output()
        .ok()?;
    String::from_utf8(out.stdout)
        .ok()?
        .trim()
        .split('.')
        .next()?
        .parse()
        .ok()
}

/// How long a test waits for CoreMIDI's server to be reachable: it fails a client
/// creation (-304) while it restarts, which it does after the last client of the
/// system has left, and posts no notification a process with no client could wait on.
/// The bound only guards a hang.
pub const SERVER_WAIT: Duration = Duration::from_secs(20);

/// How long [`attempts`] waits between two calls.
const RETRY_PAUSE: Duration = Duration::from_millis(10);

/// Calls `attempt` until it succeeds, for at most `bound`: the test's own retry, since
/// the binding makes each call once. CoreMIDI is seen to refuse a creation for a
/// while (the server restarting, other processes creating endpoints) and accept it
/// later. An error `retry` rejects is returned at once.
pub fn attempts<T, E>(
    bound: Duration,
    retry: impl Fn(&E) -> bool,
    mut attempt: impl FnMut() -> Result<T, E>,
) -> Result<T, E> {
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

/// `<prefix>_<pid>_<n>`: unique across the processes a test run starts (the
/// process id) and across the calls of one process (a counter), for a name the OS
/// shares, such as a MIDI endpoint.
pub fn unique_name(prefix: &str) -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    format!(
        "{prefix}_{}_{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// Runs `cases` as a `harness = false` test target does, on the process's main
/// thread: the default harness spawns a thread per test.
///
/// It answers the command line nextest drives a libtest binary with: `--list`
/// prints one `<case>: test` line per case and runs nothing, and `<case>
/// --exact` runs that case alone, exiting non-zero when it panics. With no case
/// named every case runs, as `cargo test` does.
pub fn main_thread_cases(cases: &[(&str, fn())]) {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--list") {
        if !args.iter().any(|a| a == "--ignored") {
            for (name, _) in cases {
                println!("{name}: test");
            }
        }
        return;
    }
    let exact = args.iter().any(|a| a == "--exact");
    let filters: Vec<&str> = args
        .iter()
        .filter(|a| !a.starts_with('-'))
        .map(String::as_str)
        .collect();
    for (name, case) in cases {
        let chosen = filters.is_empty()
            || filters
                .iter()
                .any(|f| if exact { name == f } else { name.contains(f) });
        if chosen {
            case();
            match SKIPPED.lock().unwrap_or_else(|e| e.into_inner()).take() {
                Some(reason) => println!("test {name} ... ok (skipped: {reason})"),
                None => println!("test {name} ... ok"),
            }
        }
    }
}

/// The list [`main_thread_cases`] takes: each function named, paired with its own
/// name from `stringify!`.
macro_rules! cases {
    ($($(#[$meta:meta])* $case:ident),* $(,)?) => {
        &[$($(#[$meta])* (stringify!($case), $case as fn())),*]
    };
}
pub(crate) use cases;

/// A Function Block as an operating system holds it: each field as its number,
/// reserved values among them.
#[derive(Clone, Copy)]
pub struct OsFunctionBlock {
    pub active: bool,
    pub id: u8,
    pub direction: u8,
    pub ui_hint: tutti_ump::function_block::UserInterfaceHint,
    pub midi1: u8,
    pub first_group: u8,
    pub groups_spanned: u8,
    pub midi_ci_version: u8,
    pub max_sysex8_streams: tutti_ump::sysex8::MaxStreams,
}

impl OsFunctionBlock {
    /// The block `id`: bidirectional, one Group from the first, no MIDI 1.0 port,
    /// no MIDI-CI version and no SysEx 8 streams.
    pub fn base(id: u8) -> Self {
        Self {
            active: true,
            id,
            direction: 3,
            ui_hint: tutti_ump::function_block::UserInterfaceHint::Both,
            midi1: 0,
            first_group: 0,
            groups_spanned: 1,
            midi_ci_version: 0,
            max_sysex8_streams: tutti_ump::sysex8::MaxStreams::new(0),
        }
    }

    /// The block as the wire reads its numbers (a value the spec reserves is kept as
    /// the field's reserved raw; `0` is no MIDI 1.0 port and no MIDI-CI version).
    pub fn info(self) -> tutti_ump::function_block::Info {
        use tutti_ump::reserved::MaybeReserved;
        tutti_ump::function_block::Info {
            active: self.active,
            number: MaybeReserved::from_raw(self.id),
            direction: MaybeReserved::from_raw(self.direction),
            user_interface_hint: self.ui_hint,
            midi1: (self.midi1 != 0).then(|| MaybeReserved::from_raw(self.midi1)),
            first_group: MaybeReserved::from_raw(self.first_group),
            groups_spanned: MaybeReserved::from_raw(self.groups_spanned),
            midi_ci_version: (self.midi_ci_version != 0)
                .then(|| MaybeReserved::from_raw(self.midi_ci_version)),
            max_sysex8_streams: self.max_sysex8_streams,
        }
    }
}
