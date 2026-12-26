//! The events of a legacy client: alsa-lib's `snd_seq_event_t` (`seq_event.h`) as
//! `tutti_midi1` types.
//!
//! A legacy client is one that set no UMP version, so the kernel treats it as a MIDI 1.0
//! byte-event application. Each event is a type and a data union; the fields of the union a
//! type uses (`snd_seq_ev_note_t`, `snd_seq_ev_ctrl_t`, `snd_seq_ev_ext_t`) are read and
//! written by offset, as `sys::snd_seq_event_t` declares the union as bytes.

use std::time::Duration;

use tutti_midi1::channel_voice::{self, NoteNumber};
use tutti_midi1::control_change::ControllerNumber;
use tutti_midi1::system::{self, Common, QuarterFrame, RealTime};
use tutti_midi1::{MidiChannel, U7, U14};

use crate::client::Client;
use crate::error::EAGAIN;
use crate::error::{Error, Operation, check};
use crate::notification::Notification;
use crate::ports::{Address, PortId, read_route};
use crate::sys;
use tutti_midi1::data_format::system_exclusive;

/// One event read from a legacy client's port: a MIDI 1.0 message or a system notice.
///
/// A legacy client ([`Client::open_legacy`](crate::Client::open_legacy)) is what a MIDI 1.0 device
/// or an old application is. Where a UMP client reads [`Event`](crate::Event)s, it reads these.
///
/// The messages of MIDI 1.0 (Table I of the MIDI 1.0 Detailed Specification) come as
/// [`tutti_midi1`] types. The events ALSA bundles (a note with a
/// duration, a 14 bit controller, a 14 bit RPN or NRPN) keep ALSA's names, and any other event is
/// [`Other`](Self::Other).
///
/// `timestamp` is the time the port stamped, since its queue started. It is `None` when the port
/// does not stamp ([`Client::set_port_timestamping`](crate::Client::set_port_timestamping)).
///
/// # Examples
///
/// ```no_run
/// use tutti_alsa::{Client, LegacyEvent};
///
/// fn drain(client: &Client) -> Result<(), tutti_alsa::Error> {
///     while let Some(event) = client.read_legacy_event()? {
///         match event {
///             LegacyEvent::ChannelVoice { channel, message, .. } => {
///                 println!("{channel:?} {message:?}");
///             }
///             other => println!("from {}: {other:?}", other.source()),
///         }
///     }
///     Ok(())
/// }
/// ```
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum LegacyEvent {
    /// A channel voice message: `SND_SEQ_EVENT_NOTEON`, `NOTEOFF`, `KEYPRESS`, `CONTROLLER`,
    /// `PGMCHANGE`, `CHANPRESS` or `PITCHBEND`.
    ChannelVoice {
        /// The channel.
        channel: MidiChannel,
        /// The message.
        message: channel_voice::Message,
        /// The port's timestamp.
        timestamp: Option<Duration>,
        /// The sending port.
        source: Address,
        /// The receiving port.
        dest: Address,
    },
    /// A system common or real time message: `SND_SEQ_EVENT_QFRAME`, `SONGPOS`, `SONGSEL`,
    /// `TUNE_REQUEST`, `CLOCK`, `START`, `CONTINUE`, `STOP`, `SENSING` or `RESET`.
    System {
        /// The message.
        message: system::Message,
        /// The port's timestamp.
        timestamp: Option<Duration>,
        /// The sending port.
        source: Address,
        /// The receiving port.
        dest: Address,
    },
    /// `SND_SEQ_EVENT_SYSEX`: System Exclusive bytes, `0xF0` first and `0xF7` last.
    ///
    /// A message longer than the kernel's buffer arrives in several events: the first starts with the
    /// `0xF0` and the last ends with the `0xF7`.
    SysEx {
        /// The bytes.
        bytes: Vec<u8>,
        /// The port's timestamp.
        timestamp: Option<Duration>,
        /// The sending port.
        source: Address,
        /// The receiving port.
        dest: Address,
    },
    /// `SND_SEQ_EVENT_NOTE`: a note on and off with a duration (`snd_seq_ev_note_t`).
    Note {
        /// The channel.
        channel: MidiChannel,
        /// The note.
        note: NoteNumber,
        /// The note-on velocity.
        velocity: U7,
        /// The note-off velocity (`off_velocity`).
        off_velocity: U7,
        /// The duration until the note-off, in the unit of the queue that schedules it
        /// (`duration`).
        duration: u32,
        /// The port's timestamp.
        timestamp: Option<Duration>,
        /// The sending port.
        source: Address,
        /// The receiving port.
        dest: Address,
    },
    /// `SND_SEQ_EVENT_CONTROL14`: a 14 bit controller value (`snd_seq_ev_ctrl_t`).
    Control14 {
        /// The channel.
        channel: MidiChannel,
        /// The controller (`param`).
        controller: ControllerNumber,
        /// The 14 bit value.
        value: U14,
        /// The port's timestamp.
        timestamp: Option<Duration>,
        /// The sending port.
        source: Address,
        /// The receiving port.
        dest: Address,
    },
    /// `SND_SEQ_EVENT_NONREGPARAM`: a 14 bit NRPN, a non-registered parameter
    /// (`snd_seq_ev_ctrl_t`).
    NonRegParam {
        /// The channel.
        channel: MidiChannel,
        /// The parameter number (`param`).
        parameter: U14,
        /// The 14 bit value.
        value: U14,
        /// The port's timestamp.
        timestamp: Option<Duration>,
        /// The sending port.
        source: Address,
        /// The receiving port.
        dest: Address,
    },
    /// `SND_SEQ_EVENT_REGPARAM`: a 14 bit RPN, a registered parameter (`snd_seq_ev_ctrl_t`).
    RegParam {
        /// The channel.
        channel: MidiChannel,
        /// The parameter number (`param`).
        parameter: U14,
        /// The 14 bit value.
        value: U14,
        /// The port's timestamp.
        timestamp: Option<Duration>,
        /// The sending port.
        source: Address,
        /// The receiving port.
        dest: Address,
    },
    /// What the system announce port says.
    Notification {
        /// The announcement.
        notification: Notification,
        /// The sending port: the announce port, for the system's own notices.
        source: Address,
        /// The receiving port.
        dest: Address,
    },
    /// Any other event: a queue control, an SMF meta event, or one whose
    /// fields are outside what its message holds. Its data is not given.
    Other {
        /// The event's type (`snd_seq_event_t::type`, `SND_SEQ_EVENT_*`).
        event_type: u8,
        /// The sending port.
        source: Address,
        /// The receiving port.
        dest: Address,
    },
}

impl LegacyEvent {
    /// Returns the port that sent the event.
    #[must_use]
    pub fn source(&self) -> Address {
        match self {
            Self::ChannelVoice { source, .. }
            | Self::System { source, .. }
            | Self::SysEx { source, .. }
            | Self::Note { source, .. }
            | Self::Control14 { source, .. }
            | Self::NonRegParam { source, .. }
            | Self::RegParam { source, .. }
            | Self::Notification { source, .. }
            | Self::Other { source, .. } => *source,
        }
    }

    /// Returns the port the event arrived at.
    #[must_use]
    pub fn dest(&self) -> Address {
        match self {
            Self::ChannelVoice { dest, .. }
            | Self::System { dest, .. }
            | Self::SysEx { dest, .. }
            | Self::Note { dest, .. }
            | Self::Control14 { dest, .. }
            | Self::NonRegParam { dest, .. }
            | Self::RegParam { dest, .. }
            | Self::Notification { dest, .. }
            | Self::Other { dest, .. } => *dest,
        }
    }

    /// Copies the event `ev` out of alsa-lib's buffer.
    ///
    /// # Errors
    ///
    /// [`Error::Number`] when the event's source or destination is no address.
    ///
    /// # Safety
    ///
    /// For a variable-length event (`SND_SEQ_EVENT_LENGTH_VARIABLE`), `data.ext.ptr` must be
    /// valid for reads of `data.ext.len` bytes until this returns, else the behavior is
    /// undefined. An event from alsa-lib's `snd_seq_event_input` meets this until the next call
    /// on its handle.
    pub(crate) unsafe fn from_event(ev: &sys::snd_seq_event_t) -> Result<Self, Error> {
        let timestamp = ev
            .real_time()
            .map(|t| Duration::new(u64::from(t.tv_sec), t.tv_nsec));
        let (source, dest) = read_route(ev.source, ev.dest)?;
        // SAFETY: the caller's contract is `decode`'s.
        Ok(unsafe { decode(ev, timestamp, source, dest) }
            .or_else(|| {
                Notification::from_event_data(
                    ev.type_,
                    [ev.data[0], ev.data[1], ev.data[2], ev.data[3]],
                )
                .map(|notification| Self::Notification {
                    notification,
                    source,
                    dest,
                })
            })
            .unwrap_or(Self::Other {
                event_type: ev.type_,
                source,
                dest,
            }))
    }
}

/// The 14 bit pitch bend wheel's centre, which `SND_SEQ_EVENT_PITCHBEND` counts from: its data
/// is signed, -8192 to 8191 about a centre of 0 (`seq_event.h`), the specification's
/// `0x2000`-centred value less this.
const PITCH_BEND_CENTER: i32 = U14::CENTER.get() as i32;

/// `snd_seq_ev_note_t`: `channel`, `note`, `velocity`, `off_velocity`, then `duration`.
struct NoteData {
    channel: u8,
    note: u8,
    velocity: u8,
    off_velocity: u8,
    duration: u32,
}

impl NoteData {
    fn from_data(data: &[u8; 12]) -> Self {
        Self {
            channel: data[0],
            note: data[1],
            velocity: data[2],
            off_velocity: data[3],
            duration: u32::from_ne_bytes([data[4], data[5], data[6], data[7]]),
        }
    }
}

/// `snd_seq_ev_ctrl_t`: `channel`, three unused bytes, `param`, `value`.
struct CtrlData {
    channel: u8,
    param: u32,
    value: i32,
}

impl CtrlData {
    fn from_data(data: &[u8; 12]) -> Self {
        Self {
            channel: data[0],
            param: u32::from_ne_bytes([data[4], data[5], data[6], data[7]]),
            value: i32::from_ne_bytes([data[8], data[9], data[10], data[11]]),
        }
    }

    fn write(&self, data: &mut [u8; 12]) {
        data[0] = self.channel;
        data[4..8].copy_from_slice(&self.param.to_ne_bytes());
        data[8..12].copy_from_slice(&self.value.to_ne_bytes());
    }
}

/// A value of an event's `snd_seq_ev_ctrl_t::value` as a 7 bit one.
fn u7(value: i32) -> Option<U7> {
    U7::new(u8::try_from(value).ok()?)
}

/// A value of an event's `snd_seq_ev_ctrl_t::value` as a 14 bit one.
fn u14(value: i32) -> Option<U14> {
    U14::new(u16::try_from(value).ok()?)
}

/// The event as a message, or `None` for an event type that is none or whose fields a message
/// cannot hold.
///
/// # Safety
///
/// As [`LegacyEvent::from_event`].
unsafe fn decode(
    ev: &sys::snd_seq_event_t,
    timestamp: Option<Duration>,
    source: Address,
    dest: Address,
) -> Option<LegacyEvent> {
    use channel_voice::Message as Voice;
    let system = |message| {
        Some(LegacyEvent::System {
            message,
            timestamp,
            source,
            dest,
        })
    };
    match ev.type_ {
        sys::SND_SEQ_EVENT_NOTEON | sys::SND_SEQ_EVENT_NOTEOFF | sys::SND_SEQ_EVENT_KEYPRESS => {
            let data = NoteData::from_data(&ev.data);
            let note = NoteNumber::new(data.note)?;
            let velocity = U7::new(data.velocity)?;
            let message = match ev.type_ {
                sys::SND_SEQ_EVENT_NOTEON => Voice::NoteOn { note, velocity },
                sys::SND_SEQ_EVENT_NOTEOFF => Voice::NoteOff { note, velocity },
                // `snd_seq_ev_set_keypress` puts the pressure in `velocity`.
                _ => Voice::PolyphonicKeyPressure {
                    note,
                    pressure: velocity,
                },
            };
            Some(LegacyEvent::ChannelVoice {
                channel: MidiChannel::new(data.channel)?,
                message,
                timestamp,
                source,
                dest,
            })
        }
        sys::SND_SEQ_EVENT_NOTE => {
            let data = NoteData::from_data(&ev.data);
            Some(LegacyEvent::Note {
                channel: MidiChannel::new(data.channel)?,
                note: NoteNumber::new(data.note)?,
                velocity: U7::new(data.velocity)?,
                off_velocity: U7::new(data.off_velocity)?,
                duration: data.duration,
                timestamp,
                source,
                dest,
            })
        }
        sys::SND_SEQ_EVENT_CONTROLLER
        | sys::SND_SEQ_EVENT_PGMCHANGE
        | sys::SND_SEQ_EVENT_CHANPRESS
        | sys::SND_SEQ_EVENT_PITCHBEND => {
            let data = CtrlData::from_data(&ev.data);
            let message = match ev.type_ {
                sys::SND_SEQ_EVENT_CONTROLLER => Voice::ControlChange {
                    controller: ControllerNumber::new(u8::try_from(data.param).ok()?)?,
                    value: u7(data.value)?,
                },
                sys::SND_SEQ_EVENT_PGMCHANGE => Voice::ProgramChange(u7(data.value)?),
                sys::SND_SEQ_EVENT_CHANPRESS => Voice::ChannelPressure(u7(data.value)?),
                _ => Voice::PitchBend(u14(data.value.checked_add(PITCH_BEND_CENTER)?)?),
            };
            Some(LegacyEvent::ChannelVoice {
                channel: MidiChannel::new(data.channel)?,
                message,
                timestamp,
                source,
                dest,
            })
        }
        sys::SND_SEQ_EVENT_CONTROL14 => {
            let data = CtrlData::from_data(&ev.data);
            Some(LegacyEvent::Control14 {
                channel: MidiChannel::new(data.channel)?,
                controller: ControllerNumber::new(u8::try_from(data.param).ok()?)?,
                value: u14(data.value)?,
                timestamp,
                source,
                dest,
            })
        }
        sys::SND_SEQ_EVENT_NONREGPARAM | sys::SND_SEQ_EVENT_REGPARAM => {
            let data = CtrlData::from_data(&ev.data);
            let channel = MidiChannel::new(data.channel)?;
            let parameter = U14::new(u16::try_from(data.param).ok()?)?;
            let value = u14(data.value)?;
            Some(if ev.type_ == sys::SND_SEQ_EVENT_NONREGPARAM {
                LegacyEvent::NonRegParam {
                    channel,
                    parameter,
                    value,
                    timestamp,
                    source,
                    dest,
                }
            } else {
                LegacyEvent::RegParam {
                    channel,
                    parameter,
                    value,
                    timestamp,
                    source,
                    dest,
                }
            })
        }
        sys::SND_SEQ_EVENT_QFRAME => system(system::Message::Common(Common::QuarterFrame(
            QuarterFrame::from_data(u7(CtrlData::from_data(&ev.data).value)?),
        ))),
        sys::SND_SEQ_EVENT_SONGPOS => system(system::Message::Common(Common::SongPositionPointer(
            u14(CtrlData::from_data(&ev.data).value)?,
        ))),
        sys::SND_SEQ_EVENT_SONGSEL => system(system::Message::Common(Common::SongSelect(u7(
            CtrlData::from_data(&ev.data).value,
        )?))),
        sys::SND_SEQ_EVENT_TUNE_REQUEST => system(system::Message::Common(Common::TuneRequest)),
        sys::SND_SEQ_EVENT_CLOCK => system(system::Message::RealTime(RealTime::TimingClock)),
        sys::SND_SEQ_EVENT_START => system(system::Message::RealTime(RealTime::Start)),
        sys::SND_SEQ_EVENT_CONTINUE => system(system::Message::RealTime(RealTime::Continue)),
        sys::SND_SEQ_EVENT_STOP => system(system::Message::RealTime(RealTime::Stop)),
        sys::SND_SEQ_EVENT_SENSING => system(system::Message::RealTime(RealTime::ActiveSensing)),
        sys::SND_SEQ_EVENT_RESET => system(system::Message::RealTime(RealTime::Reset)),
        sys::SND_SEQ_EVENT_SYSEX
            if ev.flags & sys::SND_SEQ_EVENT_LENGTH_MASK == sys::SND_SEQ_EVENT_LENGTH_VARIABLE =>
        {
            let len = u32::from_ne_bytes([ev.data[0], ev.data[1], ev.data[2], ev.data[3]]);
            let mut ptr = [0; size_of::<usize>()];
            ptr.copy_from_slice(&ev.data[4..4 + size_of::<usize>()]);
            let ptr = std::ptr::with_exposed_provenance::<u8>(usize::from_ne_bytes(ptr));
            let bytes = if len == 0 {
                Vec::new()
            } else {
                // SAFETY: the caller's contract: `len` bytes are readable at `ptr`, which is
                // copied out before the next call into alsa-lib.
                unsafe { std::slice::from_raw_parts(ptr, usize::try_from(len).ok()?) }.to_vec()
            };
            Some(LegacyEvent::SysEx {
                bytes,
                timestamp,
                source,
                dest,
            })
        }
        _ => None,
    }
}

/// The event of a channel voice `message` on `channel`, its type and data set and every other
/// field zero.
pub(crate) fn channel_voice_event(
    channel: MidiChannel,
    message: &channel_voice::Message,
) -> sys::snd_seq_event_t {
    use channel_voice::Message as Voice;
    let channel = channel.get();
    let mut ev = blank_event();
    let ctrl = |value| CtrlData {
        channel,
        param: 0,
        value,
    };
    match *message {
        Voice::NoteOn { note, velocity } => {
            write_note_data(&mut ev, sys::SND_SEQ_EVENT_NOTEON, channel, note, velocity)
        }
        Voice::NoteOff { note, velocity } => {
            write_note_data(&mut ev, sys::SND_SEQ_EVENT_NOTEOFF, channel, note, velocity)
        }
        Voice::PolyphonicKeyPressure { note, pressure } => {
            write_note_data(
                &mut ev,
                sys::SND_SEQ_EVENT_KEYPRESS,
                channel,
                note,
                pressure,
            );
        }
        Voice::ControlChange { controller, value } => {
            ev.type_ = sys::SND_SEQ_EVENT_CONTROLLER;
            CtrlData {
                channel,
                param: u32::from(controller.get()),
                value: i32::from(value.get()),
            }
            .write(&mut ev.data);
        }
        Voice::ProgramChange(program) => {
            ev.type_ = sys::SND_SEQ_EVENT_PGMCHANGE;
            ctrl(i32::from(program.get())).write(&mut ev.data);
        }
        Voice::ChannelPressure(pressure) => {
            ev.type_ = sys::SND_SEQ_EVENT_CHANPRESS;
            ctrl(i32::from(pressure.get())).write(&mut ev.data);
        }
        Voice::PitchBend(bend) => {
            ev.type_ = sys::SND_SEQ_EVENT_PITCHBEND;
            ctrl(i32::from(bend.get()) - PITCH_BEND_CENTER).write(&mut ev.data);
        }
    }
    ev
}

fn write_note_data(
    ev: &mut sys::snd_seq_event_t,
    kind: u8,
    channel: u8,
    note: NoteNumber,
    velocity: U7,
) {
    ev.type_ = kind;
    ev.data[..3].copy_from_slice(&[channel, note.get(), velocity.get()]);
}

/// The event of a system `message`, its type and data set and every other field zero.
pub(crate) fn system_event(message: &system::Message) -> sys::snd_seq_event_t {
    let mut ev = blank_event();
    let value = |v: i32| CtrlData {
        channel: 0,
        param: 0,
        value: v,
    };
    ev.type_ = match *message {
        system::Message::Common(Common::QuarterFrame(frame)) => {
            value(i32::from(frame.data().get())).write(&mut ev.data);
            sys::SND_SEQ_EVENT_QFRAME
        }
        system::Message::Common(Common::SongPositionPointer(position)) => {
            value(i32::from(position.get())).write(&mut ev.data);
            sys::SND_SEQ_EVENT_SONGPOS
        }
        system::Message::Common(Common::SongSelect(song)) => {
            value(i32::from(song.get())).write(&mut ev.data);
            sys::SND_SEQ_EVENT_SONGSEL
        }
        system::Message::Common(Common::TuneRequest) => sys::SND_SEQ_EVENT_TUNE_REQUEST,
        system::Message::RealTime(RealTime::TimingClock) => sys::SND_SEQ_EVENT_CLOCK,
        system::Message::RealTime(RealTime::Start) => sys::SND_SEQ_EVENT_START,
        system::Message::RealTime(RealTime::Continue) => sys::SND_SEQ_EVENT_CONTINUE,
        system::Message::RealTime(RealTime::Stop) => sys::SND_SEQ_EVENT_STOP,
        system::Message::RealTime(RealTime::ActiveSensing) => sys::SND_SEQ_EVENT_SENSING,
        system::Message::RealTime(RealTime::Reset) => sys::SND_SEQ_EVENT_RESET,
    };
    ev
}

/// The event of a System Exclusive message of `bytes` (`0xF0` ... `0xF7`): a variable-length
/// event whose external data is `bytes`. The event refers to `bytes`, which must outlive the
/// call that sends it.
pub(crate) fn sysex_event(bytes: &[u8]) -> Option<sys::snd_seq_event_t> {
    let mut ev = blank_event();
    ev.type_ = sys::SND_SEQ_EVENT_SYSEX;
    ev.flags = sys::SND_SEQ_EVENT_LENGTH_VARIABLE;
    ev.data[..4].copy_from_slice(&u32::try_from(bytes.len()).ok()?.to_ne_bytes());
    ev.data[4..4 + size_of::<usize>()]
        .copy_from_slice(&bytes.as_ptr().expose_provenance().to_ne_bytes());
    Some(ev)
}

/// An event with every field zero.
fn blank_event() -> sys::snd_seq_event_t {
    sys::snd_seq_event_t {
        type_: 0,
        flags: 0,
        tag: 0,
        queue: 0,
        time: [0; 8],
        source: sys::snd_seq_addr_t::default(),
        dest: sys::snd_seq_addr_t::default(),
        data: [0; 12],
    }
}

impl Client {
    /// Opens a legacy client, one that reads and writes MIDI 1.0 events instead of UMP.
    ///
    /// Use it to behave as a MIDI 1.0 device or old application does. With the kernel's default
    /// conversion (see [`set_ump_conversion`](Self::set_ump_conversion)), what a UMP source sends it
    /// arrives as legacy events.
    ///
    /// It reads with [`read_legacy_event`](Self::read_legacy_event). Reading UMP from it is an error.
    ///
    /// # Errors
    ///
    /// Returns the call that failed with its code, or the name errors of [`open`](Self::open).
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, PortCaps, PortType};
    /// use tutti_midi1::channel_voice::{Message, NoteNumber};
    /// use tutti_midi1::{MidiChannel, U7};
    ///
    /// # fn main() -> Result<(), tutti_alsa::Error> {
    /// let client = Client::open_legacy("old keyboard")?;
    /// let port = client.open_port(
    ///     "out",
    ///     PortCaps::READ | PortCaps::SUBS_READ,
    ///     PortType::MIDI_GENERIC,
    /// )?;
    /// // Middle C, velocity 100, on the first channel.
    /// let note = NoteNumber::new(60).unwrap();
    /// let on = Message::note_on(note, U7::new(100).unwrap());
    /// client.send_channel_voice(port, MidiChannel::new(0).unwrap(), &on)?;
    /// # Ok(())
    /// # }
    /// ```
    pub fn open_legacy(name: &str) -> Result<Self, Error> {
        Self::open_plain(name)
    }

    /// Reads one legacy event, or `None` when none is queued. It never waits.
    ///
    /// See [`LegacyEvent`] for an example.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Number`] for an event whose source or destination is no address, else
    /// `snd_seq_event_input`'s code. `-ENOSPC`, which [`Error::is_overrun`] tests, means the input
    /// overran: events were lost and alsa-lib cleared the queue.
    pub fn read_legacy_event(&self) -> Result<Option<LegacyEvent>, Error> {
        let mut ev: *mut sys::snd_seq_event_t = std::ptr::null_mut();
        // SAFETY: `self.as_ptr()` is open; `ev` is a valid out-pointer. On
        // success alsa-lib points it at a buffer it owns, valid until the
        // next call on this client, and copied by value at once below.
        let rc = unsafe { sys::snd_seq_event_input(self.as_ptr(), &mut ev) };
        if rc == EAGAIN {
            return Ok(None);
        }
        check(rc, Operation::EventInput)?;
        // SAFETY: `rc >= 0` means alsa-lib wrote a complete event at `ev` (it sets it
        // to NULL only with a negative code), which `as_ref` checks for NULL; a
        // variable-length event's bytes are valid with it, and both are copied out
        // before any other call.
        let ev = unsafe { ev.as_ref() }.ok_or(Error::NullPointer {
            operation: Operation::EventInput,
        })?;
        // SAFETY: as above.
        unsafe { LegacyEvent::from_event(ev) }.map(Some)
    }

    /// Sends a channel voice `message` (notes, controllers and the like) to everything subscribed
    /// to `port`, as a legacy event.
    ///
    /// See [`open_legacy`](Self::open_legacy) for an example.
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_event_output_direct`'s code.
    pub fn send_channel_voice(
        &self,
        port: PortId,
        channel: MidiChannel,
        message: &channel_voice::Message,
    ) -> Result<(), Error> {
        self.send_legacy_event(port, channel_voice_event(channel, message))
    }

    /// Sends a system message (clock, start, stop and the like) to everything subscribed
    /// to `port`, as a legacy event.
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_event_output_direct`'s code.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, PortId};
    /// use tutti_midi1::system::{Message, RealTime};
    ///
    /// fn start(client: &Client, port: PortId) -> Result<(), tutti_alsa::Error> {
    ///     client.send_system(port, &Message::RealTime(RealTime::Start))
    /// }
    /// ```
    pub fn send_system(&self, port: PortId, message: &system::Message) -> Result<(), Error> {
        self.send_legacy_event(port, system_event(message))
    }

    /// Sends one System Exclusive message to everything subscribed to `port`, as one
    /// variable-length legacy event.
    ///
    /// You give the payload alone: the call adds the `0xF0` and `0xF7` around it.
    ///
    /// # Errors
    ///
    /// Returns [`Error::TooLong`] for a message past `u32::MAX` bytes, sending nothing, else
    /// `snd_seq_event_output_direct`'s code.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, PortId};
    /// use tutti_midi1::U7;
    ///
    /// fn identity_request(client: &Client, port: PortId) -> Result<(), tutti_alsa::Error> {
    ///     // F0 7E 7F 06 01 F7: ask every device what it is.
    ///     let payload = [0x7E, 0x7F, 0x06, 0x01].map(|byte| U7::new(byte).unwrap());
    ///     client.send_sysex(port, &payload)
    /// }
    /// ```
    pub fn send_sysex(&self, port: PortId, payload: &[U7]) -> Result<(), Error> {
        let bytes: Vec<u8> = system_exclusive(payload).collect();
        let ev = sysex_event(&bytes).ok_or(Error::TooLong { len: bytes.len() })?;
        // `bytes` is alive until the call returns: alsa-lib writes the event and
        // its external data before it does.
        self.send_legacy_event(port, ev)
    }

    /// The one legacy send: `ev` to the port's subscribers, direct.
    fn send_legacy_event(&self, port: PortId, mut ev: sys::snd_seq_event_t) -> Result<(), Error> {
        ev.queue = sys::SND_SEQ_QUEUE_DIRECT;
        ev.source = sys::snd_seq_addr_t {
            client: self.id.get(),
            port: port.get(),
        };
        ev.dest = sys::snd_seq_addr_t {
            client: sys::SND_SEQ_ADDRESS_SUBSCRIBERS,
            port: 0,
        };
        // SAFETY: `self.as_ptr()` is open; `ev` is a fully initialised event of the
        // measured layout (the compile-time asserts in `sys`), which alsa-lib
        // reads and does not retain; a variable-length event's bytes are the
        // caller's, alive for this call.
        let rc = unsafe { sys::snd_seq_event_output_direct(self.as_ptr(), &mut ev) };
        check(rc, Operation::EventOutputDirect).map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ClientId;
    use tutti_midi1::data_format::{Parser, system_exclusive};

    fn midi_channel(n: u8) -> MidiChannel {
        MidiChannel::new(n).unwrap()
    }
    fn u7(n: u8) -> U7 {
        U7::new(n).unwrap()
    }
    fn u14(n: u16) -> U14 {
        U14::new(n).unwrap()
    }
    fn key(n: u8) -> NoteNumber {
        NoteNumber::new(n).unwrap()
    }

    /// An event of type `kind` with `snd_seq_ev_note_t` data.
    fn note_event(kind: u8, channel: u8, note: u8, velocity: u8) -> sys::snd_seq_event_t {
        let mut ev = blank_event();
        ev.type_ = kind;
        ev.data[..4].copy_from_slice(&[channel, note, velocity, 0]);
        ev
    }

    /// An event of type `kind` with `snd_seq_ev_ctrl_t` data.
    fn ctrl_event(kind: u8, channel: u8, param: u32, value: i32) -> sys::snd_seq_event_t {
        let mut ev = blank_event();
        ev.type_ = kind;
        CtrlData {
            channel,
            param,
            value,
        }
        .write(&mut ev.data);
        ev
    }

    /// The route every decoded test event travels: sent by 130:1, delivered to 4:2.
    fn source() -> Address {
        Address::new(ClientId::new(130).unwrap(), PortId::new(1).unwrap())
    }
    fn dest() -> Address {
        Address::new(ClientId::new(4).unwrap(), PortId::new(2).unwrap())
    }

    /// `ev` sent over the test route, as the sequencer delivers it, and decoded.
    fn decoded(ev: &sys::snd_seq_event_t) -> LegacyEvent {
        let mut ev = *ev;
        ev.source = sys::snd_seq_addr_t {
            client: 130,
            port: 1,
        };
        ev.dest = sys::snd_seq_addr_t { client: 4, port: 2 };
        // SAFETY: no test event is variable-length but `sysex_is_the_bytes_alsa_delivers`'s,
        // whose bytes outlive the call.
        unsafe { LegacyEvent::from_event(&ev) }.expect("the test route is two addresses")
    }

    /// `ev` decodes to no message: it is `Other`, with its type and route kept.
    fn assert_other(ev: &sys::snd_seq_event_t) {
        assert_eq!(
            decoded(ev),
            LegacyEvent::Other {
                event_type: ev.type_,
                source: source(),
                dest: dest(),
            }
        );
    }

    /// The alsa-lib event `ev` is the channel voice `message` on `channel` both ways, and
    /// `message` on `channel` is the MIDI 1.0 bytes `spec` (Table II: status, then data).
    fn assert_voice(
        ev: &sys::snd_seq_event_t,
        channel: u8,
        message: channel_voice::Message,
        spec: &[u8],
    ) {
        assert_eq!(message.to_bytes(midi_channel(channel)).as_slice(), spec);
        assert_eq!(
            decoded(ev),
            LegacyEvent::ChannelVoice {
                channel: midi_channel(channel),
                message,
                timestamp: None,
                source: source(),
                dest: dest()
            }
        );
        let sent = channel_voice_event(midi_channel(channel), &message);
        assert_eq!((sent.type_, sent.data), (ev.type_, ev.data));
        let mut parser = Parser::new();
        assert_eq!(
            parser.push_all(spec).last(),
            Some(tutti_midi1::Message::ChannelVoice(
                midi_channel(channel),
                message
            ))
        );
    }

    /// As [`voice`], for a system message.
    fn assert_system(ev: &sys::snd_seq_event_t, message: system::Message, spec: &[u8]) {
        assert_eq!(message.to_bytes().as_slice(), spec);
        assert_eq!(
            decoded(ev),
            LegacyEvent::System {
                message,
                timestamp: None,
                source: source(),
                dest: dest()
            }
        );
        let sent = system_event(&message);
        assert_eq!((sent.type_, sent.data), (ev.type_, ev.data));
        assert_eq!(
            Parser::new().push_all(spec).last(),
            Some(tutti_midi1::Message::System(message))
        );
    }

    /// `SND_SEQ_EVENT_NOTEON` is Note On (`9n kk vv`).
    #[test]
    fn noteon_is_note_on() {
        assert_voice(
            &note_event(sys::SND_SEQ_EVENT_NOTEON, 3, 60, 100),
            3,
            channel_voice::Message::NoteOn {
                note: key(60),
                velocity: u7(100),
            },
            &[0x93, 60, 100],
        );
    }

    /// `SND_SEQ_EVENT_NOTEOFF` is Note Off (`8n kk vv`), its release velocity in `velocity`.
    #[test]
    fn noteoff_is_note_off() {
        assert_voice(
            &note_event(sys::SND_SEQ_EVENT_NOTEOFF, 15, 127, 64),
            15,
            channel_voice::Message::NoteOff {
                note: key(127),
                velocity: u7(64),
            },
            &[0x8F, 127, 64],
        );
    }

    /// `SND_SEQ_EVENT_KEYPRESS` is Polyphonic Key Pressure (`An kk vv`), the pressure in
    /// `velocity`.
    #[test]
    fn keypress_is_polyphonic_key_pressure() {
        assert_voice(
            &note_event(sys::SND_SEQ_EVENT_KEYPRESS, 0, 1, 33),
            0,
            channel_voice::Message::PolyphonicKeyPressure {
                note: key(1),
                pressure: u7(33),
            },
            &[0xA0, 1, 33],
        );
    }

    /// `SND_SEQ_EVENT_CONTROLLER` is Control Change (`Bn cc vv`): `param` the controller,
    /// `value` its value.
    #[test]
    fn controller_is_control_change() {
        assert_voice(
            &ctrl_event(sys::SND_SEQ_EVENT_CONTROLLER, 9, 7, 99),
            9,
            channel_voice::Message::ControlChange {
                controller: ControllerNumber::new(7).unwrap(),
                value: u7(99),
            },
            &[0xB9, 7, 99],
        );
    }

    /// `SND_SEQ_EVENT_PGMCHANGE` is Program Change (`Cn pp`): `value` the program.
    #[test]
    fn pgmchange_is_program_change() {
        assert_voice(
            &ctrl_event(sys::SND_SEQ_EVENT_PGMCHANGE, 2, 0, 127),
            2,
            channel_voice::Message::ProgramChange(u7(127)),
            &[0xC2, 127],
        );
    }

    /// `SND_SEQ_EVENT_CHANPRESS` is Channel Pressure (`Dn vv`): `value` the pressure.
    #[test]
    fn chanpress_is_channel_pressure() {
        assert_voice(
            &ctrl_event(sys::SND_SEQ_EVENT_CHANPRESS, 5, 0, 12),
            5,
            channel_voice::Message::ChannelPressure(u7(12)),
            &[0xD5, 12],
        );
    }

    /// `seq_event.h` gives a pitch bend event's `value` as -8192 to 8191, centred on zero, where
    /// the wheel of MIDI 1.0 is 0 to `0x3FFF` centred on `0x2000`: what a send writes.
    #[test]
    fn a_sent_pitch_bend_is_centred_on_zero() {
        for (wheel, value) in [(0, -8192_i32), (0x2000, 0), (0x3FFF, 8191)] {
            let bend = channel_voice::Message::PitchBend(u14(wheel));
            let ev = channel_voice_event(midi_channel(3), &bend);
            assert_eq!(ev.type_, sys::SND_SEQ_EVENT_PITCHBEND);
            assert_eq!(ev.data[0], 3);
            assert_eq!(ev.data[8..12], value.to_ne_bytes());
        }
    }

    /// `SND_SEQ_EVENT_PITCHBEND` is Pitch Bend (`En ll mm`, `0x2000` the centre): its `value` is
    /// `-8192..=8191` (`seq_event.h`), the 14 bit value less `0x2000`.
    #[test]
    fn pitchbend_is_pitch_bend_centred_on_zero() {
        let bend = |value| ctrl_event(sys::SND_SEQ_EVENT_PITCHBEND, 1, 0, value);
        // The wheel at rest: value 0, data bytes `00 40`.
        assert_voice(
            &bend(0),
            1,
            channel_voice::Message::PitchBend(U14::CENTER),
            &[0xE1, 0x00, 0x40],
        );
        assert_voice(
            &bend(-8192),
            1,
            channel_voice::Message::PitchBend(u14(0)),
            &[0xE1, 0x00, 0x00],
        );
        assert_voice(
            &bend(8191),
            1,
            channel_voice::Message::PitchBend(u14(0x3FFF)),
            &[0xE1, 0x7F, 0x7F],
        );
        // 0x0123 is `23 02` (LSB first), value 0x0123 - 0x2000.
        assert_voice(
            &bend(0x0123 - 0x2000),
            1,
            channel_voice::Message::PitchBend(u14(0x0123)),
            &[0xE1, 0x23, 0x02],
        );
        // One past either end is no pitch bend.
        assert_other(&bend(8192));
        assert_other(&bend(-8193));
    }

    /// `SND_SEQ_EVENT_QFRAME` is MTC Quarter Frame (`F1 0nnndddd`): `value` the data byte.
    #[test]
    fn qframe_is_quarter_frame() {
        let ev = ctrl_event(sys::SND_SEQ_EVENT_QFRAME, 0, 0, 0x35);
        assert_system(
            &ev,
            system::Message::Common(Common::QuarterFrame(QuarterFrame::from_data(u7(0x35)))),
            &[0xF1, 0x35],
        );
    }

    /// `SND_SEQ_EVENT_SONGPOS` is Song Position Pointer (`F2 ll mm`): `value` the 14 bit count
    /// of MIDI beats.
    #[test]
    fn songpos_is_song_position_pointer() {
        let ev = ctrl_event(sys::SND_SEQ_EVENT_SONGPOS, 0, 0, 0x0123);
        assert_system(
            &ev,
            system::Message::Common(Common::SongPositionPointer(u14(0x0123))),
            &[0xF2, 0x23, 0x02],
        );
    }

    /// `SND_SEQ_EVENT_SONGSEL` is Song Select (`F3 ss`): `value` the song.
    #[test]
    fn songsel_is_song_select() {
        let ev = ctrl_event(sys::SND_SEQ_EVENT_SONGSEL, 0, 0, 5);
        assert_system(
            &ev,
            system::Message::Common(Common::SongSelect(u7(5))),
            &[0xF3, 5],
        );
    }

    /// The events with no data are the one-byte system messages: `TUNE_REQUEST` `F6`, `CLOCK`
    /// `F8`, `START` `FA`, `CONTINUE` `FB`, `STOP` `FC`, `SENSING` `FE`, `RESET` `FF`.
    #[test]
    fn the_dataless_events_are_the_one_byte_system_messages() {
        let rows = [
            (
                sys::SND_SEQ_EVENT_TUNE_REQUEST,
                system::Message::Common(Common::TuneRequest),
                0xF6,
            ),
            (
                sys::SND_SEQ_EVENT_CLOCK,
                system::Message::RealTime(RealTime::TimingClock),
                0xF8,
            ),
            (
                sys::SND_SEQ_EVENT_START,
                system::Message::RealTime(RealTime::Start),
                0xFA,
            ),
            (
                sys::SND_SEQ_EVENT_CONTINUE,
                system::Message::RealTime(RealTime::Continue),
                0xFB,
            ),
            (
                sys::SND_SEQ_EVENT_STOP,
                system::Message::RealTime(RealTime::Stop),
                0xFC,
            ),
            (
                sys::SND_SEQ_EVENT_SENSING,
                system::Message::RealTime(RealTime::ActiveSensing),
                0xFE,
            ),
            (
                sys::SND_SEQ_EVENT_RESET,
                system::Message::RealTime(RealTime::Reset),
                0xFF,
            ),
        ];
        for (kind, message, status) in rows {
            let mut ev = blank_event();
            ev.type_ = kind;
            assert_system(&ev, message, &[status]);
        }
    }

    /// `SND_SEQ_EVENT_NOTE` is ALSA's note with a duration, its off velocity and duration
    /// kept.
    #[test]
    fn note_keeps_its_off_velocity_and_duration() {
        let mut ev = note_event(sys::SND_SEQ_EVENT_NOTE, 4, 60, 100);
        ev.data[3] = 40;
        ev.data[4..8].copy_from_slice(&480u32.to_ne_bytes());
        assert_eq!(
            decoded(&ev),
            LegacyEvent::Note {
                channel: midi_channel(4),
                note: key(60),
                velocity: u7(100),
                off_velocity: u7(40),
                duration: 480,
                timestamp: None,
                source: source(),
                dest: dest()
            }
        );
    }

    /// `SND_SEQ_EVENT_CONTROL14` carries a controller and its 14 bit value; `NONREGPARAM` and
    /// `REGPARAM` a 14 bit parameter number and a 14 bit value.
    #[test]
    fn the_bundled_controllers_keep_their_14_bit_fields() {
        assert_eq!(
            decoded(&ctrl_event(sys::SND_SEQ_EVENT_CONTROL14, 2, 1, 0x3FFF)),
            LegacyEvent::Control14 {
                channel: midi_channel(2),
                controller: ControllerNumber::new(1).unwrap(),
                value: u14(0x3FFF),
                timestamp: None,
                source: source(),
                dest: dest()
            }
        );
        assert_eq!(
            decoded(&ctrl_event(
                sys::SND_SEQ_EVENT_NONREGPARAM,
                2,
                0x1234,
                0x0567
            )),
            LegacyEvent::NonRegParam {
                channel: midi_channel(2),
                parameter: u14(0x1234),
                value: u14(0x0567),
                timestamp: None,
                source: source(),
                dest: dest()
            }
        );
        assert_eq!(
            decoded(&ctrl_event(sys::SND_SEQ_EVENT_REGPARAM, 2, 0, 0x0200)),
            LegacyEvent::RegParam {
                channel: midi_channel(2),
                parameter: u14(0),
                value: u14(0x0200),
                timestamp: None,
                source: source(),
                dest: dest()
            }
        );
        // A value past 14 bits is no controller value.
        assert_other(&ctrl_event(sys::SND_SEQ_EVENT_CONTROL14, 2, 1, 0x4000));
    }

    /// `SND_SEQ_EVENT_SYSEX` is the bytes alsa-lib delivers, `F0` to `F7` (MIDI 1.0 Table VII),
    /// and the event `send_sysex` builds points at exactly the framed payload.
    #[test]
    fn sysex_is_the_bytes_alsa_delivers() {
        let payload = [u7(0x7E), u7(0x7F), u7(0x09), u7(0x01)];
        let framed: Vec<u8> = system_exclusive(&payload).collect();
        assert_eq!(framed, [0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7]);
        let ev = sysex_event(&framed).unwrap();
        assert_eq!(ev.type_, sys::SND_SEQ_EVENT_SYSEX);
        assert_eq!(
            ev.flags & sys::SND_SEQ_EVENT_LENGTH_MASK,
            sys::SND_SEQ_EVENT_LENGTH_VARIABLE
        );
        assert_eq!(
            decoded(&ev),
            LegacyEvent::SysEx {
                bytes: framed,
                timestamp: None,
                source: source(),
                dest: dest()
            }
        );
        // A fixed-length SYSEX event has no bytes to read.
        let mut fixed = blank_event();
        fixed.type_ = sys::SND_SEQ_EVENT_SYSEX;
        assert_other(&fixed);
    }

    /// A field a message cannot hold makes the event `Other`, never a clamped message.
    #[test]
    fn a_field_out_of_range_is_other() {
        assert_other(&note_event(sys::SND_SEQ_EVENT_NOTEON, 16, 60, 100));
        assert_other(&note_event(sys::SND_SEQ_EVENT_NOTEON, 0, 128, 100));
        assert_other(&note_event(sys::SND_SEQ_EVENT_NOTEON, 0, 60, 128));
        assert_other(&ctrl_event(sys::SND_SEQ_EVENT_CONTROLLER, 0, 128, 0));
        assert_other(&ctrl_event(sys::SND_SEQ_EVENT_CONTROLLER, 0, 7, -1));
        assert_other(&ctrl_event(sys::SND_SEQ_EVENT_PGMCHANGE, 0, 0, 128));
        assert_other(&ctrl_event(sys::SND_SEQ_EVENT_SONGPOS, 0, 0, 0x4000));
    }

    /// A queue control or an SMF event is no MIDI 1.0 message: `TICK`, `TEMPO` and `TIMESIGN`
    /// are `Other`.
    #[test]
    fn an_event_that_is_no_midi_1_message_is_other() {
        for kind in [23, 24, 35, 37] {
            let mut ev = blank_event();
            ev.type_ = kind;
            assert_eq!(
                decoded(&ev),
                LegacyEvent::Other {
                    event_type: kind,
                    source: source(),
                    dest: dest()
                },
                "{kind}"
            );
        }
    }

    /// The timestamp is the event's real time, none when the flags say it is a tick; an announce
    /// event names the address it is about.
    #[test]
    fn the_timestamp_and_the_announcements_are_read() {
        let mut ev = note_event(sys::SND_SEQ_EVENT_NOTEON, 0, 60, 1);
        ev.time[..4].copy_from_slice(&3u32.to_ne_bytes());
        ev.time[4..].copy_from_slice(&500u32.to_ne_bytes());
        ev.flags = sys::SND_SEQ_TIME_STAMP_REAL;
        assert!(matches!(
            decoded(&ev),
            LegacyEvent::ChannelVoice { timestamp: Some(timestamp), .. } if timestamp == Duration::new(3, 500)
        ));
        ev.flags = 0;
        assert!(matches!(
            decoded(&ev),
            LegacyEvent::ChannelVoice {
                timestamp: None,
                ..
            }
        ));
        let mut announce = blank_event();
        announce.type_ = sys::SND_SEQ_EVENT_PORT_START;
        announce.data[..2].copy_from_slice(&[130, 9]);
        assert_eq!(
            decoded(&announce),
            LegacyEvent::Notification {
                notification: Notification::PortStart(crate::Address::new(
                    crate::ClientId::new(130).unwrap(),
                    crate::PortId::new(9).unwrap()
                )),
                source: source(),
                dest: dest(),
            }
        );
        announce.type_ = sys::SND_SEQ_EVENT_PORT_SUBSCRIBED;
        announce.data[..4].copy_from_slice(&[130, 9, 4, 1]);
        assert_eq!(
            decoded(&announce),
            LegacyEvent::Notification {
                notification: Notification::PortSubscribed {
                    sender: crate::Address::new(
                        crate::ClientId::new(130).unwrap(),
                        crate::PortId::new(9).unwrap()
                    ),
                    dest: crate::Address::new(
                        crate::ClientId::new(4).unwrap(),
                        crate::PortId::new(1).unwrap()
                    ),
                },
                source: source(),
                dest: dest(),
            }
        );
    }

    /// An event keeps its type (`TEMPO` is 35 in `seq_event.h`) and the route it travelled,
    /// whatever it is; a route outside the sequencer's tables refuses the event.
    #[test]
    fn every_event_names_its_route_and_other_its_type() {
        let mut ev = blank_event();
        ev.type_ = 35;
        let event = decoded(&ev);
        assert!(matches!(event, LegacyEvent::Other { event_type: 35, .. }));
        assert_eq!((event.source(), event.dest()), (source(), dest()));
        let note = decoded(&note_event(sys::SND_SEQ_EVENT_NOTEON, 0, 60, 1));
        assert_eq!((note.source(), note.dest()), (source(), dest()));

        ev.source.client = 192;
        // SAFETY: the event is fixed length.
        let refused = unsafe { LegacyEvent::from_event(&ev) };
        assert!(matches!(
            refused,
            Err(Error::Number {
                what: "source client",
                id: 192
            })
        ));
        ev.source.client = 0;
        ev.dest.port = 255;
        // SAFETY: the event is fixed length.
        let refused = unsafe { LegacyEvent::from_event(&ev) };
        assert!(matches!(
            refused,
            Err(Error::Number {
                what: "destination port",
                id: 255
            })
        ));
    }
}
