//! The process's session with the sequencer: an open client, its protocol and its poll
//! descriptors.

use std::ffi::CString;
use std::os::fd::BorrowedFd;
use std::os::raw::c_uint;

use crate::error::{Error, Operation, check};
use crate::sys;
use tutti_ump::stream::Protocol;
use tutti_units::Unit;

/// The number of one client on the sequencer, from 0 to 191.
///
/// The numbers above 191 are broadcast addresses (the kernel's `SNDRV_SEQ_MAX_CLIENTS` is 192),
/// which [`new`](Self::new) refuses.
///
/// # Examples
///
/// ```
/// use tutti_alsa::ClientId;
///
/// assert_eq!(ClientId::new(130).map(ClientId::get), Some(130));
/// assert_eq!(ClientId::new(192), None);
/// assert_eq!(ClientId::SYSTEM.get(), 0);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Unit)]
#[unit(range(min = 0, max = 191))]
pub struct ClientId(u8);

impl ClientId {
    /// The sequencer's own client (`SND_SEQ_CLIENT_SYSTEM`), with its Timer and Announce ports.
    pub const SYSTEM: Self = Self::new(0).unwrap();

    /// From alsa-lib's integer; `None` when it is no client.
    pub(crate) fn from_int(raw: i32) -> Option<Self> {
        Self::new(u8::try_from(raw).ok()?)
    }
}

impl std::fmt::Display for ClientId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// A name as a C string.
///
/// # Errors
///
/// [`Error::NulInName`] when `name` has a NUL, which a C string cannot hold.
pub(crate) fn c_name(name: &str) -> Result<CString, Error> {
    CString::new(name).map_err(|source| Error::NulInName { source })
}

/// The longest client name the sequencer keeps, in bytes.
///
/// alsa-lib's `snd_seq_client_info_t` holds a name of 64 bytes with its NUL. A longer name is
/// refused with [`Error::NameTooLong`], never cut.
pub const MAX_CLIENT_NAME: usize = 63;

/// A client name as a C string.
///
/// # Errors
///
/// [`Error::NulInName`] when `name` has a NUL, [`Error::NameTooLong`] when it is longer
/// than 63 bytes, which alsa-lib would cut.
pub(crate) fn client_name(name: &str) -> Result<CString, Error> {
    if name.len() > MAX_CLIENT_NAME {
        return Err(Error::NameTooLong {
            len: name.len(),
            max: MAX_CLIENT_NAME,
        });
    }
    c_name(name)
}

/// The MIDI protocol a UMP client asks to receive.
///
/// The kernel converts what a source sends into this protocol at the port.
///
/// # Examples
///
/// It converts to and from [`tutti_ump`'s `Protocol`](Protocol):
///
/// ```
/// use tutti_alsa::MidiVersion;
/// use tutti_ump::stream::Protocol;
///
/// assert_eq!(MidiVersion::from(Protocol::Midi2), MidiVersion::Midi2);
/// assert_eq!(Protocol::from(MidiVersion::Midi1), Protocol::Midi1);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MidiVersion {
    /// MIDI 1.0 in UMP packets (type 2). A MIDI 1.0 source arrives as it is, and the kernel
    /// narrows a MIDI 2.0 source.
    Midi1,
    /// MIDI 2.0 Protocol in UMP packets (type 4). The kernel up-converts a MIDI 1.0 source.
    Midi2,
}

impl MidiVersion {
    /// What a client record's MIDI version says: `None` for a legacy client.
    ///
    /// # Errors
    ///
    /// [`Error::OsValue`] for a version that is neither.
    pub(crate) fn from_raw(raw: i32) -> Result<Option<Self>, Error> {
        match raw {
            sys::SND_SEQ_CLIENT_LEGACY_MIDI => Ok(None),
            sys::SND_SEQ_CLIENT_UMP_MIDI_1_0 => Ok(Some(Self::Midi1)),
            sys::SND_SEQ_CLIENT_UMP_MIDI_2_0 => Ok(Some(Self::Midi2)),
            other => Err(Error::OsValue {
                what: "MIDI version",
                value: other.cast_unsigned(),
            }),
        }
    }

    fn to_raw(self) -> i32 {
        match self {
            Self::Midi1 => sys::SND_SEQ_CLIENT_UMP_MIDI_1_0,
            Self::Midi2 => sys::SND_SEQ_CLIENT_UMP_MIDI_2_0,
        }
    }
}

/// The version a client that speaks `protocol` asks for.
impl From<Protocol> for MidiVersion {
    fn from(protocol: Protocol) -> Self {
        match protocol {
            Protocol::Midi1 => Self::Midi1,
            Protocol::Midi2 => Self::Midi2,
        }
    }
}

/// The protocol a client of `version` speaks.
impl From<MidiVersion> for Protocol {
    fn from(version: MidiVersion) -> Self {
        match version {
            MidiVersion::Midi1 => Self::Midi1,
            MidiVersion::Midi2 => Self::Midi2,
        }
    }
}

/// An open client of the sequencer, which speaks UMP.
///
/// Everything the crate does starts here. It owns the `snd_seq_t` and closes it on drop, and
/// its ports and queues go with it.
///
/// It is non-blocking: [`read_event`](Client::read_event) returns `None` when nothing is queued,
/// and a send into a full destination is refused with `-EAGAIN`. It is `Send` and not `Sync`, so
/// one thread uses it at a time.
///
/// A client opened with [`open_legacy`](Client::open_legacy) has the same type and reads
/// [`LegacyEvent`](crate::LegacyEvent)s instead.
///
/// # Examples
///
/// ```no_run
/// use tutti_alsa::{Client, MidiVersion};
///
/// let client = Client::open("my sequencer", MidiVersion::Midi2)?;
/// println!("this is client {}", client.id().get());
/// # Ok::<(), tutti_alsa::Error>(())
/// ```
#[derive(Debug)]
pub struct Client {
    seq: *mut sys::snd_seq_t,
    /// The client's number: what a sent event names as its source.
    pub(crate) id: ClientId,
}

// SAFETY: a `Client` owns its `snd_seq_t` outright: no other copy of the pointer
// exists and `Drop` closes it once. alsa-lib's sequencer documentation names no thread
// that a handle is tied to, so the owner may move, and every use moves with it. The
// `*mut` field keeps `Client` `!Sync`, so two threads never call into the handle at once.
unsafe impl Send for Client {}

impl Client {
    /// Opens a UMP client named `name` that receives `version`.
    ///
    /// Other clients see the name, of at most 63 bytes. See [`Client`] for an example, and
    /// [`open_legacy`](Self::open_legacy) for a MIDI 1.0 byte client.
    ///
    /// The kernel converts between UMP and legacy events at the port (kernel 6.5 or newer) unless the
    /// destination client turned that off with [`set_ump_conversion`](Self::set_ump_conversion).
    ///
    /// # Errors
    ///
    /// Returns [`Error::NameTooLong`] for a name past 63 bytes, [`Error::NulInName`] for a name with a
    /// NUL byte, or the alsa-lib call that failed with its code.
    ///
    /// # Platform-specific behavior
    ///
    /// On Linux this calls `snd_seq_open`, then `snd_seq_set_client_midi_version`, which is what
    /// makes it a UMP client.
    pub fn open(name: &str, version: MidiVersion) -> Result<Self, Error> {
        let client = Self::open_plain(name)?;
        client.set_midi_version(version)?;
        Ok(client)
    }

    /// Turns the kernel's conversion of the events sent to this client on or off.
    ///
    /// With it on, which is how a new client starts, a UMP packet sent to a legacy client arrives as
    /// legacy events, and a legacy event sent to a UMP client arrives as UMP packets. With it off,
    /// an event arrives as the sender made it.
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_set_client_ump_conversion`'s code.
    ///
    /// # Examples
    ///
    /// Receiving every event in the sender's own form:
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, MidiVersion};
    ///
    /// let client = Client::open("monitor", MidiVersion::Midi2)?;
    /// client.set_ump_conversion(false)?;
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn set_ump_conversion(&self, enable: bool) -> Result<(), Error> {
        // SAFETY: `self.seq` is open.
        let rc = unsafe { sys::snd_seq_set_client_ump_conversion(self.seq, i32::from(enable)) };
        check(rc, Operation::SetClientUmpConversion).map(drop)
    }

    /// Changes the protocol this UMP client receives.
    ///
    /// It applies to events that arrive after the call. If you learn a source's protocol only by
    /// asking through an open client, call this before you subscribe to the source.
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_set_client_midi_version`'s code.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, MidiVersion};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// client.set_midi_version(MidiVersion::Midi1)?;
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn set_midi_version(&self, version: MidiVersion) -> Result<(), Error> {
        // SAFETY: `self.seq` is open.
        let rc = unsafe { sys::snd_seq_set_client_midi_version(self.seq, version.to_raw()) };
        check(rc, Operation::SetClientMidiVersion).map(drop)
    }

    /// `snd_seq_open` and the name: a client that is not yet a UMP client.
    pub(crate) fn open_plain(name: &str) -> Result<Self, Error> {
        // `"hw"`, not `"default"`. The sequencer is a kernel device, and `hw`
        // addresses it directly; `default` routes through a config-file plugin
        // that, on at least Ubuntu, **cannot be opened non-blocking**: it
        // returns `-ENOENT` for `SND_SEQ_NONBLOCK`, which read as "no MIDI
        // inputs" rather than as an open failure.
        let device = c"hw";
        let mut seq: *mut sys::snd_seq_t = std::ptr::null_mut();

        // SAFETY: `seq` is a valid out-pointer; `device` is a NUL-terminated
        // literal that outlives the call.
        let rc = unsafe {
            sys::snd_seq_open(
                &mut seq,
                device.as_ptr(),
                sys::SND_SEQ_OPEN_DUPLEX,
                sys::SND_SEQ_NONBLOCK,
            )
        };
        check(rc, Operation::Open)?;
        // Owned from here: any failure below closes it by `Drop`.
        let mut client = Self {
            seq,
            id: ClientId::new(0).unwrap(),
        };

        let c_name = client_name(name)?;
        // SAFETY: `client.seq` is open; `c_name` outlives the call.
        let rc = unsafe { sys::snd_seq_set_client_name(client.seq, c_name.as_ptr()) };
        check(rc, Operation::SetClientName)?;

        // SAFETY: `client.seq` is open.
        let rc = unsafe { sys::snd_seq_client_id(client.seq) };
        let id = check(rc, Operation::ClientId)?;
        client.id = ClientId::from_int(id).ok_or(Error::Number { what: "client", id })?;
        Ok(client)
    }

    /// Returns this client's number, which other clients address events to.
    #[must_use]
    pub fn id(&self) -> ClientId {
        self.id
    }

    /// Returns the client's input descriptors as `pollfd`s, with `revents` zero.
    ///
    /// Use [`input_descriptors`](Self::input_descriptors) with a safe `poll` wrapper. This one is for
    /// calling `poll(2)` yourself.
    ///
    /// The descriptors stay open until the client drops, and you never close them. After `poll(2)`,
    /// read the result with [`poll_descriptors_revents`](Self::poll_descriptors_revents), not from the
    /// `revents` fields (alsa-lib, `snd_seq_poll_descriptors`).
    ///
    /// # Errors
    ///
    /// Returns the code of the descriptor query that failed.
    ///
    /// # Examples
    ///
    /// Waiting at most 100 ms for an event:
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, MidiVersion};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// let mut polls = client.poll_descriptors()?;
    /// // SAFETY: `polls` is a live array of `polls.len()` entries.
    /// unsafe { libc::poll(polls.as_mut_ptr(), polls.len() as libc::nfds_t, 100) };
    /// if client.poll_descriptors_revents(&mut polls)? & libc::POLLIN as u16 != 0 {
    ///     println!("{:?}", client.read_event()?);
    /// }
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn poll_descriptors(&self) -> Result<Vec<libc::pollfd>, Error> {
        let events = libc::POLLIN;
        // SAFETY: `self` is open.
        let rc = unsafe { sys::snd_seq_poll_descriptors_count(self.as_ptr(), events) };
        let count = check(rc, Operation::PollDescriptorsCount)?;
        let space = count as usize;
        let mut polls = vec![
            libc::pollfd {
                fd: -1,
                events: 0,
                revents: 0
            };
            space
        ];
        // SAFETY: `polls` is `space` `pollfd`s, which is `count` of them, and
        // alsa-lib writes at most that many.
        let rc = unsafe {
            sys::snd_seq_poll_descriptors(
                self.as_ptr(),
                polls.as_mut_ptr().cast(),
                c_uint::try_from(space).unwrap_or(c_uint::MAX),
                events,
            )
        };
        check(rc, Operation::PollDescriptors)?;
        Ok(polls)
    }

    /// Returns the client's input descriptors, borrowed, so that you can wait for events.
    ///
    /// A descriptor is readable when the kernel has events for the client. alsa-lib reads them in
    /// blocks and keeps the rest, which the descriptor no longer shows. So call
    /// [`read_event`](Self::read_event) until it returns `None` before you wait again.
    ///
    /// The borrow ends before the client drops, which closes the descriptors.
    ///
    /// # Errors
    ///
    /// Returns the code of the descriptor query that failed.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use rustix::event::{PollFd, PollFlags, poll};
    /// use tutti_alsa::{Client, MidiVersion};
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// let descriptors = client.input_descriptors()?;
    /// let mut polls: Vec<_> = descriptors
    ///     .iter()
    ///     .map(|fd| PollFd::new(fd, PollFlags::IN))
    ///     .collect();
    /// // Waits until something arrives, then reads all of it.
    /// poll(&mut polls, None)?;
    /// while let Some(event) = client.read_event()? {
    ///     println!("{event:?}");
    /// }
    /// # Ok(())
    /// # }
    /// ```
    pub fn input_descriptors(&self) -> Result<Vec<BorrowedFd<'_>>, Error> {
        let polls = self.poll_descriptors()?;
        Ok(polls
            .iter()
            // SAFETY: alsa-lib gave each descriptor and keeps it open until the client
            // closes in `Drop`, which the `&self` borrow outlasts.
            .map(|poll| unsafe { BorrowedFd::borrow_raw(poll.fd) })
            .collect())
    }

    /// Returns what a `poll(2)` on [`poll_descriptors`](Self::poll_descriptors) found, as `POLLIN`,
    /// `POLLERR` and `POLLNVAL` bits.
    ///
    /// See [`poll_descriptors`](Self::poll_descriptors) for an example.
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_poll_descriptors_revents`'s code, which is `-EINVAL` unless `polls` is the one
    /// descriptor alsa-lib gave.
    pub fn poll_descriptors_revents(&self, polls: &mut [libc::pollfd]) -> Result<u16, Error> {
        let mut revents: u16 = 0;
        // SAFETY: `polls` is `polls.len()` `pollfd`s, which alsa-lib reads and does not
        // write; `revents` is a valid out-pointer.
        let rc = unsafe {
            sys::snd_seq_poll_descriptors_revents(
                self.as_ptr(),
                polls.as_mut_ptr().cast(),
                c_uint::try_from(polls.len()).unwrap_or(c_uint::MAX),
                &mut revents,
            )
        };
        check(rc, Operation::PollDescriptorsRevents)?;
        Ok(revents)
    }

    /// Renames this client. The sequencer announces the change.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NulInName`] for a name with a NUL byte and [`Error::NameTooLong`] for one past
    /// 63 bytes, renaming nothing. Else it returns `snd_seq_set_client_name`'s code.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, Error, MidiVersion};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// client.rename("piano roll")?;
    /// assert!(matches!(
    ///     client.rename(&"a".repeat(64)),
    ///     Err(Error::NameTooLong { len: 64, max: 63 })
    /// ));
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn rename(&self, name: &str) -> Result<(), Error> {
        let c_name = client_name(name)?;
        // SAFETY: `self.seq` is open; `c_name` outlives the call.
        let rc = unsafe { sys::snd_seq_set_client_name(self.seq, c_name.as_ptr()) };
        check(rc, Operation::SetClientName).map(drop)
    }

    /// The sequencer handle, for the crate's other modules.
    pub(crate) fn as_ptr(&self) -> *mut sys::snd_seq_t {
        self.seq
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: opened by `open`, closed exactly once: `seq` is private and
        // never reassigned.
        unsafe { sys::snd_seq_close(self.seq) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `seq.h`'s client MIDI versions: 0 legacy, 1 and 2 the UMP protocols; no other is read
    /// as one of them.
    #[test]
    fn a_client_midi_version_reads_as_seq_h_numbers_it() {
        assert_eq!(MidiVersion::from_raw(0).unwrap(), None);
        assert_eq!(MidiVersion::from_raw(1).unwrap(), Some(MidiVersion::Midi1));
        assert_eq!(MidiVersion::from_raw(2).unwrap(), Some(MidiVersion::Midi2));
        assert!(matches!(
            MidiVersion::from_raw(3),
            Err(Error::OsValue { value: 3, .. })
        ));
    }

    /// Each protocol asks for the number `seq.h` gives it, and reads back.
    #[test]
    fn a_protocol_is_the_version_seq_h_numbers_for_it() {
        for (protocol, raw) in [(Protocol::Midi1, 1), (Protocol::Midi2, 2)] {
            assert_eq!(MidiVersion::from(protocol).to_raw(), raw);
            assert_eq!(Protocol::from(MidiVersion::from(protocol)), protocol);
        }
    }

    /// A name with a NUL is refused, not renamed.
    #[test]
    fn a_name_with_a_nul_is_refused() {
        assert!(matches!(c_name("a\0b"), Err(Error::NulInName { .. })));
        assert_eq!(c_name("ok").unwrap().to_str(), Ok("ok"));
    }

    /// A client name keeps up to 63 bytes (the 64-byte field less its NUL) and refuses
    /// more, by name, counting bytes and not characters.
    #[test]
    fn a_client_name_past_63_bytes_is_refused() {
        assert!(client_name(&"a".repeat(63)).is_ok());
        assert!(matches!(
            client_name(&"a".repeat(64)),
            Err(Error::NameTooLong { len: 64, max: 63 })
        ));
        // 32 two-byte characters are 64 bytes.
        assert!(matches!(
            client_name(&"é".repeat(32)),
            Err(Error::NameTooLong { len: 64, .. })
        ));
        assert!(matches!(client_name("a\0b"), Err(Error::NulInName { .. })));
    }
}
