//! A client's ports and their identity: what the sequencer calls things (an address, a
//! port's capabilities and its type), creating and subscribing a port, and walking the
//! sequencer's clients and ports.

use std::ffi::CStr;
use std::ops::{BitAnd, BitOr, BitOrAssign};
use std::os::raw::c_char;

use crate::client::{Client, ClientId, MidiVersion, c_name};
use crate::error::{ENOENT, ENXIO, Error, Operation, check};
use crate::record::Record;
use crate::sys;
use tutti_units::Unit;

/// The number of a port within its client, from 0 to 253.
///
/// 254 and 255 mean "the subscribers" and "everyone" (the kernel's `SNDRV_SEQ_MAX_PORTS` is 254),
/// which [`new`](Self::new) refuses.
///
/// # Examples
///
/// ```
/// use tutti_alsa::PortId;
///
/// assert_eq!(PortId::new(0).map(PortId::get), Some(0));
/// assert_eq!(PortId::new(254), None);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Unit)]
#[unit(range(min = 0, max = 253))]
pub struct PortId(u8);

impl PortId {
    /// From alsa-lib's integer; `None` when it is no port.
    pub(crate) fn from_int(raw: i32) -> Option<Self> {
        Self::new(u8::try_from(raw).ok()?)
    }
}

impl std::fmt::Display for PortId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// Where the sequencer sends an event: a client number and a port number.
///
/// It names a place that can exist, not one that does.
///
/// # Examples
///
/// It prints as `aconnect -l` writes it, and converts to one `u64` that you can store:
///
/// ```
/// use tutti_alsa::{Address, ClientId, PortId};
///
/// let address = Address::new(ClientId::new(130).unwrap(), PortId::new(0).unwrap());
/// assert_eq!(address.to_string(), "130:0");
///
/// // The client is in the upper 32 bits, the port in the lower.
/// let stored = u64::from(address);
/// assert_eq!(stored, 130 << 32);
/// assert_eq!(Address::try_from(stored), Ok(address));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Address {
    client: ClientId,
    port: PortId,
}

impl Address {
    /// The system's announce port, `0:1` (`SND_SEQ_CLIENT_SYSTEM`,
    /// `SND_SEQ_PORT_SYSTEM_ANNOUNCE`), which tells of clients and ports starting, exiting and
    /// changing.
    ///
    /// Subscribe to it with [`Client::connect_from`] and read [`Notification`](crate::Notification)s.
    pub const ANNOUNCE: Self = Self::new(ClientId::SYSTEM, PortId::new(1).unwrap());

    /// Creates the address of port `port` of client `client`.
    ///
    /// See [`Address`](Self) for an example.
    #[must_use]
    pub const fn new(client: ClientId, port: PortId) -> Self {
        Self { client, port }
    }

    /// From alsa-lib's integers; `None` when either is no address.
    pub(crate) fn from_ints(client: i32, port: i32) -> Option<Self> {
        Some(Self::new(
            ClientId::from_int(client)?,
            PortId::from_int(port)?,
        ))
    }

    /// Returns the client.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_alsa::Address;
    ///
    /// assert_eq!(Address::ANNOUNCE.client().get(), 0);
    /// assert_eq!(Address::ANNOUNCE.port().get(), 1);
    /// ```
    #[must_use]
    pub const fn client(self) -> ClientId {
        self.client
    }

    /// Returns the port within its client.
    ///
    /// See [`client`](Self::client) for an example.
    #[must_use]
    pub const fn port(self) -> PortId {
        self.port
    }
}

/// The sequencer's own notation, `client:port` (as `aconnect -l` writes it).
impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.client, self.port)
    }
}

/// The address as one number a caller can store: the client in the upper half,
/// the port in the lower.
impl From<Address> for u64 {
    fn from(address: Address) -> Self {
        (u64::from(address.client.get()) << 32) | u64::from(address.port.get())
    }
}

/// The error of turning a number back into an [`Address`]: no address makes that number.
///
/// It holds the number.
///
/// # Examples
///
/// ```
/// use tutti_alsa::{Address, TryFromU64Error};
///
/// // A bit above the client's byte: refused, not cut down to some other port.
/// assert_eq!(Address::try_from(1_u64 << 40), Err(TryFromU64Error(1 << 40)));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, thiserror::Error)]
#[error("{0:#x} is no sequencer address")]
pub struct TryFromU64Error(pub u64);

/// The number [`From<Address> for u64`](Address) makes, back to its address.
/// A number that is not one of those (a bit above either byte, or a pair past the
/// tables) is refused rather than truncated to whichever port its low bits name.
impl TryFrom<u64> for Address {
    type Error = TryFromU64Error;

    fn try_from(raw: u64) -> Result<Self, TryFromU64Error> {
        let (client, port) = (raw >> 32, raw & 0xFFFF_FFFF);
        let (Ok(client), Ok(port)) = (u8::try_from(client), u8::try_from(port)) else {
            return Err(TryFromU64Error(raw));
        };
        match (ClientId::new(client), PortId::new(port)) {
            (Some(client), Some(port)) => Ok(Self::new(client, port)),
            _ => Err(TryFromU64Error(raw)),
        }
    }
}

/// Prints `bits` as the names of the flags in `table` it holds, then the bits with no name as
/// one hex number: `Name(READ | WRITE | 0x8000)`, and `Name(0x0)` for the empty set.
fn debug_flags(
    f: &mut std::fmt::Formatter<'_>,
    type_name: &str,
    table: &[(&str, u32)],
    bits: u32,
) -> std::fmt::Result {
    write!(f, "{type_name}(")?;
    let mut rest = bits;
    let mut first = true;
    for &(name, flag) in table {
        if bits & flag == flag {
            if !first {
                f.write_str(" | ")?;
            }
            f.write_str(name)?;
            first = false;
            rest &= !flag;
        }
    }
    if rest != 0 || first {
        if !first {
            f.write_str(" | ")?;
        }
        write!(f, "{rest:#x}")?;
    }
    f.write_str(")")
}

const CAP_NAMES: [(&str, u32); 10] = [
    ("READ", sys::SND_SEQ_PORT_CAP_READ),
    ("WRITE", sys::SND_SEQ_PORT_CAP_WRITE),
    ("SYNC_READ", sys::SND_SEQ_PORT_CAP_SYNC_READ),
    ("SYNC_WRITE", sys::SND_SEQ_PORT_CAP_SYNC_WRITE),
    ("DUPLEX", sys::SND_SEQ_PORT_CAP_DUPLEX),
    ("SUBS_READ", sys::SND_SEQ_PORT_CAP_SUBS_READ),
    ("SUBS_WRITE", sys::SND_SEQ_PORT_CAP_SUBS_WRITE),
    ("NO_EXPORT", sys::SND_SEQ_PORT_CAP_NO_EXPORT),
    ("INACTIVE", sys::SND_SEQ_PORT_CAP_INACTIVE),
    ("UMP_ENDPOINT", sys::SND_SEQ_PORT_CAP_UMP_ENDPOINT),
];

const TYPE_NAMES: [(&str, u32); 16] = [
    ("SPECIFIC", sys::SND_SEQ_PORT_TYPE_SPECIFIC),
    ("MIDI_GENERIC", sys::SND_SEQ_PORT_TYPE_MIDI_GENERIC),
    ("MIDI_GM", sys::SND_SEQ_PORT_TYPE_MIDI_GM),
    ("MIDI_GS", sys::SND_SEQ_PORT_TYPE_MIDI_GS),
    ("MIDI_XG", sys::SND_SEQ_PORT_TYPE_MIDI_XG),
    ("MIDI_MT32", sys::SND_SEQ_PORT_TYPE_MIDI_MT32),
    ("MIDI_GM2", sys::SND_SEQ_PORT_TYPE_MIDI_GM2),
    ("MIDI_UMP", sys::SND_SEQ_PORT_TYPE_MIDI_UMP),
    ("SYNTH", sys::SND_SEQ_PORT_TYPE_SYNTH),
    ("DIRECT_SAMPLE", sys::SND_SEQ_PORT_TYPE_DIRECT_SAMPLE),
    ("SAMPLE", sys::SND_SEQ_PORT_TYPE_SAMPLE),
    ("HARDWARE", sys::SND_SEQ_PORT_TYPE_HARDWARE),
    ("SOFTWARE", sys::SND_SEQ_PORT_TYPE_SOFTWARE),
    ("SYNTHESIZER", sys::SND_SEQ_PORT_TYPE_SYNTHESIZER),
    ("PORT", sys::SND_SEQ_PORT_TYPE_PORT),
    ("APPLICATION", sys::SND_SEQ_PORT_TYPE_APPLICATION),
];

/// An event's `source` and `dest` as addresses: a received event names real ports, so a
/// number outside the sequencer's tables is [`Error::Number`].
pub(crate) fn read_route(
    source: sys::snd_seq_addr_t,
    dest: sys::snd_seq_addr_t,
) -> Result<(Address, Address), Error> {
    let address = |addr: sys::snd_seq_addr_t, client: &'static str, port: &'static str| {
        let client = ClientId::new(addr.client).ok_or(Error::Number {
            what: client,
            id: i32::from(addr.client),
        })?;
        let port = PortId::new(addr.port).ok_or(Error::Number {
            what: port,
            id: i32::from(addr.port),
        })?;
        Ok(Address::new(client, port))
    };
    Ok((
        address(source, "source client", "source port")?,
        address(dest, "destination client", "destination port")?,
    ))
}

/// What a port allows others to do: a set of `SND_SEQ_PORT_CAP_*` flags.
///
/// `Default` is the empty set. `Debug` prints the names of the flags, and any bits without a name
/// as one hex number.
///
/// # Examples
///
/// A port that others can write to needs two flags, one to write and one to subscribe:
///
/// ```
/// use tutti_alsa::PortCaps;
///
/// let input = PortCaps::WRITE | PortCaps::SUBS_WRITE;
/// assert!(input.can_write_to());
/// assert!(!input.can_read_from());
/// assert!(!PortCaps::WRITE.can_write_to());
/// assert_eq!(format!("{input:?}"), "PortCaps(WRITE | SUBS_WRITE)");
/// ```
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PortCaps(u32);

impl PortCaps {
    /// `SND_SEQ_PORT_CAP_READ`: Data can be read from the port.
    pub const READ: Self = Self(sys::SND_SEQ_PORT_CAP_READ);
    /// `SND_SEQ_PORT_CAP_WRITE`: Data can be sent to the port.
    pub const WRITE: Self = Self(sys::SND_SEQ_PORT_CAP_WRITE);
    /// `SND_SEQ_PORT_CAP_SYNC_READ`: The synchronisation bit of the read direction.
    pub const SYNC_READ: Self = Self(sys::SND_SEQ_PORT_CAP_SYNC_READ);
    /// `SND_SEQ_PORT_CAP_SYNC_WRITE`: The synchronisation bit of the write direction.
    pub const SYNC_WRITE: Self = Self(sys::SND_SEQ_PORT_CAP_SYNC_WRITE);
    /// `SND_SEQ_PORT_CAP_DUPLEX`: Reading and writing go together.
    pub const DUPLEX: Self = Self(sys::SND_SEQ_PORT_CAP_DUPLEX);
    /// `SND_SEQ_PORT_CAP_SUBS_READ`: Others may subscribe to what the port sends.
    pub const SUBS_READ: Self = Self(sys::SND_SEQ_PORT_CAP_SUBS_READ);
    /// `SND_SEQ_PORT_CAP_SUBS_WRITE`: Others may subscribe the port to what they send.
    pub const SUBS_WRITE: Self = Self(sys::SND_SEQ_PORT_CAP_SUBS_WRITE);
    /// `SND_SEQ_PORT_CAP_NO_EXPORT`: No third client may connect the port.
    pub const NO_EXPORT: Self = Self(sys::SND_SEQ_PORT_CAP_NO_EXPORT);
    /// `SND_SEQ_PORT_CAP_INACTIVE`: The port is there and not in use.
    pub const INACTIVE: Self = Self(sys::SND_SEQ_PORT_CAP_INACTIVE);
    /// `SND_SEQ_PORT_CAP_UMP_ENDPOINT`: The port that stands for a whole UMP Endpoint.
    pub const UMP_ENDPOINT: Self = Self(sys::SND_SEQ_PORT_CAP_UMP_ENDPOINT);

    /// The set a port reports, bits this crate has no name for kept.
    pub(crate) const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    /// Returns the bits, as alsa-lib takes them.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_alsa::PortCaps;
    ///
    /// // `SND_SEQ_PORT_CAP_READ` is 1 and `..._SUBS_READ` is 0x20.
    /// assert_eq!((PortCaps::READ | PortCaps::SUBS_READ).bits(), 0x21);
    /// ```
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Returns `true` if every flag of `other` is in this set.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_alsa::PortCaps;
    ///
    /// let caps = PortCaps::READ | PortCaps::SUBS_READ;
    /// assert!(caps.contains(PortCaps::READ));
    /// assert!(!caps.contains(PortCaps::READ | PortCaps::WRITE));
    /// ```
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Returns `true` if another client can subscribe to what the port sends.
    ///
    /// That takes both [`READ`](Self::READ) and [`SUBS_READ`](Self::SUBS_READ). A port with only the
    /// first cannot be connected to. See [`PortCaps`] for an example.
    #[must_use]
    pub const fn can_read_from(self) -> bool {
        self.contains(Self(Self::READ.0 | Self::SUBS_READ.0))
    }

    /// Returns `true` if another client can subscribe to write to the port.
    ///
    /// That takes both [`WRITE`](Self::WRITE) and [`SUBS_WRITE`](Self::SUBS_WRITE). See [`PortCaps`]
    /// for an example.
    #[must_use]
    pub const fn can_write_to(self) -> bool {
        self.contains(Self(Self::WRITE.0 | Self::SUBS_WRITE.0))
    }
}

impl std::fmt::Debug for PortCaps {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        debug_flags(f, "PortCaps", &CAP_NAMES, self.0)
    }
}

impl BitOr for PortCaps {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for PortCaps {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl BitAnd for PortCaps {
    type Output = Self;

    fn bitand(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

/// What a port is: a set of `SND_SEQ_PORT_TYPE_*` flags.
///
/// `Default` is the empty set. `Debug` prints the names of the flags, and any bits without a name
/// as one hex number.
///
/// # Examples
///
/// ```
/// use tutti_alsa::PortType;
///
/// let kind = PortType::MIDI_UMP | PortType::APPLICATION;
/// assert!(kind.contains(PortType::MIDI_UMP));
/// assert!(!kind.contains(PortType::HARDWARE));
/// ```
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PortType(u32);

impl PortType {
    /// `SND_SEQ_PORT_TYPE_SPECIFIC`: What passes through the port means something only to its device.
    pub const SPECIFIC: Self = Self(sys::SND_SEQ_PORT_TYPE_SPECIFIC);
    /// `SND_SEQ_PORT_TYPE_MIDI_GENERIC`: The port takes MIDI.
    pub const MIDI_GENERIC: Self = Self(sys::SND_SEQ_PORT_TYPE_MIDI_GENERIC);
    /// `SND_SEQ_PORT_TYPE_MIDI_GM`: The device follows General MIDI.
    pub const MIDI_GM: Self = Self(sys::SND_SEQ_PORT_TYPE_MIDI_GM);
    /// `SND_SEQ_PORT_TYPE_MIDI_GS`: The device follows Roland's GS.
    pub const MIDI_GS: Self = Self(sys::SND_SEQ_PORT_TYPE_MIDI_GS);
    /// `SND_SEQ_PORT_TYPE_MIDI_XG`: The device follows Yamaha's XG.
    pub const MIDI_XG: Self = Self(sys::SND_SEQ_PORT_TYPE_MIDI_XG);
    /// `SND_SEQ_PORT_TYPE_MIDI_MT32`: The device behaves as a Roland MT-32.
    pub const MIDI_MT32: Self = Self(sys::SND_SEQ_PORT_TYPE_MIDI_MT32);
    /// `SND_SEQ_PORT_TYPE_MIDI_GM2`: The device follows General MIDI 2.
    pub const MIDI_GM2: Self = Self(sys::SND_SEQ_PORT_TYPE_MIDI_GM2);
    /// `SND_SEQ_PORT_TYPE_MIDI_UMP`: The port carries Universal MIDI Packets.
    pub const MIDI_UMP: Self = Self(sys::SND_SEQ_PORT_TYPE_MIDI_UMP);
    /// `SND_SEQ_PORT_TYPE_SYNTH`: The port takes the sequencer's sample events (`SND_SEQ_EVENT_SAMPLE_xxx`), which are not MIDI.
    pub const SYNTH: Self = Self(sys::SND_SEQ_PORT_TYPE_SYNTH);
    /// `SND_SEQ_PORT_TYPE_DIRECT_SAMPLE`: Instruments load into the port by `SND_SEQ_EVENT_INSTR_xxx` events sent directly.
    pub const DIRECT_SAMPLE: Self = Self(sys::SND_SEQ_PORT_TYPE_DIRECT_SAMPLE);
    /// `SND_SEQ_PORT_TYPE_SAMPLE`: Instruments load into the port by `SND_SEQ_EVENT_INSTR_xxx` events, sent directly or through a queue.
    pub const SAMPLE: Self = Self(sys::SND_SEQ_PORT_TYPE_SAMPLE);
    /// `SND_SEQ_PORT_TYPE_HARDWARE`: The port of a physical device.
    pub const HARDWARE: Self = Self(sys::SND_SEQ_PORT_TYPE_HARDWARE);
    /// `SND_SEQ_PORT_TYPE_SOFTWARE`: A port made by a program or driver alone.
    pub const SOFTWARE: Self = Self(sys::SND_SEQ_PORT_TYPE_SOFTWARE);
    /// `SND_SEQ_PORT_TYPE_SYNTHESIZER`: What is sent to the port is made into sound.
    pub const SYNTHESIZER: Self = Self(sys::SND_SEQ_PORT_TYPE_SYNTHESIZER);
    /// `SND_SEQ_PORT_TYPE_PORT`: A connector to whatever is plugged in, as a DIN socket is.
    pub const PORT: Self = Self(sys::SND_SEQ_PORT_TYPE_PORT);
    /// `SND_SEQ_PORT_TYPE_APPLICATION`: A program's own port, such as a sequencer's or an editor's.
    pub const APPLICATION: Self = Self(sys::SND_SEQ_PORT_TYPE_APPLICATION);

    /// The set a port reports, bits this crate has no name for kept.
    pub(crate) const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    /// Returns the bits, as alsa-lib takes them.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_alsa::PortType;
    ///
    /// // `SND_SEQ_PORT_TYPE_MIDI_UMP` is bit 7 and `..._APPLICATION` bit 20.
    /// assert_eq!((PortType::MIDI_UMP | PortType::APPLICATION).bits(), 0x10_0080);
    /// ```
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Returns `true` if every flag of `other` is in this set. See [`PortType`] for an example.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl std::fmt::Debug for PortType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        debug_flags(f, "PortType", &TYPE_NAMES, self.0)
    }
}

impl BitOr for PortType {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for PortType {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl BitAnd for PortType {
    type Output = Self;

    fn bitand(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

/// One client of the sequencer, as [`Client::clients`] lists it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ClientInfo {
    /// The client's number.
    pub id: ClientId,
    /// The client's name (`snd_seq_client_info_get_name`).
    pub name: String,
    /// The MIDI version the client declares, with or without a UMP Endpoint; `None` for a legacy
    /// client.
    pub midi_version: Option<MidiVersion>,
}

/// One port of a client, as [`Client::ports`] lists it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PortInfo {
    /// The port's address.
    pub address: Address,
    /// The port's name (`snd_seq_port_info_get_name`).
    pub name: String,
    /// What the port allows.
    pub caps: PortCaps,
    /// What the port is.
    pub port_type: PortType,
    /// Whether the port stays in the MIDI 1.0 Protocol whatever its client declared
    /// (`snd_seq_port_info_get_ump_is_midi1`): the kernel delivers MIDI 1.0 to it, as the port
    /// of a MIDI 1.0 Function Block of a MIDI 2.0 device has it. `None` with an alsa-lib older
    /// than 1.2.13, which cannot say.
    pub keeps_midi1: Option<bool>,
}

/// A C string alsa-lib owns, copied: its text, lossily, and empty for NULL.
fn string_from_ptr(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    // SAFETY: non-NULL, and alsa-lib's info getters return NUL-terminated
    // strings valid until the owning info record is freed or changed; copied
    // at once, so nothing borrows past that point.
    unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned()
}

/// A filled client record, copied out.
fn read_client_info(record: &Record<sys::snd_seq_client_info_t>) -> Result<ClientInfo, Error> {
    // SAFETY: `record` is a live record a query filled; the name is copied before the
    // record changes.
    let (id, name, version) = unsafe {
        (
            sys::snd_seq_client_info_get_client(record.as_ptr()),
            string_from_ptr(sys::snd_seq_client_info_get_name(record.as_ptr())),
            sys::snd_seq_client_info_get_midi_version(record.as_ptr()),
        )
    };
    Ok(ClientInfo {
        id: ClientId::from_int(id).ok_or(Error::Number { what: "client", id })?,
        name,
        midi_version: MidiVersion::from_raw(version)?,
    })
}

/// A filled port record of client `number`, copied out.
fn read_port_info(
    record: &Record<sys::snd_seq_port_info_t>,
    number: i32,
) -> Result<PortInfo, Error> {
    // SAFETY: `record` is a live record a query filled; the name is copied before the
    // record changes.
    let (port, name, caps, port_type) = unsafe {
        (
            sys::snd_seq_port_info_get_port(record.as_ptr()),
            string_from_ptr(sys::snd_seq_port_info_get_name(record.as_ptr())),
            sys::snd_seq_port_info_get_capability(record.as_ptr()),
            sys::snd_seq_port_info_get_type(record.as_ptr()),
        )
    };
    #[cfg(alsa_ump_create)]
    // SAFETY: as above.
    let keeps_midi1 =
        Some(unsafe { sys::snd_seq_port_info_get_ump_is_midi1(record.as_ptr()) } != 0);
    #[cfg(not(alsa_ump_create))]
    let keeps_midi1 = None;
    Ok(PortInfo {
        address: Address::from_ints(number, port).ok_or(Error::NotAddress {
            client: number,
            port,
        })?,
        name,
        caps: PortCaps::from_bits(caps),
        port_type: PortType::from_bits(port_type),
        keeps_midi1,
    })
}

/// The sequencer's clients, one at a time. Made by [`Client::clients`].
///
/// An item is an error when a query failed, after which the iterator ends, or when the sequencer
/// returned a number that is no client.
#[derive(Debug)]
#[must_use = "iterators are lazy and do nothing unless consumed"]
pub struct Clients<'a> {
    client: &'a Client,
    record: Record<sys::snd_seq_client_info_t>,
    ended: bool,
}

impl Iterator for Clients<'_> {
    type Item = Result<ClientInfo, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.ended {
            return None;
        }
        // SAFETY: `self.client` is open and `record` is a live record, which the
        // query reads the last client from and fills with the next.
        let rc =
            unsafe { sys::snd_seq_query_next_client(self.client.as_ptr(), self.record.as_ptr()) };
        if rc == ENOENT {
            self.ended = true;
            return None;
        }
        if let Err(error) = check(rc, Operation::QueryNextClient) {
            self.ended = true;
            return Some(Err(error));
        }
        Some(read_client_info(&self.record))
    }
}

impl std::iter::FusedIterator for Clients<'_> {}

/// The ports of one client, one at a time. Made by [`Client::ports`].
///
/// An item is an error when a query failed, after which the iterator ends, or when the sequencer
/// returned a port outside its tables.
#[derive(Debug)]
#[must_use = "iterators are lazy and do nothing unless consumed"]
pub struct Ports<'a> {
    client: &'a Client,
    record: Record<sys::snd_seq_port_info_t>,
    /// The client's number, for an error naming a port past the tables.
    number: i32,
    ended: bool,
}

impl Iterator for Ports<'_> {
    type Item = Result<PortInfo, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.ended {
            return None;
        }
        // SAFETY: `self.client` is open and `record` is a live record, which the
        // query reads the last port from and fills with the next.
        let rc =
            unsafe { sys::snd_seq_query_next_port(self.client.as_ptr(), self.record.as_ptr()) };
        if rc == ENOENT {
            self.ended = true;
            return None;
        }
        if let Err(error) = check(rc, Operation::QueryNextPort) {
            self.ended = true;
            return Some(Err(error));
        }
        Some(read_port_info(&self.record, self.number))
    }
}

impl std::iter::FusedIterator for Ports<'_> {}

impl Client {
    /// Returns the sequencer's clients, this one and the system client among them.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NullPointer`] or the code of a failed allocation. A query that fails is an
    /// item of the iterator.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, MidiVersion};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// for info in client.clients()? {
    ///     let info = info?;
    ///     println!("{}: {}", info.id, info.name);
    /// }
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn clients(&self) -> Result<Clients<'_>, Error> {
        let record = Record::<sys::snd_seq_client_info_t>::new()?;
        // SAFETY: `record` is a live record; the query walks from the client set
        // here, and -1 starts at the first.
        unsafe { sys::snd_seq_client_info_set_client(record.as_ptr(), -1) };
        Ok(Clients {
            client: self,
            record,
            ended: false,
        })
    }

    /// Returns the ports of `client`, in order.
    ///
    /// For a client that does not exist, or that exits during the walk, the one item is an error with
    /// `-ENXIO`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NullPointer`] or the code of a failed allocation. A query that fails is an
    /// item of the iterator.
    ///
    /// # Examples
    ///
    /// Listing the ports that you can read from:
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, MidiVersion};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// for info in client.clients()? {
    ///     for port in client.ports(info?.id)? {
    ///         let port = port?;
    ///         if port.caps.can_read_from() {
    ///             println!("{} {}", port.address, port.name);
    ///         }
    ///     }
    /// }
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn ports(&self, client: ClientId) -> Result<Ports<'_>, Error> {
        let record = Record::<sys::snd_seq_port_info_t>::new()?;
        let number = i32::from(client.get());
        // SAFETY: `record` is a live record; the query walks from the port set here,
        // and -1 starts at the first.
        unsafe {
            sys::snd_seq_port_info_set_client(record.as_ptr(), number);
            sys::snd_seq_port_info_set_port(record.as_ptr(), -1);
        }
        Ok(Ports {
            client: self,
            record,
            number,
            ended: false,
        })
    }

    /// Returns the client numbered `client`, or `None` if there is none.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NullPointer`] or the code of the call that failed.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, ClientId, MidiVersion};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// let system = client.client_info(ClientId::SYSTEM)?;
    /// println!("{:?}", system.map(|info| info.name));
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn client_info(&self, client: ClientId) -> Result<Option<ClientInfo>, Error> {
        let record = Record::<sys::snd_seq_client_info_t>::new()?;
        // SAFETY: `self.as_ptr()` is open and `record` is a live record.
        let rc = unsafe {
            sys::snd_seq_get_any_client_info(
                self.as_ptr(),
                i32::from(client.get()),
                record.as_ptr(),
            )
        };
        if rc == ENOENT {
            return Ok(None);
        }
        check(rc, Operation::GetAnyClientInfo)?;
        read_client_info(&record).map(Some)
    }

    /// Returns the port at `address`, or `None` if the client or the port does not exist.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NullPointer`] or the code of the call that failed.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_alsa::{Address, Client, MidiVersion};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// // The announce port is always there.
    /// assert!(client.port_info(Address::ANNOUNCE)?.is_some());
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn port_info(&self, address: Address) -> Result<Option<PortInfo>, Error> {
        let record = Record::<sys::snd_seq_port_info_t>::new()?;
        let number = i32::from(address.client().get());
        // SAFETY: `self.as_ptr()` is open and `record` is a live record.
        let rc = unsafe {
            sys::snd_seq_get_any_port_info(
                self.as_ptr(),
                number,
                i32::from(address.port().get()),
                record.as_ptr(),
            )
        };
        if rc == ENXIO || rc == ENOENT {
            return Ok(None);
        }
        check(rc, Operation::GetAnyPortInfo)?;
        read_port_info(&record, number).map(Some)
    }

    /// Creates a port on this client and returns its number.
    ///
    /// `caps` says what others may do with the port and `port_type` what it is.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NulInName`] for a name with a NUL byte, `snd_seq_create_simple_port`'s code,
    /// or [`Error::Number`] if the sequencer gives a number that is no port.
    ///
    /// # Examples
    ///
    /// An output port, which others may read and subscribe to:
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, MidiVersion, PortCaps, PortType};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// let port = client.open_port(
    ///     "out",
    ///     PortCaps::READ | PortCaps::SUBS_READ,
    ///     PortType::MIDI_UMP | PortType::APPLICATION,
    /// )?;
    /// # client.delete_simple_port(port)?;
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn open_port(
        &self,
        name: &str,
        caps: PortCaps,
        port_type: PortType,
    ) -> Result<PortId, Error> {
        let c_name = c_name(name)?;
        // SAFETY: `self.as_ptr()` is open; `c_name` outlives the call.
        let rc = unsafe {
            sys::snd_seq_create_simple_port(
                self.as_ptr(),
                c_name.as_ptr(),
                caps.bits(),
                port_type.bits(),
            )
        };
        let id = check(rc, Operation::CreateSimplePort)?;
        PortId::from_int(id).ok_or(Error::Number { what: "port", id })
    }

    /// Deletes one of this client's ports and its subscriptions. The sequencer announces the exit.
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_delete_simple_port`'s code when this client has no such port.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, MidiVersion, PortCaps, PortType};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// let port = client.open_port("temporary", PortCaps::default(), PortType::APPLICATION)?;
    /// client.delete_simple_port(port)?;
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn delete_simple_port(&self, port: PortId) -> Result<(), Error> {
        // SAFETY: `self.as_ptr()` is open; the port is a plain integer the sequencer
        // validates.
        let rc = unsafe { sys::snd_seq_delete_simple_port(self.as_ptr(), i32::from(port.get())) };
        check(rc, Operation::DeleteSimplePort).map(drop)
    }

    /// Subscribes `port` to what the port at `source` sends, so that you can read it.
    ///
    /// With [`Address::ANNOUNCE`] as `source`, the port reads the system's notices.
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_connect_from`'s code, as when the address does not exist.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_alsa::{Address, Client, MidiVersion, PortCaps, PortType};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// let port = client.open_port("notices", PortCaps::WRITE, PortType::APPLICATION)?;
    /// client.connect_from(port, Address::ANNOUNCE)?;
    /// # client.disconnect_from(port, Address::ANNOUNCE)?;
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn connect_from(&self, port: PortId, source: Address) -> Result<(), Error> {
        // SAFETY: `self.as_ptr()` is open; the arguments are plain integers the
        // sequencer validates.
        let rc = unsafe {
            sys::snd_seq_connect_from(
                self.as_ptr(),
                i32::from(port.get()),
                i32::from(source.client().get()),
                i32::from(source.port().get()),
            )
        };
        check(rc, Operation::ConnectFrom).map(drop)
    }

    /// Subscribes the port at `dest` to what `port` sends.
    ///
    /// After this, [`send_to_subscribers`](Self::send_to_subscribers) on `port` reaches `dest`.
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_connect_to`'s code, as when the address does not exist.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_alsa::{Address, Client, PortId};
    /// use tutti_ump::Ump;
    ///
    /// fn play(client: &Client, out: PortId, synth: Address) -> Result<(), tutti_alsa::Error> {
    ///     client.connect_to(out, synth)?;
    ///     // MIDI 2.0 Note On: middle C (60) at full velocity.
    ///     client.send_to_subscribers(out, &Ump::masked([0x4090_3C00, 0xFFFF_0000, 0, 0]))?;
    ///     client.disconnect_to(out, synth)
    /// }
    /// ```
    pub fn connect_to(&self, port: PortId, dest: Address) -> Result<(), Error> {
        // SAFETY: `self.as_ptr()` is open; the arguments are plain integers the
        // sequencer validates.
        let rc = unsafe {
            sys::snd_seq_connect_to(
                self.as_ptr(),
                i32::from(port.get()),
                i32::from(dest.client().get()),
                i32::from(dest.port().get()),
            )
        };
        check(rc, Operation::ConnectTo).map(drop)
    }

    /// Removes a subscription made by [`connect_from`](Self::connect_from).
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_disconnect_from`'s code when there is no such subscription.
    ///
    /// # Examples
    ///
    /// See [`connect_from`](Self::connect_from) for an example.
    pub fn disconnect_from(&self, port: PortId, source: Address) -> Result<(), Error> {
        // SAFETY: `self.as_ptr()` is open; the arguments are plain integers the
        // sequencer validates.
        let rc = unsafe {
            sys::snd_seq_disconnect_from(
                self.as_ptr(),
                i32::from(port.get()),
                i32::from(source.client().get()),
                i32::from(source.port().get()),
            )
        };
        check(rc, Operation::DisconnectFrom).map(drop)
    }

    /// Removes a subscription made by [`connect_to`](Self::connect_to), which shows both.
    ///
    /// # Errors
    ///
    /// Returns `snd_seq_disconnect_to`'s code when there is no such subscription.
    ///
    /// # Examples
    ///
    /// See [`connect_to`](Self::connect_to) for an example.
    pub fn disconnect_to(&self, port: PortId, dest: Address) -> Result<(), Error> {
        // SAFETY: `self.as_ptr()` is open; the arguments are plain integers the
        // sequencer validates.
        let rc = unsafe {
            sys::snd_seq_disconnect_to(
                self.as_ptr(),
                i32::from(port.get()),
                i32::from(dest.client().get()),
                i32::from(dest.port().get()),
            )
        };
        check(rc, Operation::DisconnectTo).map(drop)
    }

    /// Reads one of this client's ports into a record, lets `edit` change it,
    /// and writes it back; the sequencer announces the change.
    pub(crate) fn edit_port(
        &self,
        port: PortId,
        edit: impl FnOnce(*mut sys::snd_seq_port_info_t),
    ) -> Result<(), Error> {
        let info = Record::<sys::snd_seq_port_info_t>::new()?;
        // SAFETY: `self.as_ptr()` is open and `info` is a live record.
        let rc = unsafe {
            sys::snd_seq_get_port_info(self.as_ptr(), i32::from(port.get()), info.as_ptr())
        };
        check(rc, Operation::GetPortInfo)?;
        edit(info.as_ptr());
        // SAFETY: `self.as_ptr()` is open and `info` is a live record.
        let rc = unsafe {
            sys::snd_seq_set_port_info(self.as_ptr(), i32::from(port.get()), info.as_ptr())
        };
        check(rc, Operation::SetPortInfo).map(drop)
    }

    /// Changes what one of this client's ports allows. The sequencer announces the change.
    ///
    /// # Errors
    ///
    /// Returns the code of the call that failed.
    ///
    /// # Examples
    ///
    /// Closing a port to new subscribers:
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, MidiVersion, PortCaps, PortType};
    ///
    /// let client = Client::open("example", MidiVersion::Midi2)?;
    /// let port = client.open_port(
    ///     "in",
    ///     PortCaps::WRITE | PortCaps::SUBS_WRITE,
    ///     PortType::MIDI_UMP,
    /// )?;
    /// client.set_port_caps(port, PortCaps::WRITE)?;
    /// # Ok::<(), tutti_alsa::Error>(())
    /// ```
    pub fn set_port_caps(&self, port: PortId, caps: PortCaps) -> Result<(), Error> {
        self.edit_port(port, |info| {
            // SAFETY: `info` is a live record, filled from this client's port.
            unsafe { sys::snd_seq_port_info_set_capability(info, caps.bits()) };
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tutti_test_support::range_contract::{RangeContract, check_range_contract};

    /// A client below 192 is a client; 192 and up is the broadcast range and is
    /// refused, as `TryFrom` and `From` agree.
    #[test]
    fn a_client_past_the_table_is_refused() {
        assert_eq!(ClientId::new(191).map(ClientId::get), Some(191));
        assert_eq!(ClientId::new(0).map(ClientId::get), Some(0));
        assert_eq!(ClientId::new(192), None);
        assert_eq!(ClientId::new(255), None);
        check_range_contract(&RangeContract {
            new: ClientId::new,
            get: ClientId::get,
            valid: &[0, 1, 130, 191],
            invalid: &[192, 193, 255],
        });
        assert_eq!(u8::from(ClientId::new(130).unwrap()), 130);
        assert_eq!(ClientId::from_int(-1), None);
        assert_eq!(ClientId::from_int(256), None);
    }

    /// A port below 254 is a port; 254 ("the subscribers") and 255 ("everyone")
    /// are refused.
    #[test]
    fn a_port_past_the_table_is_refused() {
        assert_eq!(PortId::new(253).map(PortId::get), Some(253));
        assert_eq!(PortId::new(254), None);
        assert_eq!(PortId::new(255), None);
        check_range_contract(&RangeContract {
            new: PortId::new,
            get: PortId::get,
            valid: &[0, 1, 200, 253],
            invalid: &[254, 255],
        });
        assert_eq!(u8::from(PortId::new(9).unwrap()), 9);
        assert_eq!(PortId::from_int(-1), None);
    }

    /// The integers alsa-lib gives are an address when both are in range, and
    /// nothing otherwise, a negative included.
    #[test]
    fn alsa_integers_are_an_address_only_in_range() {
        assert_eq!(
            Address::from_ints(130, 9),
            Some(Address::new(
                ClientId::new(130).unwrap(),
                PortId::new(9).unwrap()
            ))
        );
        assert_eq!(Address::from_ints(-1, 0), None);
        assert_eq!(Address::from_ints(0, 256), None);
        assert_eq!(Address::from_ints(192, 0), None);
        assert_eq!(Address::from_ints(0, 254), None);
    }

    /// Packing puts the client above the port, and every address unpacks to what
    /// went in, at the ends of both ranges.
    #[test]
    fn a_packed_address_unpacks_to_itself() {
        assert_eq!(
            u64::from(Address::new(
                ClientId::new(5).unwrap(),
                PortId::new(3).unwrap()
            )),
            (5 << 32) | 3
        );
        for client in [0, 1, 128, 191] {
            for port in [0, 1, 253] {
                let address =
                    Address::new(ClientId::new(client).unwrap(), PortId::new(port).unwrap());
                assert_eq!(Address::try_from(u64::from(address)), Ok(address));
            }
        }
    }

    /// A number no address packs to is refused whole, not truncated to a port:
    /// a bit above a byte in either half, a pair past the tables, or the low
    /// half of a CoreMIDI-style 32-bit unique id.
    #[test]
    fn a_number_no_address_made_is_refused() {
        for raw in [
            1 << 40,
            (1 << 32) | 0x100,
            0x100 << 32,
            192 << 32,
            254,
            0xDEAD_BEEF,
            u64::MAX,
        ] {
            assert_eq!(
                Address::try_from(raw),
                Err(TryFromU64Error(raw)),
                "{raw:#x}"
            );
        }
    }

    /// The flags are the kernel's values: READ 1, WRITE 2, SUBS_READ 32,
    /// SUBS_WRITE 64, UMP_ENDPOINT 512; MIDI_GENERIC 2, MIDI_UMP 128 and APPLICATION 1<<20.
    #[test]
    fn caps_are_the_kernels_flag_values() {
        assert_eq!(PortCaps::READ.bits(), 0x01);
        assert_eq!(PortCaps::WRITE.bits(), 0x02);
        assert_eq!(PortCaps::SUBS_READ.bits(), 0x20);
        assert_eq!(PortCaps::SUBS_WRITE.bits(), 0x40);
        assert_eq!(PortCaps::UMP_ENDPOINT.bits(), 0x200);
        assert_eq!(PortType::MIDI_GENERIC.bits(), 0x2);
        assert_eq!(PortType::MIDI_UMP.bits(), 0x80);
        assert_eq!(PortType::APPLICATION.bits(), 1 << 20);
    }

    /// Reading from a port takes both the read and the subscribe-read bit, and
    /// writing to it both of its pair; neither alone, and neither direction's pair
    /// grants the other.
    #[test]
    fn a_direction_needs_its_raw_and_its_subscribe_bit() {
        let read = PortCaps::READ | PortCaps::SUBS_READ;
        let write = PortCaps::WRITE | PortCaps::SUBS_WRITE;
        assert!(read.can_read_from() && !read.can_write_to());
        assert!(write.can_write_to() && !write.can_read_from());
        assert!(!PortCaps::READ.can_read_from());
        assert!(!PortCaps::SUBS_READ.can_read_from());
        assert!(!PortCaps::WRITE.can_write_to());
        assert!(!PortCaps::SUBS_WRITE.can_write_to());
        assert!((read | write).can_read_from() && (read | write).can_write_to());
        assert!(!PortCaps::from_bits(0).can_read_from());
        // A bit with no name stays and does not change the answer.
        assert!(PortCaps::from_bits(read.bits() | 0x8000).can_read_from());
    }

    /// An id prints as its number and an address as the sequencer's `client:port`.
    #[test]
    fn ids_and_addresses_print_as_the_sequencer_writes_them() {
        let address = Address::new(ClientId::new(130).unwrap(), PortId::new(9).unwrap());
        assert_eq!(address.client().to_string(), "130");
        assert_eq!(address.port().to_string(), "9");
        assert_eq!(address.to_string(), "130:9");
        assert_eq!(Address::ANNOUNCE.to_string(), "0:1");
    }

    /// `Debug` names the flags a set holds, then the bits that have no name.
    #[test]
    fn debug_prints_flag_names_not_a_number() {
        assert_eq!(format!("{:?}", PortCaps::default()), "PortCaps(0x0)");
        assert_eq!(
            format!("{:?}", PortCaps::READ | PortCaps::SUBS_READ),
            "PortCaps(READ | SUBS_READ)"
        );
        assert_eq!(
            format!(
                "{:?}",
                PortCaps::from_bits(PortCaps::UMP_ENDPOINT.bits() | 0x8000)
            ),
            "PortCaps(UMP_ENDPOINT | 0x8000)"
        );
        assert_eq!(
            format!("{:?}", PortCaps::from_bits(0x8000)),
            "PortCaps(0x8000)"
        );
        assert_eq!(
            format!("{:?}", PortType::MIDI_UMP | PortType::APPLICATION),
            "PortType(MIDI_UMP | APPLICATION)"
        );
        assert_eq!(format!("{:?}", PortType::default()), "PortType(0x0)");
        // Every name in the tables is a distinct flag of the kernel's.
        for (names, width) in [(&CAP_NAMES[..], 10), (&TYPE_NAMES[..], 16)] {
            assert_eq!(names.len(), width);
            assert!(names.iter().all(|&(_, flag)| flag.count_ones() == 1));
        }
    }

    #[test]
    fn flag_sets_combine_intersect_and_test_membership() {
        let mut caps = PortCaps::default();
        assert_eq!(caps.bits(), 0);
        caps |= PortCaps::WRITE;
        caps |= PortCaps::SUBS_WRITE;
        assert_eq!(caps, PortCaps::WRITE | PortCaps::SUBS_WRITE);
        assert!(caps.contains(PortCaps::WRITE));
        assert!(!caps.contains(PortCaps::READ));
        assert_eq!(caps & PortCaps::READ, PortCaps::default());
        assert_eq!(caps & PortCaps::WRITE, PortCaps::WRITE);

        let mut kind = PortType::default();
        assert_eq!(kind.bits(), 0);
        kind |= PortType::MIDI_UMP;
        assert_eq!(kind, PortType::MIDI_UMP);
        assert!(!kind.contains(PortType::APPLICATION));
        assert!((kind | PortType::APPLICATION).contains(PortType::APPLICATION));
        assert_eq!(
            (kind | PortType::APPLICATION) & PortType::APPLICATION,
            PortType::APPLICATION
        );
    }

    /// The record's MIDI 1.0 flag is the port's, from a record written with alsa-lib's own
    /// setters: no sequencer is opened.
    #[cfg(alsa_ump_create)]
    #[test]
    fn a_ports_midi1_flag_is_read_from_its_record() {
        unsafe extern "C" {
            fn snd_seq_port_info_set_ump_is_midi1(info: *mut sys::snd_seq_port_info_t, is: i32);
        }
        let record = Record::<sys::snd_seq_port_info_t>::new().unwrap();
        for flag in [true, false] {
            // SAFETY: `record` is live.
            unsafe {
                sys::snd_seq_port_info_set_client(record.as_ptr(), 20);
                sys::snd_seq_port_info_set_port(record.as_ptr(), 1);
                snd_seq_port_info_set_ump_is_midi1(record.as_ptr(), i32::from(flag));
            }
            let port = read_port_info(&record, 20).unwrap();
            assert_eq!(port.keeps_midi1, Some(flag));
        }
    }
}
