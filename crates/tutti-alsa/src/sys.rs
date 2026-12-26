//! Raw declarations for the part of ALSA's sequencer and **UMP** API
//! (alsa-lib >= 1.2.10) that `alsa-sys` does not bind.
//!
//! Not a general ALSA binding: it declares the functions, types and constants
//! the UMP path calls, with alsa-lib's C names so they can be looked up in its
//! headers. Private to the crate: the safe handles above it are the only
//! callers, and each `unsafe` call is argued where it is made.
//!
//! # The struct is measured, not guessed
//!
//! [`snd_seq_ump_event_t`] mirrors a C struct whose last member is a union. A
//! wrong layout is not a compile error, it is silent memory corruption. Every
//! offset was read off the real header with `offsetof` on the target
//! (alsa-lib 1.2.14, x86_64), and compile-time asserts below re-check them.
//!
//! # Version floors
//!
//! Everything declared here needs alsa-lib 1.2.10, reported by `build.rs` as
//! `cfg(alsa_ump)` (and `DEP_ASOUND_ALSA_UMP` to dependents). The record setters
//! (`snd_ump_endpoint_info_set_*`, `snd_ump_block_info_set_*`) and the calls that
//! publish a record need 1.2.13, reported as `cfg(alsa_ump_create)`
//! (`DEP_ASOUND_ALSA_UMP_CREATE`), and are declared only there.

#![allow(
    non_camel_case_types,
    reason = "FFI type names mirror alsa-lib's C spelling, so a reader can grep the header"
)]

use std::os::raw::{c_char, c_int, c_short, c_uchar, c_uint, c_ushort, c_void};

/// Opaque sequencer handle.
#[derive(Debug)]
pub(crate) enum snd_seq_t {}

/// Opaque `snd_ump_block_info_t`. Accessed only through its getters, so the
/// layout never needs to be declared — the reason those are preferred over
/// declaring the struct.
#[derive(Debug)]
pub(crate) enum snd_ump_block_info_t {}

/// Opaque `snd_ump_endpoint_info_t`, by its getters like the block record.
#[derive(Debug)]
pub(crate) enum snd_ump_endpoint_info_t {}

/// Opaque `snd_seq_client_info_t`.
#[derive(Debug)]
pub(crate) enum snd_seq_client_info_t {}

/// Opaque `snd_seq_port_info_t`.
#[derive(Debug)]
pub(crate) enum snd_seq_port_info_t {}

/// Opaque `snd_seq_queue_status_t`.
#[derive(Debug)]
pub(crate) enum snd_seq_queue_status_t {}

/// Opaque `snd_seq_client_pool_t`.
#[derive(Debug)]
pub(crate) enum snd_seq_client_pool_t {}

/// `snd_seq_real_time_t`: a time on a queue's real-time clock.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct snd_seq_real_time_t {
    /// Whole seconds.
    pub tv_sec: c_uint,
    /// Nanoseconds past the second.
    pub tv_nsec: c_uint,
}

/// A sequencer address: `(client, port)`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct snd_seq_addr_t {
    /// Sequencer client id.
    pub client: u8,
    /// Port number within the client.
    pub port: u8,
}

/// A UMP sequencer event.
///
/// Layout mirrors alsa-lib's `snd_seq_ump_event_t` exactly — same prefix as the
/// legacy `snd_seq_event_t`, with the data union widened to carry four UMP
/// words. Measured offsets (x86_64, alsa-lib 1.2.14):
///
/// ```text
/// type 0  flags 1  tag 2  queue 3  time 4..12  source 12  dest 14  ump 16..32
/// size 32, align 4
/// ```
///
/// `time` is declared as an opaque 8-byte blob rather than the real
/// `snd_seq_timestamp_t` union. A sent event is "direct" (no queue), so the
/// field is zero; a received one carries the port's timestamp, read through
/// [`real_time`](snd_seq_ump_event_t::real_time) when `flags` say it is real
/// time. Declaring the union would be layout risk for nothing.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct snd_seq_ump_event_t {
    /// Event type (`SND_SEQ_EVENT_*`).
    pub type_: u8,
    /// Event flags; timestamp and queue modes.
    pub flags: u8,
    /// Application-defined tag.
    pub tag: u8,
    /// Queue id; `SND_SEQ_QUEUE_DIRECT` for immediate dispatch.
    pub queue: u8,
    /// `snd_seq_timestamp_t`: a union of a tick and a [`snd_seq_real_time_t`].
    /// Read through [`snd_seq_ump_event_t::real_time`].
    pub time: [u8; 8],
    /// Sending address.
    pub source: snd_seq_addr_t,
    /// Destination address.
    pub dest: snd_seq_addr_t,
    /// The UMP words. A message is 1–4 of them; the rest are zero.
    pub ump: [u32; 4],
}

impl snd_seq_ump_event_t {
    /// The event's timestamp on its queue's real-time clock, when `flags` mark
    /// it as one (`SND_SEQ_TIME_STAMP_REAL`; a tick stamp, or none, is `None`).
    #[must_use]
    pub(crate) fn real_time(&self) -> Option<snd_seq_real_time_t> {
        real_time_of(self.flags, &self.time)
    }
}

impl Default for snd_seq_ump_event_t {
    /// The "unset" event the send path fills in: every field zero.
    fn default() -> Self {
        Self {
            type_: 0,
            flags: 0,
            tag: 0,
            queue: 0,
            time: [0; 8],
            source: snd_seq_addr_t::default(),
            dest: snd_seq_addr_t::default(),
            ump: [0; 4],
        }
    }
}

/// A legacy `snd_seq_event_t`: the UMP event's prefix, with a 12-byte data
/// union. Size 28 (asserted below); declared with byte fields only, and the
/// union's members are read and written by offset (`legacy.rs`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct snd_seq_event_t {
    /// Event type (`SND_SEQ_EVENT_*`).
    pub type_: u8,
    /// Event flags.
    pub flags: u8,
    /// Application-defined tag.
    pub tag: u8,
    /// Queue id.
    pub queue: u8,
    /// `snd_seq_timestamp_t`, opaque.
    pub time: [u8; 8],
    /// Sending address.
    pub source: snd_seq_addr_t,
    /// Destination address.
    pub dest: snd_seq_addr_t,
    /// The data union's bytes: a note (`channel, note, velocity, off, duration`),
    /// a control (`channel, 3 pad, param, value`) or, for a variable-length
    /// event, an external length and pointer (`snd_seq_ev_ext_t`, packed).
    pub data: [u8; 12],
}

impl snd_seq_event_t {
    /// The event's timestamp on its queue's real-time clock, when `flags` mark
    /// it as one (a tick stamp, or none, is `None`).
    #[must_use]
    pub(crate) fn real_time(&self) -> Option<snd_seq_real_time_t> {
        real_time_of(self.flags, &self.time)
    }
}

/// The real-time stamp in an event's `time` blob, when its `flags` say it is one.
fn real_time_of(flags: u8, time: &[u8; 8]) -> Option<snd_seq_real_time_t> {
    if flags & SND_SEQ_TIME_STAMP_MASK != SND_SEQ_TIME_STAMP_REAL {
        return None;
    }
    let word = |at: usize| u32::from_ne_bytes([time[at], time[at + 1], time[at + 2], time[at + 3]]);
    Some(snd_seq_real_time_t {
        tv_sec: word(0),
        tv_nsec: word(4),
    })
}

/// `SND_SEQ_EVENT_NOTE`: One event for a Note On and the Note Off that follows it after a duration.
pub(crate) const SND_SEQ_EVENT_NOTE: u8 = 5;
/// `SND_SEQ_EVENT_NOTEON`.
pub(crate) const SND_SEQ_EVENT_NOTEON: u8 = 6;
/// `SND_SEQ_EVENT_NOTEOFF`.
pub(crate) const SND_SEQ_EVENT_NOTEOFF: u8 = 7;
/// `SND_SEQ_EVENT_KEYPRESS`: key pressure (aftertouch).
pub(crate) const SND_SEQ_EVENT_KEYPRESS: u8 = 8;
/// `SND_SEQ_EVENT_CONTROLLER`.
pub(crate) const SND_SEQ_EVENT_CONTROLLER: u8 = 10;
/// `SND_SEQ_EVENT_PGMCHANGE`: program change.
pub(crate) const SND_SEQ_EVENT_PGMCHANGE: u8 = 11;
/// `SND_SEQ_EVENT_CHANPRESS`: channel pressure.
pub(crate) const SND_SEQ_EVENT_CHANPRESS: u8 = 12;
/// `SND_SEQ_EVENT_PITCHBEND`: The value is signed, -8192 to 8191 about the centre.
pub(crate) const SND_SEQ_EVENT_PITCHBEND: u8 = 13;
/// `SND_SEQ_EVENT_CONTROL14`: a 14 bit controller value.
pub(crate) const SND_SEQ_EVENT_CONTROL14: u8 = 14;
/// `SND_SEQ_EVENT_NONREGPARAM`: a 14 bit NRPN.
pub(crate) const SND_SEQ_EVENT_NONREGPARAM: u8 = 15;
/// `SND_SEQ_EVENT_REGPARAM`: a 14 bit RPN.
pub(crate) const SND_SEQ_EVENT_REGPARAM: u8 = 16;
/// `SND_SEQ_EVENT_SONGPOS`: Song Position Pointer.
pub(crate) const SND_SEQ_EVENT_SONGPOS: u8 = 20;
/// `SND_SEQ_EVENT_SONGSEL`: Song Select.
pub(crate) const SND_SEQ_EVENT_SONGSEL: u8 = 21;
/// `SND_SEQ_EVENT_QFRAME`: MIDI time code quarter frame.
pub(crate) const SND_SEQ_EVENT_QFRAME: u8 = 22;
/// `SND_SEQ_EVENT_START`: MIDI Real Time Start, and the control event that starts a queue.
pub(crate) const SND_SEQ_EVENT_START: u8 = 30;
/// `SND_SEQ_EVENT_CONTINUE`: MIDI Real Time Continue.
pub(crate) const SND_SEQ_EVENT_CONTINUE: u8 = 31;
/// `SND_SEQ_EVENT_STOP`: MIDI Real Time Stop.
pub(crate) const SND_SEQ_EVENT_STOP: u8 = 32;
/// `SND_SEQ_EVENT_CLOCK`: MIDI Real Time Clock.
pub(crate) const SND_SEQ_EVENT_CLOCK: u8 = 36;
/// `SND_SEQ_EVENT_TUNE_REQUEST`.
pub(crate) const SND_SEQ_EVENT_TUNE_REQUEST: u8 = 40;
/// `SND_SEQ_EVENT_RESET`: System Reset.
pub(crate) const SND_SEQ_EVENT_RESET: u8 = 41;
/// `SND_SEQ_EVENT_SENSING`: active sensing.
pub(crate) const SND_SEQ_EVENT_SENSING: u8 = 42;
/// `SND_SEQ_EVENT_SYSEX`: A System Exclusive message, of any length.
pub(crate) const SND_SEQ_EVENT_SYSEX: u8 = 130;
/// `SND_SEQ_EVENT_LENGTH_VARIABLE`: the event's data is an external length and pointer.
pub(crate) const SND_SEQ_EVENT_LENGTH_VARIABLE: u8 = 1 << 2;
/// `SND_SEQ_EVENT_LENGTH_MASK`.
pub(crate) const SND_SEQ_EVENT_LENGTH_MASK: u8 = 3 << 2;

// --- Constants -------------------------------------------------------------

/// `SND_SEQ_OPEN_DUPLEX` — read and write.
pub(crate) const SND_SEQ_OPEN_DUPLEX: c_int = 3;
/// Non-blocking open.
pub(crate) const SND_SEQ_NONBLOCK: c_int = 1;

/// `SND_SEQ_CLIENT_LEGACY_MIDI` — the client speaks legacy byte events, not UMP.
pub(crate) const SND_SEQ_CLIENT_LEGACY_MIDI: c_int = 0;
/// `SND_SEQ_CLIENT_UMP_MIDI_1_0` — the client speaks UMP with MIDI 1.0 protocol.
pub(crate) const SND_SEQ_CLIENT_UMP_MIDI_1_0: c_int = 1;
/// `SND_SEQ_CLIENT_UMP_MIDI_2_0` — the client speaks UMP with MIDI 2.0 protocol.
pub(crate) const SND_SEQ_CLIENT_UMP_MIDI_2_0: c_int = 2;

/// `SND_SEQ_EVENT_CLIENT_START` — announced when a client opens; the event's data
/// begins with its `snd_seq_addr_t`.
pub(crate) const SND_SEQ_EVENT_CLIENT_START: u8 = 60;
/// `SND_SEQ_EVENT_CLIENT_EXIT` — announced when a client closes; the event's data
/// begins with its `snd_seq_addr_t`.
pub(crate) const SND_SEQ_EVENT_CLIENT_EXIT: u8 = 61;
/// `SND_SEQ_EVENT_CLIENT_CHANGE` — announced when a client sets its info (its
/// name among it); the data begins with its address.
pub(crate) const SND_SEQ_EVENT_CLIENT_CHANGE: u8 = 62;
/// `SND_SEQ_EVENT_PORT_START` — announced when a port is created; the data begins
/// with its address.
pub(crate) const SND_SEQ_EVENT_PORT_START: u8 = 63;
/// `SND_SEQ_EVENT_PORT_EXIT` — announced when a port is deleted; the data begins
/// with its address.
pub(crate) const SND_SEQ_EVENT_PORT_EXIT: u8 = 64;
/// `SND_SEQ_EVENT_PORT_CHANGE` — announced when a port's info is set (its name or
/// capabilities); the data begins with its address.
pub(crate) const SND_SEQ_EVENT_PORT_CHANGE: u8 = 65;
/// `SND_SEQ_EVENT_PORT_SUBSCRIBED` — announced when ports are connected; the data is a
/// `snd_seq_connect_t` (sender address, then destination address).
pub(crate) const SND_SEQ_EVENT_PORT_SUBSCRIBED: u8 = 66;
/// `SND_SEQ_EVENT_PORT_UNSUBSCRIBED` — announced when ports are disconnected; the data is a
/// `snd_seq_connect_t`.
pub(crate) const SND_SEQ_EVENT_PORT_UNSUBSCRIBED: u8 = 67;
/// `SND_SEQ_EVENT_UMP_EP_CHANGE` — a client's UMP Endpoint info changed; the data is a
/// `snd_seq_ev_ump_notify_t` (client, block).
pub(crate) const SND_SEQ_EVENT_UMP_EP_CHANGE: u8 = 68;
/// `SND_SEQ_EVENT_UMP_BLOCK_CHANGE` — a client's UMP Block info changed; the data is a
/// `snd_seq_ev_ump_notify_t`.
pub(crate) const SND_SEQ_EVENT_UMP_BLOCK_CHANGE: u8 = 69;

/// `SND_SEQ_ADDRESS_SUBSCRIBERS` — deliver to everything subscribed to the
/// sending port, rather than to one named address.
///
/// This is the correct `dest` for a port that used `snd_seq_connect_to`: naming
/// the destination explicitly *on top of* a subscription is rejected with
/// `-EINVAL`.
pub(crate) const SND_SEQ_ADDRESS_SUBSCRIBERS: u8 = 254;

/// `SND_SEQ_EVENT_UMP`: the `flags` bit that makes an event a UMP packet event (alsa-lib's
/// `snd_seq_ev_is_ump`); its `type` is unused. The kernel translates it for a destination that
/// is not a UMP client.
pub(crate) const SND_SEQ_EVENT_UMP: u8 = 1 << 5;
/// `SND_SEQ_TIME_STAMP_MASK`: the bit of an event's `flags` that says whether
/// `time` is a tick or a real time.
pub(crate) const SND_SEQ_TIME_STAMP_MASK: u8 = 1 << 0;

/// `SND_SEQ_TIME_STAMP_REAL`: `time` is a [`snd_seq_real_time_t`].
pub(crate) const SND_SEQ_TIME_STAMP_REAL: u8 = 1 << 0;

/// `SND_SEQ_QUEUE_DIRECT` — dispatch immediately instead of scheduling.
///
/// Must be set explicitly: a zeroed `queue` field means queue 0, a real queue
/// this client never created, and the send fails.
pub(crate) const SND_SEQ_QUEUE_DIRECT: u8 = 253;

/// `SND_SEQ_PORT_CAP_READ`: Data can be read from the port.
pub(crate) const SND_SEQ_PORT_CAP_READ: c_uint = 1 << 0;
/// `SND_SEQ_PORT_CAP_WRITE`: Data can be sent to the port.
pub(crate) const SND_SEQ_PORT_CAP_WRITE: c_uint = 1 << 1;
/// `SND_SEQ_PORT_CAP_SYNC_READ`: The synchronisation bit of the read direction.
pub(crate) const SND_SEQ_PORT_CAP_SYNC_READ: c_uint = 1 << 2;
/// `SND_SEQ_PORT_CAP_SYNC_WRITE`: The synchronisation bit of the write direction.
pub(crate) const SND_SEQ_PORT_CAP_SYNC_WRITE: c_uint = 1 << 3;
/// `SND_SEQ_PORT_CAP_DUPLEX`: Reading and writing go together.
pub(crate) const SND_SEQ_PORT_CAP_DUPLEX: c_uint = 1 << 4;
/// `SND_SEQ_PORT_CAP_SUBS_READ`: Others may subscribe to what the port sends.
pub(crate) const SND_SEQ_PORT_CAP_SUBS_READ: c_uint = 1 << 5;
/// `SND_SEQ_PORT_CAP_SUBS_WRITE`: Others may subscribe the port to what they send.
pub(crate) const SND_SEQ_PORT_CAP_SUBS_WRITE: c_uint = 1 << 6;
/// `SND_SEQ_PORT_CAP_NO_EXPORT`: No third client may connect the port.
pub(crate) const SND_SEQ_PORT_CAP_NO_EXPORT: c_uint = 1 << 7;
/// `SND_SEQ_PORT_CAP_INACTIVE`: The port is there and not in use.
pub(crate) const SND_SEQ_PORT_CAP_INACTIVE: c_uint = 1 << 8;
/// `SND_SEQ_PORT_CAP_UMP_ENDPOINT`: The port that stands for a whole UMP Endpoint.
pub(crate) const SND_SEQ_PORT_CAP_UMP_ENDPOINT: c_uint = 1 << 9;

/// `SND_SEQ_PORT_TYPE_SPECIFIC`: What passes through the port means something only to its device.
pub(crate) const SND_SEQ_PORT_TYPE_SPECIFIC: c_uint = 1 << 0;
/// `SND_SEQ_PORT_TYPE_MIDI_GENERIC`: The port takes MIDI.
pub(crate) const SND_SEQ_PORT_TYPE_MIDI_GENERIC: c_uint = 1 << 1;
/// `SND_SEQ_PORT_TYPE_MIDI_GM`: The device follows General MIDI.
pub(crate) const SND_SEQ_PORT_TYPE_MIDI_GM: c_uint = 1 << 2;
/// `SND_SEQ_PORT_TYPE_MIDI_GS`: The device follows Roland's GS.
pub(crate) const SND_SEQ_PORT_TYPE_MIDI_GS: c_uint = 1 << 3;
/// `SND_SEQ_PORT_TYPE_MIDI_XG`: The device follows Yamaha's XG.
pub(crate) const SND_SEQ_PORT_TYPE_MIDI_XG: c_uint = 1 << 4;
/// `SND_SEQ_PORT_TYPE_MIDI_MT32`: The device behaves as a Roland MT-32.
pub(crate) const SND_SEQ_PORT_TYPE_MIDI_MT32: c_uint = 1 << 5;
/// `SND_SEQ_PORT_TYPE_MIDI_GM2`: The device follows General MIDI 2.
pub(crate) const SND_SEQ_PORT_TYPE_MIDI_GM2: c_uint = 1 << 6;
/// `SND_SEQ_PORT_TYPE_MIDI_UMP`: The port carries Universal MIDI Packets.
pub(crate) const SND_SEQ_PORT_TYPE_MIDI_UMP: c_uint = 1 << 7;
/// `SND_SEQ_PORT_TYPE_SYNTH`: The port takes the sequencer's sample events (`SND_SEQ_EVENT_SAMPLE_xxx`), which are not MIDI.
pub(crate) const SND_SEQ_PORT_TYPE_SYNTH: c_uint = 1 << 10;
/// `SND_SEQ_PORT_TYPE_DIRECT_SAMPLE`: Instruments load into the port by `SND_SEQ_EVENT_INSTR_xxx` events sent directly.
pub(crate) const SND_SEQ_PORT_TYPE_DIRECT_SAMPLE: c_uint = 1 << 11;
/// `SND_SEQ_PORT_TYPE_SAMPLE`: Instruments load into the port by `SND_SEQ_EVENT_INSTR_xxx` events, sent directly or through a queue.
pub(crate) const SND_SEQ_PORT_TYPE_SAMPLE: c_uint = 1 << 12;
/// `SND_SEQ_PORT_TYPE_HARDWARE`: The port of a physical device.
pub(crate) const SND_SEQ_PORT_TYPE_HARDWARE: c_uint = 1 << 16;
/// `SND_SEQ_PORT_TYPE_SOFTWARE`: A port made by a program or driver alone.
pub(crate) const SND_SEQ_PORT_TYPE_SOFTWARE: c_uint = 1 << 17;
/// `SND_SEQ_PORT_TYPE_SYNTHESIZER`: What is sent to the port is made into sound.
pub(crate) const SND_SEQ_PORT_TYPE_SYNTHESIZER: c_uint = 1 << 18;
/// `SND_SEQ_PORT_TYPE_PORT`: A connector to whatever is plugged in, as a DIN socket is.
pub(crate) const SND_SEQ_PORT_TYPE_PORT: c_uint = 1 << 19;
/// `SND_SEQ_PORT_TYPE_APPLICATION`: A program's own port, such as a sequencer's or an editor's.
pub(crate) const SND_SEQ_PORT_TYPE_APPLICATION: c_uint = 1 << 20;

// --- Functions -------------------------------------------------------------

// Only declared when `build.rs` found alsa-lib >= 1.2.10 (`cfg(alsa_ump)`); the
// types and constants above stay unconditional.
#[cfg(alsa_ump)]
unsafe extern "C" {
    // Client lifecycle.
    /// Open a sequencer client handle; `streams` and `mode` are alsa-lib's `SND_SEQ_OPEN_*` / `SND_SEQ_NONBLOCK` flags.
    pub(crate) fn snd_seq_open(
        seq: *mut *mut snd_seq_t,
        name: *const c_char,
        streams: c_int,
        mode: c_int,
    ) -> c_int;
    /// Close a client opened by `snd_seq_open`.
    pub(crate) fn snd_seq_close(seq: *mut snd_seq_t) -> c_int;
    /// This client's id on the sequencer.
    pub(crate) fn snd_seq_client_id(seq: *mut snd_seq_t) -> c_int;
    /// Set the name other clients see for this client.
    pub(crate) fn snd_seq_set_client_name(seq: *mut snd_seq_t, name: *const c_char) -> c_int;

    /// Declare this client's MIDI version — `SND_SEQ_CLIENT_UMP_MIDI_2_0` here.
    /// **This is what makes the client a UMP client** rather than a legacy one.
    /// @@ALSA_1.2.10
    pub(crate) fn snd_seq_set_client_midi_version(
        seq: *mut snd_seq_t,
        midi_version: c_int,
    ) -> c_int;

    /// Enable kernel UMP↔legacy conversion, so a UMP client can talk to legacy
    /// ports (and vice versa) without either side knowing. Kernel ≥ 6.5.
    /// @@ALSA_1.2.10
    pub(crate) fn snd_seq_set_client_ump_conversion(seq: *mut snd_seq_t, enable: c_int) -> c_int;

    // Ports.
    /// Create a port with `caps` (`SND_SEQ_PORT_CAP_*`) and `type_` (`SND_SEQ_PORT_TYPE_*`); returns the port number or a negative error.
    pub(crate) fn snd_seq_create_simple_port(
        seq: *mut snd_seq_t,
        name: *const c_char,
        caps: c_uint,
        type_: c_uint,
    ) -> c_int;
    /// Delete this client's port `port`.
    pub(crate) fn snd_seq_delete_simple_port(seq: *mut snd_seq_t, port: c_int) -> c_int;
    /// Subscribe `my_port` to events sent by `src_client:src_port`.
    pub(crate) fn snd_seq_connect_from(
        seq: *mut snd_seq_t,
        my_port: c_int,
        src_client: c_int,
        src_port: c_int,
    ) -> c_int;
    /// Subscribe `dest_client:dest_port` to events sent by `my_port`.
    pub(crate) fn snd_seq_connect_to(
        seq: *mut snd_seq_t,
        my_port: c_int,
        dest_client: c_int,
        dest_port: c_int,
    ) -> c_int;
    /// Remove the subscription of `my_port` to `src_client:src_port`.
    pub(crate) fn snd_seq_disconnect_from(
        seq: *mut snd_seq_t,
        my_port: c_int,
        src_client: c_int,
        src_port: c_int,
    ) -> c_int;
    /// Remove the subscription of `dest_client:dest_port` to `my_port`.
    pub(crate) fn snd_seq_disconnect_to(
        seq: *mut snd_seq_t,
        my_port: c_int,
        dest_client: c_int,
        dest_port: c_int,
    ) -> c_int;

    // UMP event I/O. @@ALSA_1.2.10
    /// Read one UMP event. Returns `-EAGAIN` when the queue is empty (the client is
    /// opened non-blocking).
    ///
    /// The event is owned by alsa-lib and valid only until the next call — it
    /// must be copied out, never retained.
    pub(crate) fn snd_seq_ump_event_input(
        seq: *mut snd_seq_t,
        ev: *mut *mut snd_seq_ump_event_t,
    ) -> c_int;
    /// How many poll descriptors the client needs for `events` (`POLLIN`).
    pub(crate) fn snd_seq_poll_descriptors_count(seq: *mut snd_seq_t, events: c_short) -> c_int;
    /// Fill `pfds` (an array of `struct pollfd`, `space` long) for `events`;
    /// returns how many it filled.
    pub(crate) fn snd_seq_poll_descriptors(
        seq: *mut snd_seq_t,
        pfds: *mut c_void,
        space: c_uint,
        events: c_short,
    ) -> c_int;
    /// The events a `poll` on the descriptors returned, from `pfds` (`nfds` of them);
    /// `-EINVAL` unless there is exactly one.
    pub(crate) fn snd_seq_poll_descriptors_revents(
        seq: *mut snd_seq_t,
        pfds: *mut c_void,
        nfds: c_uint,
        revents: *mut c_ushort,
    ) -> c_int;
    /// Send one UMP event immediately, bypassing the queue.
    pub(crate) fn snd_seq_ump_event_output_direct(
        seq: *mut snd_seq_t,
        ev: *mut snd_seq_ump_event_t,
    ) -> c_int;

    /// Read one legacy event. Returns `-EAGAIN` when the queue is empty (the
    /// client is opened non-blocking). The event is owned by alsa-lib and valid
    /// only until the next call; a variable-length event's bytes likewise.
    pub(crate) fn snd_seq_event_input(seq: *mut snd_seq_t, ev: *mut *mut snd_seq_event_t) -> c_int;
    /// Send one legacy event immediately, bypassing the queue.
    pub(crate) fn snd_seq_event_output_direct(
        seq: *mut snd_seq_t,
        ev: *mut snd_seq_event_t,
    ) -> c_int;

    // Client enumeration.
    /// Allocate a client-info record; free it with `snd_seq_client_info_free`.
    pub(crate) fn snd_seq_client_info_malloc(ptr: *mut *mut snd_seq_client_info_t) -> c_int;
    /// Free a record from `snd_seq_client_info_malloc`.
    pub(crate) fn snd_seq_client_info_free(ptr: *mut snd_seq_client_info_t);
    /// Set the client id a query starts from (`-1` for the first).
    pub(crate) fn snd_seq_client_info_set_client(info: *mut snd_seq_client_info_t, client: c_int);
    /// The client id in the record.
    pub(crate) fn snd_seq_client_info_get_client(info: *const snd_seq_client_info_t) -> c_int;
    /// The client name in the record; valid while the record lives.
    pub(crate) fn snd_seq_client_info_get_name(info: *mut snd_seq_client_info_t) -> *const c_char;
    /// The MIDI version the client declared: `SND_SEQ_CLIENT_LEGACY_MIDI` or
    /// `SND_SEQ_CLIENT_UMP_MIDI_*`.
    /// @@ALSA_1.2.10
    pub(crate) fn snd_seq_client_info_get_midi_version(info: *const snd_seq_client_info_t)
    -> c_int;
    /// Fill `info` with the client `client`; `-ENOENT` when there is none.
    pub(crate) fn snd_seq_get_any_client_info(
        seq: *mut snd_seq_t,
        client: c_int,
        info: *mut snd_seq_client_info_t,
    ) -> c_int;
    /// Advance `info` to the next client; negative when there is none.
    pub(crate) fn snd_seq_query_next_client(
        seq: *mut snd_seq_t,
        info: *mut snd_seq_client_info_t,
    ) -> c_int;

    // Port enumeration.
    /// Allocate a port-info record; free it with `snd_seq_port_info_free`.
    pub(crate) fn snd_seq_port_info_malloc(ptr: *mut *mut snd_seq_port_info_t) -> c_int;
    /// Free a record from `snd_seq_port_info_malloc`.
    pub(crate) fn snd_seq_port_info_free(ptr: *mut snd_seq_port_info_t);
    /// Set the client whose ports a query walks.
    pub(crate) fn snd_seq_port_info_set_client(info: *mut snd_seq_port_info_t, client: c_int);
    /// Set the port a query starts from (`-1` for the first).
    pub(crate) fn snd_seq_port_info_set_port(info: *mut snd_seq_port_info_t, port: c_int);
    /// The port number in the record.
    pub(crate) fn snd_seq_port_info_get_port(info: *const snd_seq_port_info_t) -> c_int;
    /// The port name in the record; valid while the record lives.
    pub(crate) fn snd_seq_port_info_get_name(info: *const snd_seq_port_info_t) -> *const c_char;
    /// The port's `SND_SEQ_PORT_CAP_*` bits.
    pub(crate) fn snd_seq_port_info_get_capability(info: *const snd_seq_port_info_t) -> c_uint;
    /// The port's `SND_SEQ_PORT_TYPE_*` bits.
    pub(crate) fn snd_seq_port_info_get_type(info: *const snd_seq_port_info_t) -> c_uint;
    /// Whether the port stays in MIDI 1.0 (alsa-lib 1.2.13 or newer).
    #[cfg(alsa_ump_create)]
    pub(crate) fn snd_seq_port_info_get_ump_is_midi1(info: *const snd_seq_port_info_t) -> c_int;
    /// Fill `info` from one of `seq`'s own ports.
    pub(crate) fn snd_seq_get_port_info(
        seq: *mut snd_seq_t,
        port: c_int,
        info: *mut snd_seq_port_info_t,
    ) -> c_int;
    /// Fill `info` with port `port` of client `client`; `-ENXIO` when there is no such
    /// client and `-ENOENT` when it has no such port.
    pub(crate) fn snd_seq_get_any_port_info(
        seq: *mut snd_seq_t,
        client: c_int,
        port: c_int,
        info: *mut snd_seq_port_info_t,
    ) -> c_int;
    /// Change one of `seq`'s own ports to `info`; the sequencer announces it.
    pub(crate) fn snd_seq_set_port_info(
        seq: *mut snd_seq_t,
        port: c_int,
        info: *mut snd_seq_port_info_t,
    ) -> c_int;
    /// Whether events delivered to the port carry a timestamp.
    pub(crate) fn snd_seq_port_info_set_timestamping(info: *mut snd_seq_port_info_t, enable: c_int);
    /// Whether that timestamp is real time (not ticks).
    pub(crate) fn snd_seq_port_info_set_timestamp_real(info: *mut snd_seq_port_info_t, real: c_int);
    /// The queue the timestamp is read from.
    pub(crate) fn snd_seq_port_info_set_timestamp_queue(
        info: *mut snd_seq_port_info_t,
        queue: c_int,
    );

    // Queues.
    /// Create a queue owned by `seq`; its id, or negative. The sequencer frees
    /// it when the client closes.
    pub(crate) fn snd_seq_alloc_queue(seq: *mut snd_seq_t) -> c_int;
    /// Delete queue `q`; 0, or negative.
    pub(crate) fn snd_seq_free_queue(seq: *mut snd_seq_t, q: c_int) -> c_int;
    /// Send queue `q` the control event `type_` (`SND_SEQ_EVENT_START`...) with
    /// `value`. `ev` may be NULL, which sends it directly. (`snd_seq_start_queue`
    /// is a header macro over this, so it is not a symbol.)
    pub(crate) fn snd_seq_control_queue(
        seq: *mut snd_seq_t,
        q: c_int,
        type_: c_int,
        value: c_int,
        ev: *mut c_void,
    ) -> c_int;
    /// Send what `snd_seq_control_queue` and other buffered output left in the
    /// client's output buffer; the count still buffered, or negative.
    pub(crate) fn snd_seq_drain_output(seq: *mut snd_seq_t) -> c_int;
    /// Allocate a client-pool record; free it with `snd_seq_client_pool_free`.
    pub(crate) fn snd_seq_client_pool_malloc(ptr: *mut *mut snd_seq_client_pool_t) -> c_int;
    /// Free a record from `snd_seq_client_pool_malloc`.
    pub(crate) fn snd_seq_client_pool_free(ptr: *mut snd_seq_client_pool_t);
    /// Fill `info` with this client's pool sizes and free cells now.
    pub(crate) fn snd_seq_get_client_pool(
        seq: *mut snd_seq_t,
        info: *mut snd_seq_client_pool_t,
    ) -> c_int;
    /// The free cells of the output pool in `info`.
    pub(crate) fn snd_seq_client_pool_get_output_free(info: *const snd_seq_client_pool_t) -> usize;
    /// Allocate a queue-status record; free it with `snd_seq_queue_status_free`.
    pub(crate) fn snd_seq_queue_status_malloc(ptr: *mut *mut snd_seq_queue_status_t) -> c_int;
    /// Free a record from `snd_seq_queue_status_malloc`.
    pub(crate) fn snd_seq_queue_status_free(ptr: *mut snd_seq_queue_status_t);
    /// Fill `status` with queue `q`'s state now.
    pub(crate) fn snd_seq_get_queue_status(
        seq: *mut snd_seq_t,
        q: c_int,
        status: *mut snd_seq_queue_status_t,
    ) -> c_int;
    /// How many events the queue in `status` holds.
    pub(crate) fn snd_seq_queue_status_get_events(status: *const snd_seq_queue_status_t) -> c_int;
    /// The queue's real time in `status`: a pointer into `status`, valid until
    /// it is freed.
    pub(crate) fn snd_seq_queue_status_get_real_time(
        status: *const snd_seq_queue_status_t,
    ) -> *const snd_seq_real_time_t;

    /// Advance `info` to the client's next port; negative when there is none.
    pub(crate) fn snd_seq_query_next_port(
        seq: *mut snd_seq_t,
        info: *mut snd_seq_port_info_t,
    ) -> c_int;

    // Function blocks. Opaque + getters, so no struct layout to get wrong.
    // @@ALSA_1.2.10
    /// Allocate a function-block record; free it with `snd_ump_block_info_free`.
    pub(crate) fn snd_ump_block_info_malloc(ptr: *mut *mut snd_ump_block_info_t) -> c_int;
    /// Free a record from `snd_ump_block_info_malloc`.
    pub(crate) fn snd_ump_block_info_free(ptr: *mut snd_ump_block_info_t);
    /// @@ALSA_1.2.10
    pub(crate) fn snd_seq_get_ump_block_info(
        seq: *mut snd_seq_t,
        client: c_int,
        blk: c_int,
        info: *mut c_void,
    ) -> c_int;
    pub(crate) fn snd_ump_block_info_get_block_id(info: *const snd_ump_block_info_t) -> c_uint;
    pub(crate) fn snd_ump_block_info_get_active(info: *const snd_ump_block_info_t) -> c_uint;
    pub(crate) fn snd_ump_block_info_get_flags(info: *const snd_ump_block_info_t) -> c_uint;
    pub(crate) fn snd_ump_block_info_get_direction(info: *const snd_ump_block_info_t) -> c_uint;
    pub(crate) fn snd_ump_block_info_get_first_group(info: *const snd_ump_block_info_t) -> c_uint;
    pub(crate) fn snd_ump_block_info_get_num_groups(info: *const snd_ump_block_info_t) -> c_uint;
    pub(crate) fn snd_ump_block_info_get_midi_ci_version(
        info: *const snd_ump_block_info_t,
    ) -> c_uint;
    pub(crate) fn snd_ump_block_info_get_sysex8_streams(
        info: *const snd_ump_block_info_t,
    ) -> c_uint;
    pub(crate) fn snd_ump_block_info_get_ui_hint(info: *const snd_ump_block_info_t) -> c_uint;
    /// The block's name: a pointer into `info`, valid until it is freed.
    pub(crate) fn snd_ump_block_info_get_name(info: *const snd_ump_block_info_t) -> *const c_char;

    // The endpoint record. @@ALSA_1.2.10
    /// Allocate an endpoint record; free it with `snd_ump_endpoint_info_free`.
    pub(crate) fn snd_ump_endpoint_info_malloc(ptr: *mut *mut snd_ump_endpoint_info_t) -> c_int;
    /// Free a record from `snd_ump_endpoint_info_malloc`.
    pub(crate) fn snd_ump_endpoint_info_free(ptr: *mut snd_ump_endpoint_info_t);
    /// @@ALSA_1.2.10
    pub(crate) fn snd_seq_get_ump_endpoint_info(
        seq: *mut snd_seq_t,
        client: c_int,
        info: *mut c_void,
    ) -> c_int;
    pub(crate) fn snd_ump_endpoint_info_get_protocol_caps(
        info: *const snd_ump_endpoint_info_t,
    ) -> c_uint;
    pub(crate) fn snd_ump_endpoint_info_get_protocol(
        info: *const snd_ump_endpoint_info_t,
    ) -> c_uint;
    pub(crate) fn snd_ump_endpoint_info_get_num_blocks(
        info: *const snd_ump_endpoint_info_t,
    ) -> c_uint;
    pub(crate) fn snd_ump_endpoint_info_get_version(info: *const snd_ump_endpoint_info_t)
    -> c_uint;
    pub(crate) fn snd_ump_endpoint_info_get_flags(info: *const snd_ump_endpoint_info_t) -> c_uint;
    pub(crate) fn snd_ump_endpoint_info_get_manufacturer_id(
        info: *const snd_ump_endpoint_info_t,
    ) -> c_uint;
    pub(crate) fn snd_ump_endpoint_info_get_family_id(
        info: *const snd_ump_endpoint_info_t,
    ) -> c_uint;
    pub(crate) fn snd_ump_endpoint_info_get_model_id(
        info: *const snd_ump_endpoint_info_t,
    ) -> c_uint;
    /// The four software revision bytes: a pointer into `info`, valid until it is freed.
    pub(crate) fn snd_ump_endpoint_info_get_sw_revision(
        info: *const snd_ump_endpoint_info_t,
    ) -> *const c_uchar;
    /// The product instance id: a pointer into `info`, valid until it is freed.
    pub(crate) fn snd_ump_endpoint_info_get_product_id(
        info: *const snd_ump_endpoint_info_t,
    ) -> *const c_char;
    /// The endpoint's name: a pointer into `info`, valid until it is freed.
    pub(crate) fn snd_ump_endpoint_info_get_name(
        info: *const snd_ump_endpoint_info_t,
    ) -> *const c_char;
}

#[cfg(alsa_ump)]
unsafe extern "C" {
    /// Set the port's `SND_SEQ_PORT_CAP_*` bits.
    pub(crate) fn snd_seq_port_info_set_capability(
        info: *mut snd_seq_port_info_t,
        capability: c_uint,
    );
}

#[cfg(alsa_ump_create)]
unsafe extern "C" {
    /// Create this client's UMP Endpoint from `info`: sets the client's protocol,
    /// renames the client, and creates the Endpoint port (port 0) and one port per
    /// Group (ports 1 to `num_groups`). `info` is typed `void *` here as the other
    /// record calls are.
    pub(crate) fn snd_seq_create_ump_endpoint(
        seq: *mut snd_seq_t,
        info: *const c_void,
        num_groups: c_uint,
    ) -> c_int;
    /// Create this client's UMP block `blkid` from `info`, and rename the Group
    /// ports it spans.
    pub(crate) fn snd_seq_create_ump_block(
        seq: *mut snd_seq_t,
        blkid: c_int,
        info: *const c_void,
    ) -> c_int;
    pub(crate) fn snd_ump_endpoint_info_set_protocol_caps(
        info: *mut snd_ump_endpoint_info_t,
        caps: c_uint,
    );
    pub(crate) fn snd_ump_endpoint_info_set_protocol(
        info: *mut snd_ump_endpoint_info_t,
        protocol: c_uint,
    );
    pub(crate) fn snd_ump_endpoint_info_set_version(
        info: *mut snd_ump_endpoint_info_t,
        version: c_uint,
    );
    pub(crate) fn snd_ump_endpoint_info_set_flags(
        info: *mut snd_ump_endpoint_info_t,
        flags: c_uint,
    );
    pub(crate) fn snd_ump_endpoint_info_set_num_blocks(
        info: *mut snd_ump_endpoint_info_t,
        n: c_uint,
    );
    pub(crate) fn snd_ump_endpoint_info_set_name(
        info: *mut snd_ump_endpoint_info_t,
        name: *const c_char,
    );
    pub(crate) fn snd_ump_endpoint_info_set_manufacturer_id(
        info: *mut snd_ump_endpoint_info_t,
        id: c_uint,
    );
    pub(crate) fn snd_ump_endpoint_info_set_family_id(
        info: *mut snd_ump_endpoint_info_t,
        id: c_uint,
    );
    pub(crate) fn snd_ump_endpoint_info_set_model_id(
        info: *mut snd_ump_endpoint_info_t,
        id: c_uint,
    );
    /// Copies four bytes from `revision`.
    pub(crate) fn snd_ump_endpoint_info_set_sw_revision(
        info: *mut snd_ump_endpoint_info_t,
        revision: *const c_uchar,
    );
    /// Copies the string, truncated to the record's 128 bytes.
    pub(crate) fn snd_ump_endpoint_info_set_product_id(
        info: *mut snd_ump_endpoint_info_t,
        id: *const c_char,
    );
    pub(crate) fn snd_ump_block_info_set_block_id(info: *mut snd_ump_block_info_t, id: c_uint);
    pub(crate) fn snd_ump_block_info_set_active(info: *mut snd_ump_block_info_t, active: c_uint);
    pub(crate) fn snd_ump_block_info_set_direction(
        info: *mut snd_ump_block_info_t,
        direction: c_uint,
    );
    pub(crate) fn snd_ump_block_info_set_first_group(
        info: *mut snd_ump_block_info_t,
        group: c_uint,
    );
    pub(crate) fn snd_ump_block_info_set_num_groups(info: *mut snd_ump_block_info_t, n: c_uint);
    pub(crate) fn snd_ump_block_info_set_ui_hint(info: *mut snd_ump_block_info_t, hint: c_uint);
    pub(crate) fn snd_ump_block_info_set_flags(info: *mut snd_ump_block_info_t, flags: c_uint);
    pub(crate) fn snd_ump_block_info_set_midi_ci_version(
        info: *mut snd_ump_block_info_t,
        version: c_uint,
    );
    pub(crate) fn snd_ump_block_info_set_sysex8_streams(
        info: *mut snd_ump_block_info_t,
        streams: c_uint,
    );
    pub(crate) fn snd_ump_block_info_set_name(info: *mut snd_ump_block_info_t, name: *const c_char);
}

/// The measured `snd_seq_ump_event_t` size, alignment and field offsets, checked
/// at compile time (they need no libasound).
const _: () = {
    use std::mem::{align_of, offset_of, size_of};
    assert!(size_of::<snd_seq_ump_event_t>() == 32);
    assert!(align_of::<snd_seq_ump_event_t>() == 4);
    assert!(size_of::<snd_seq_addr_t>() == 2);
    assert!(size_of::<snd_seq_real_time_t>() == 8);
    assert!(offset_of!(snd_seq_ump_event_t, type_) == 0);
    assert!(offset_of!(snd_seq_ump_event_t, flags) == 1);
    assert!(offset_of!(snd_seq_ump_event_t, tag) == 2);
    assert!(offset_of!(snd_seq_ump_event_t, queue) == 3);
    assert!(offset_of!(snd_seq_ump_event_t, time) == 4);
    assert!(offset_of!(snd_seq_ump_event_t, source) == 12);
    assert!(offset_of!(snd_seq_ump_event_t, dest) == 14);
    assert!(offset_of!(snd_seq_ump_event_t, ump) == 16);
    assert!(size_of::<snd_seq_event_t>() == 28);
    assert!(offset_of!(snd_seq_event_t, data) == 16);
};

#[cfg(test)]
mod tests;
