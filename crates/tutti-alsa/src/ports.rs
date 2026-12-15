//! A client's ports and their identity: what the sequencer calls things (an address, a
//! port's capabilities and its type), creating and subscribing a port, and walking the
//! sequencer's clients and ports.

use std::ffi::CStr;
use std::ops::{BitAnd, BitOr, BitOrAssign};
use std::os::raw::c_char;
use std::ptr::NonNull;

use crate::client::{Client, c_name};
use crate::error::{Error, Operation, check};
use crate::sys;

/// The sequencer's client table holds 192 clients (the kernel's SNDRV_SEQ_MAX_CLIENTS):
/// the numbers `0..=191`. Above them are the broadcast addresses.
const CLIENTS: u8 = 192;
/// A client holds 254 ports (the kernel's SNDRV_SEQ_MAX_PORTS): the numbers `0..=253`.
/// 254 and 255 name "the subscribers" and "everyone".
const PORTS: u8 = 254;

// `ClientId`, `PortId` and `Address` are range types written by hand; `Address` is a pair.

/// A client's number in the sequencer: `0..=191`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClientId(u8);

impl ClientId {
    /// The client `raw`; `None` past the sequencer's client table.
    #[must_use]
    pub const fn new(raw: u8) -> Option<Self> {
        if raw < CLIENTS { Some(Self(raw)) } else { None }
    }

    /// From alsa-lib's integer; `None` when it is no client.
    pub(crate) fn from_int(raw: i32) -> Option<Self> {
        Self::new(u8::try_from(raw).ok()?)
    }

    /// The number.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }
}

impl std::fmt::Display for ClientId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl From<ClientId> for u8 {
    fn from(id: ClientId) -> Self {
        id.0
    }
}

impl TryFrom<u8> for ClientId {
    type Error = u8;

    fn try_from(raw: u8) -> Result<Self, u8> {
        Self::new(raw).ok_or(raw)
    }
}

/// A port's number within its client: `0..=253`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PortId(u8);

impl PortId {
    /// The port `raw`; `None` for the broadcast numbers 254 and 255.
    #[must_use]
    pub const fn new(raw: u8) -> Option<Self> {
        if raw < PORTS { Some(Self(raw)) } else { None }
    }

    /// From alsa-lib's integer; `None` when it is no port.
    pub(crate) fn from_int(raw: i32) -> Option<Self> {
        Self::new(u8::try_from(raw).ok()?)
    }

    /// The number.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }
}

impl std::fmt::Display for PortId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl From<PortId> for u8 {
    fn from(id: PortId) -> Self {
        id.0
    }
}

impl TryFrom<u8> for PortId {
    type Error = u8;

    fn try_from(raw: u8) -> Result<Self, u8> {
        Self::new(raw).ok_or(raw)
    }
}

/// A port of a client: the pair the sequencer addresses events and
/// subscriptions by. It names a place that can exist, not one that does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Address {
    client: ClientId,
    port: PortId,
}

impl Address {
    /// The system client's announce port (`SND_SEQ_CLIENT_SYSTEM`,
    /// `SND_SEQ_PORT_SYSTEM_ANNOUNCE`), which sends an event whenever a client or
    /// port starts, exits or changes.
    pub const ANNOUNCE: Self = Self::new(ClientId(0), PortId(1));

    /// The port `port` of client `client`.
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

    /// The client.
    #[must_use]
    pub const fn client(self) -> ClientId {
        self.client
    }

    /// The port within its client.
    #[must_use]
    pub const fn port(self) -> PortId {
        self.port
    }
}

/// The address as one number a caller can store: the client in the upper half,
/// the port in the lower.
/// The sequencer's own notation, `client:port` (as `aconnect -l` writes it).
impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.client, self.port)
    }
}

impl From<Address> for u64 {
    fn from(address: Address) -> Self {
        (u64::from(address.client.get()) << 32) | u64::from(address.port.get())
    }
}

/// The number [`From<Address> for u64`](Address) makes, back to its address.
/// A number that is not one of those (a bit above either byte, or a pair past the
/// tables) is refused rather than truncated to whichever port its low bits name.
impl TryFrom<u64> for Address {
    type Error = u64;

    fn try_from(raw: u64) -> Result<Self, u64> {
        let (client, port) = (raw >> 32, raw & 0xFFFF_FFFF);
        let (Ok(client), Ok(port)) = (u8::try_from(client), u8::try_from(port)) else {
            return Err(raw);
        };
        match (ClientId::new(client), PortId::new(port)) {
            (Some(client), Some(port)) => Ok(Self::new(client, port)),
            _ => Err(raw),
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
pub(crate) fn route_of(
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

/// What a port allows (`SND_SEQ_PORT_CAP_*`), a set of flags.
/// `Default` is the empty set. `Debug` prints the names of the flags in the set, and the bits
/// with no name as one hex number.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PortCaps(u32);

impl PortCaps {
    /// `SND_SEQ_PORT_CAP_READ`: readable from this port.
    pub const READ: Self = Self(sys::SND_SEQ_PORT_CAP_READ);
    /// `SND_SEQ_PORT_CAP_WRITE`: writable to this port.
    pub const WRITE: Self = Self(sys::SND_SEQ_PORT_CAP_WRITE);
    /// `SND_SEQ_PORT_CAP_SYNC_READ`: allow read subscriptions.
    pub const SYNC_READ: Self = Self(sys::SND_SEQ_PORT_CAP_SYNC_READ);
    /// `SND_SEQ_PORT_CAP_SYNC_WRITE`: allow write subscriptions.
    pub const SYNC_WRITE: Self = Self(sys::SND_SEQ_PORT_CAP_SYNC_WRITE);
    /// `SND_SEQ_PORT_CAP_DUPLEX`: allow read/write duplex.
    pub const DUPLEX: Self = Self(sys::SND_SEQ_PORT_CAP_DUPLEX);
    /// `SND_SEQ_PORT_CAP_SUBS_READ`: allow read subscription.
    pub const SUBS_READ: Self = Self(sys::SND_SEQ_PORT_CAP_SUBS_READ);
    /// `SND_SEQ_PORT_CAP_SUBS_WRITE`: allow write subscription.
    pub const SUBS_WRITE: Self = Self(sys::SND_SEQ_PORT_CAP_SUBS_WRITE);
    /// `SND_SEQ_PORT_CAP_NO_EXPORT`: routing not allowed.
    pub const NO_EXPORT: Self = Self(sys::SND_SEQ_PORT_CAP_NO_EXPORT);
    /// `SND_SEQ_PORT_CAP_INACTIVE`: inactive port.
    pub const INACTIVE: Self = Self(sys::SND_SEQ_PORT_CAP_INACTIVE);
    /// `SND_SEQ_PORT_CAP_UMP_ENDPOINT`: UMP Endpoint port.
    pub const UMP_ENDPOINT: Self = Self(sys::SND_SEQ_PORT_CAP_UMP_ENDPOINT);

    /// The set a port reports, bits this crate has no name for kept.
    pub(crate) const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    /// The bits, as alsa-lib takes them.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Whether every capability of `other` is in this set.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether another client can subscribe to read what the port sends: it is
    /// readable and subscribable. A port that is readable but not
    /// subscribe-readable cannot be connected to.
    #[must_use]
    pub const fn can_read_from(self) -> bool {
        self.contains(Self(Self::READ.0 | Self::SUBS_READ.0))
    }

    /// Whether another client can subscribe to write to the port: it is
    /// writable and subscribable.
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

/// What a port is (`SND_SEQ_PORT_TYPE_*`), a set of flags.
/// `Default` is the empty set. `Debug` prints the names of the flags in the set, and the bits
/// with no name as one hex number.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct PortType(u32);

impl PortType {
    /// `SND_SEQ_PORT_TYPE_SPECIFIC`: Messages sent from/to this port have device-specific semantics.
    pub const SPECIFIC: Self = Self(sys::SND_SEQ_PORT_TYPE_SPECIFIC);
    /// `SND_SEQ_PORT_TYPE_MIDI_GENERIC`: This port understands MIDI messages.
    pub const MIDI_GENERIC: Self = Self(sys::SND_SEQ_PORT_TYPE_MIDI_GENERIC);
    /// `SND_SEQ_PORT_TYPE_MIDI_GM`: This port is compatible with the General MIDI specification.
    pub const MIDI_GM: Self = Self(sys::SND_SEQ_PORT_TYPE_MIDI_GM);
    /// `SND_SEQ_PORT_TYPE_MIDI_GS`: This port is compatible with the Roland GS standard.
    pub const MIDI_GS: Self = Self(sys::SND_SEQ_PORT_TYPE_MIDI_GS);
    /// `SND_SEQ_PORT_TYPE_MIDI_XG`: This port is compatible with the Yamaha XG specification.
    pub const MIDI_XG: Self = Self(sys::SND_SEQ_PORT_TYPE_MIDI_XG);
    /// `SND_SEQ_PORT_TYPE_MIDI_MT32`: This port is compatible with the Roland MT-32.
    pub const MIDI_MT32: Self = Self(sys::SND_SEQ_PORT_TYPE_MIDI_MT32);
    /// `SND_SEQ_PORT_TYPE_MIDI_GM2`: This port is compatible with the General MIDI 2 specification.
    pub const MIDI_GM2: Self = Self(sys::SND_SEQ_PORT_TYPE_MIDI_GM2);
    /// `SND_SEQ_PORT_TYPE_MIDI_UMP`: This port is a UMP port.
    pub const MIDI_UMP: Self = Self(sys::SND_SEQ_PORT_TYPE_MIDI_UMP);
    /// `SND_SEQ_PORT_TYPE_SYNTH`: This port understands SND_SEQ_EVENT_SAMPLE_xxx messages (these are not MIDI messages).
    pub const SYNTH: Self = Self(sys::SND_SEQ_PORT_TYPE_SYNTH);
    /// `SND_SEQ_PORT_TYPE_DIRECT_SAMPLE`: Instruments can be downloaded to this port (with SND_SEQ_EVENT_INSTR_xxx messages sent directly).
    pub const DIRECT_SAMPLE: Self = Self(sys::SND_SEQ_PORT_TYPE_DIRECT_SAMPLE);
    /// `SND_SEQ_PORT_TYPE_SAMPLE`: Instruments can be downloaded to this port (with SND_SEQ_EVENT_INSTR_xxx messages sent directly or through a queue).
    pub const SAMPLE: Self = Self(sys::SND_SEQ_PORT_TYPE_SAMPLE);
    /// `SND_SEQ_PORT_TYPE_HARDWARE`: This port is implemented in hardware.
    pub const HARDWARE: Self = Self(sys::SND_SEQ_PORT_TYPE_HARDWARE);
    /// `SND_SEQ_PORT_TYPE_SOFTWARE`: This port is implemented in software.
    pub const SOFTWARE: Self = Self(sys::SND_SEQ_PORT_TYPE_SOFTWARE);
    /// `SND_SEQ_PORT_TYPE_SYNTHESIZER`: Messages sent to this port will generate sounds.
    pub const SYNTHESIZER: Self = Self(sys::SND_SEQ_PORT_TYPE_SYNTHESIZER);
    /// `SND_SEQ_PORT_TYPE_PORT`: This port may connect to other devices (whose characteristics are not known).
    pub const PORT: Self = Self(sys::SND_SEQ_PORT_TYPE_PORT);
    /// `SND_SEQ_PORT_TYPE_APPLICATION`: This port belongs to an application, such as a sequencer or editor.
    pub const APPLICATION: Self = Self(sys::SND_SEQ_PORT_TYPE_APPLICATION);

    /// The set a port reports, bits this crate has no name for kept.
    pub(crate) const fn from_bits(bits: u32) -> Self {
        Self(bits)
    }

    /// The bits, as alsa-lib takes them.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Whether every flag of `other` is in this set.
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

/// `-ENOENT`: no client or port after this one, the end of a query.
const ENOENT: i32 = -2;

/// One client the sequencer lists (`snd_seq_query_next_client`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ClientInfo {
    /// The client's number.
    pub id: ClientId,
    /// The client's name (`snd_seq_client_info_get_name`).
    pub name: String,
}

/// One port the sequencer lists (`snd_seq_query_next_port`).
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
}

/// A C string alsa-lib owns, copied: its text, lossily, and empty for NULL.
fn owned(ptr: *const c_char) -> String {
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

/// A `snd_seq_port_info_t`.
#[derive(Debug)]
pub(crate) struct PortInfoRecord(NonNull<sys::snd_seq_port_info_t>);

impl PortInfoRecord {
    pub(crate) fn new() -> Result<Self, Error> {
        let mut ptr: *mut sys::snd_seq_port_info_t = std::ptr::null_mut();
        // SAFETY: `ptr` is a valid out-pointer.
        let rc = unsafe { sys::snd_seq_port_info_malloc(&mut ptr) };
        check(rc, Operation::PortInfoMalloc)?;
        NonNull::new(ptr)
            .map(Self)
            .ok_or(crate::Error::NullPointer {
                operation: Operation::PortInfoMalloc,
            })
    }

    pub(crate) fn as_ptr(&self) -> *mut sys::snd_seq_port_info_t {
        self.0.as_ptr()
    }
}

impl Drop for PortInfoRecord {
    fn drop(&mut self) {
        // SAFETY: allocated by `new` and freed here, once.
        unsafe { sys::snd_seq_port_info_free(self.0.as_ptr()) };
    }
}

/// A `snd_seq_client_info_t`.
#[derive(Debug)]
pub(crate) struct ClientInfoRecord(NonNull<sys::snd_seq_client_info_t>);

impl ClientInfoRecord {
    pub(crate) fn new() -> Result<Self, Error> {
        let mut ptr: *mut sys::snd_seq_client_info_t = std::ptr::null_mut();
        // SAFETY: `ptr` is a valid out-pointer.
        let rc = unsafe { sys::snd_seq_client_info_malloc(&mut ptr) };
        check(rc, Operation::ClientInfoMalloc)?;
        NonNull::new(ptr)
            .map(Self)
            .ok_or(crate::Error::NullPointer {
                operation: Operation::ClientInfoMalloc,
            })
    }

    pub(crate) fn as_ptr(&self) -> *mut sys::snd_seq_client_info_t {
        self.0.as_ptr()
    }
}

impl Drop for ClientInfoRecord {
    fn drop(&mut self) {
        // SAFETY: allocated by `new` and freed here, once.
        unsafe { sys::snd_seq_client_info_free(self.0.as_ptr()) };
    }
}

/// The clients the sequencer lists, from [`Client::clients`]: each one is a
/// `snd_seq_query_next_client`. An item is an error when a query failed
/// (the iterator then ends) or answered a number that is no client.
#[derive(Debug)]
#[must_use = "iterators are lazy and do nothing unless consumed"]
pub struct Clients<'a> {
    client: &'a Client,
    record: ClientInfoRecord,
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
        let rc = unsafe { sys::snd_seq_query_next_client(self.client.raw(), self.record.as_ptr()) };
        if rc == ENOENT {
            self.ended = true;
            return None;
        }
        if let Err(error) = check(rc, Operation::QueryNextClient) {
            self.ended = true;
            return Some(Err(error));
        }
        // SAFETY: `record` is a live record the query just filled; the name is
        // copied before the record changes.
        let (id, name) = unsafe {
            (
                sys::snd_seq_client_info_get_client(self.record.as_ptr()),
                owned(sys::snd_seq_client_info_get_name(self.record.as_ptr())),
            )
        };
        Some(
            ClientId::from_int(id)
                .map(|id| ClientInfo { id, name })
                .ok_or(Error::Number { what: "client", id }),
        )
    }
}

impl std::iter::FusedIterator for Clients<'_> {}

/// The ports of one client the sequencer lists, from [`Client::ports`]: each one is a
/// `snd_seq_query_next_port`. An item is an error when a query failed (the iterator then
/// ends) or answered a port past the sequencer's tables.
#[derive(Debug)]
#[must_use = "iterators are lazy and do nothing unless consumed"]
pub struct Ports<'a> {
    client: &'a Client,
    record: PortInfoRecord,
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
        let rc = unsafe { sys::snd_seq_query_next_port(self.client.raw(), self.record.as_ptr()) };
        if rc == ENOENT {
            self.ended = true;
            return None;
        }
        if let Err(error) = check(rc, Operation::QueryNextPort) {
            self.ended = true;
            return Some(Err(error));
        }
        // SAFETY: `record` is a live record the query just filled; the name is
        // copied before the record changes.
        let (port, name, caps, port_type) = unsafe {
            (
                sys::snd_seq_port_info_get_port(self.record.as_ptr()),
                owned(sys::snd_seq_port_info_get_name(self.record.as_ptr())),
                sys::snd_seq_port_info_get_capability(self.record.as_ptr()),
                sys::snd_seq_port_info_get_type(self.record.as_ptr()),
            )
        };
        Some(
            Address::from_ints(self.number, port)
                .map(|address| PortInfo {
                    address,
                    name,
                    caps: PortCaps::from_bits(caps),
                    port_type: PortType::from_bits(port_type),
                })
                .ok_or(Error::NotAddress {
                    client: self.number,
                    port,
                }),
        )
    }
}

impl std::iter::FusedIterator for Ports<'_> {}

impl Client {
    /// The sequencer's clients in order (`snd_seq_query_next_client`), this one and the
    /// system client among them.
    ///
    /// # Errors
    ///
    /// [`Error::NullPointer`] or the code of the allocation that failed; each query's
    /// failure is an item.
    pub fn clients(&self) -> Result<Clients<'_>, Error> {
        let record = ClientInfoRecord::new()?;
        // SAFETY: `record` is a live record; the query walks from the client set
        // here, and -1 starts at the first.
        unsafe { sys::snd_seq_client_info_set_client(record.as_ptr(), -1) };
        Ok(Clients {
            client: self,
            record,
            ended: false,
        })
    }

    /// The ports of `client` in order (`snd_seq_query_next_port`). For a client that does
    /// not exist (or exits during the walk) the query answers `-ENXIO`, which is the one
    /// item.
    ///
    /// # Errors
    ///
    /// [`Error::NullPointer`] or the code of the allocation that failed; each query's
    /// failure is an item.
    pub fn ports(&self, client: ClientId) -> Result<Ports<'_>, Error> {
        let record = PortInfoRecord::new()?;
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

    /// Creates a port on this client with `caps` and `port_type`, and returns its number.
    ///
    /// # Errors
    ///
    /// `snd_seq_create_simple_port`'s code, or [`Error::Number`] for a number
    /// that is no port.
    pub fn open_port(
        &self,
        name: &str,
        caps: PortCaps,
        port_type: PortType,
    ) -> Result<PortId, Error> {
        let cname = c_name(name)?;
        // SAFETY: `self.raw()` is open; `cname` outlives the call.
        let rc = unsafe {
            sys::snd_seq_create_simple_port(
                self.raw(),
                cname.as_ptr(),
                caps.bits(),
                port_type.bits(),
            )
        };
        let id = check(rc, Operation::CreateSimplePort)?;
        PortId::from_int(id).ok_or(Error::Number { what: "port", id })
    }

    /// Deletes one of this client's ports, with the subscriptions it has
    /// (`snd_seq_delete_simple_port`); the sequencer announces the port's exit.
    ///
    /// # Errors
    ///
    /// `snd_seq_delete_simple_port`'s code: this client has no such port.
    pub fn delete_simple_port(&self, port: PortId) -> Result<(), Error> {
        // SAFETY: `self.raw()` is open; the port is a plain integer the sequencer
        // validates.
        let rc = unsafe { sys::snd_seq_delete_simple_port(self.raw(), i32::from(port.get())) };
        check(rc, Operation::DeleteSimplePort).map(drop)
    }

    /// Subscribes `port` to what the port at `source` sends. `source` is
    /// [`Address::ANNOUNCE`] for the system announce port, which sends an event
    /// whenever a client or port starts, exits or changes.
    ///
    /// # Errors
    ///
    /// `snd_seq_connect_from`'s code: the address is not one that exists.
    pub fn connect_from(&self, port: PortId, source: Address) -> Result<(), Error> {
        // SAFETY: `self.raw()` is open; the arguments are plain integers the
        // sequencer validates.
        let rc = unsafe {
            sys::snd_seq_connect_from(
                self.raw(),
                i32::from(port.get()),
                i32::from(source.client().get()),
                i32::from(source.port().get()),
            )
        };
        check(rc, Operation::ConnectFrom).map(drop)
    }

    /// Subscribes the port at `dest` to what `port` sends.
    ///
    /// # Errors
    ///
    /// `snd_seq_connect_to`'s code: the address is not one that exists.
    pub fn connect_to(&self, port: PortId, dest: Address) -> Result<(), Error> {
        // SAFETY: `self.raw()` is open; the arguments are plain integers the
        // sequencer validates.
        let rc = unsafe {
            sys::snd_seq_connect_to(
                self.raw(),
                i32::from(port.get()),
                i32::from(dest.client().get()),
                i32::from(dest.port().get()),
            )
        };
        check(rc, Operation::ConnectTo).map(drop)
    }

    /// Removes the subscription of `port` to what the port at `source` sends
    /// ([`connect_from`](Self::connect_from)'s counterpart).
    ///
    /// # Errors
    ///
    /// `snd_seq_disconnect_from`'s code: there is no such subscription.
    pub fn disconnect_from(&self, port: PortId, source: Address) -> Result<(), Error> {
        // SAFETY: `self.raw()` is open; the arguments are plain integers the
        // sequencer validates.
        let rc = unsafe {
            sys::snd_seq_disconnect_from(
                self.raw(),
                i32::from(port.get()),
                i32::from(source.client().get()),
                i32::from(source.port().get()),
            )
        };
        check(rc, Operation::DisconnectFrom).map(drop)
    }

    /// Removes the subscription of the port at `dest` to what `port` sends
    /// ([`connect_to`](Self::connect_to)'s counterpart).
    ///
    /// # Errors
    ///
    /// `snd_seq_disconnect_to`'s code: there is no such subscription.
    pub fn disconnect_to(&self, port: PortId, dest: Address) -> Result<(), Error> {
        // SAFETY: `self.raw()` is open; the arguments are plain integers the
        // sequencer validates.
        let rc = unsafe {
            sys::snd_seq_disconnect_to(
                self.raw(),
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
        let info = PortInfoRecord::new()?;
        // SAFETY: `self.raw()` is open and `info` is a live record.
        let rc =
            unsafe { sys::snd_seq_get_port_info(self.raw(), i32::from(port.get()), info.as_ptr()) };
        check(rc, Operation::GetPortInfo)?;
        edit(info.as_ptr());
        // SAFETY: `self.raw()` is open and `info` is a live record.
        let rc =
            unsafe { sys::snd_seq_set_port_info(self.raw(), i32::from(port.get()), info.as_ptr()) };
        check(rc, Operation::SetPortInfo).map(drop)
    }

    /// Sets the capability bits of one of this client's ports
    /// (`snd_seq_port_info_set_capability`); the sequencer announces the change.
    ///
    /// # Errors
    ///
    /// The code of the call that failed.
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

    /// A client below 192 is a client; 192 and up is the broadcast range and is
    /// refused, as `TryFrom` and `From` agree.
    #[test]
    fn a_client_past_the_table_is_refused() {
        assert_eq!(ClientId::new(191).map(ClientId::get), Some(191));
        assert_eq!(ClientId::new(0).map(ClientId::get), Some(0));
        assert_eq!(ClientId::new(192), None);
        assert_eq!(ClientId::new(255), None);
        assert_eq!(ClientId::try_from(192), Err(192));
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
        assert_eq!(PortId::try_from(254), Err(254));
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
            assert_eq!(Address::try_from(raw), Err(raw), "{raw:#x}");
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
}
