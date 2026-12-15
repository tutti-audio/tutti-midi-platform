//! A client's ports and their identity: what the sequencer calls things (an address, a
//! port's capabilities and its type), creating and subscribing a port, and walking the
//! sequencer's clients and ports.

use std::ffi::CStr;
use std::ops::BitOr;
use std::os::raw::c_char;
use std::ptr::NonNull;
use std::sync::Arc;

use crate::client::{Client, c_name};
use crate::endpoint_info::EndpointInfo;
use crate::error::{Error, Operation, check};
use crate::sys;

/// The sequencer's client table holds 192 clients (the kernel's SNDRV_SEQ_MAX_CLIENTS):
/// the numbers `0..=191`. Above them are the broadcast addresses.
const CLIENTS: u8 = 192;
/// A client holds 254 ports (the kernel's SNDRV_SEQ_MAX_PORTS): the numbers `0..=253`.
/// 254 and 255 name "the subscribers" and "everyone".
const PORTS: u8 = 254;

// `ClientId`, `PortId` and `Address` are written by hand, not with `tutti_units::Ranged`:
// this crate is layer 0 and cannot name `tutti-units`, and `Address` is a pair.

/// A client's number in the sequencer: `0..=191`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ClientId(u8);

impl ClientId {
    /// The client `raw`; `None` past the sequencer's client table.
    #[must_use]
    pub const fn new(raw: u8) -> Option<Self> {
        if raw < CLIENTS { Some(Self(raw)) } else { None }
    }

    /// [`new`](Self::new) for a literal.
    ///
    /// # Panics
    ///
    /// When `new` refuses `raw`.
    #[must_use]
    pub const fn of(raw: u8) -> Self {
        match Self::new(raw) {
            Some(id) => id,
            None => panic!("not a sequencer client"),
        }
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

    /// [`new`](Self::new) for a literal.
    ///
    /// # Panics
    ///
    /// When `new` refuses `raw`.
    #[must_use]
    pub const fn of(raw: u8) -> Self {
        match Self::new(raw) {
            Some(id) => id,
            None => panic!("not a sequencer port"),
        }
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
    pub const ANNOUNCE: Self = Self::of(0, 1);

    /// The port `port` of client `client`.
    #[must_use]
    pub const fn new(client: ClientId, port: PortId) -> Self {
        Self { client, port }
    }

    /// [`new`](Self::new) for literal numbers.
    ///
    /// # Panics
    ///
    /// When either number is past the sequencer's tables.
    #[must_use]
    pub const fn of(client: u8, port: u8) -> Self {
        Self::new(ClientId::of(client), PortId::of(port))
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

/// What a port allows (`SND_SEQ_PORT_CAP_*`), a set of flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
    const fn contains(self, other: Self) -> bool {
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

impl BitOr for PortCaps {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// What a port is (`SND_SEQ_PORT_TYPE_*`), a set of flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

    /// The bits, as alsa-lib takes them.
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }
}

impl BitOr for PortType {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// `-ENOENT`: no client or port after this one, the end of a query.
const ENOENT: i32 = -2;

/// One port of another client.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PortEntry {
    /// The port's address.
    pub address: Address,
    /// The owning client's name, or `Client <id>` when it reports none.
    pub client_name: String,
    /// The port's name, or `Port <n>` when it reports none.
    pub name: String,
    /// What the port allows.
    pub caps: PortCaps,
    /// The client's UMP Endpoint, when the sequencer has one: a genuine UMP
    /// endpoint rather than a legacy client reached through the kernel's
    /// converter. The same record, shared, for every port of a client.
    pub endpoint: Option<Arc<EndpointInfo>>,
}

/// What [`Client::list_ports`] found.
#[derive(Debug)]
pub struct Ports {
    /// The ports found, in the sequencer's order.
    pub ports: Vec<PortEntry>,
    /// The first error that stopped the listing early, when one did: a query
    /// that failed with anything but `-ENOENT`, the end of a list (a client that
    /// exits during the listing answers `-ENXIO`), or an Endpoint query or an
    /// allocation that failed. `ports` is then missing some ports.
    pub error: Option<Error>,
}

/// A C string alsa-lib owns, copied. `None` for NULL: "the library reported no
/// name" and "the name is empty" are different, and the caller substitutes its
/// own label for the former.
fn owned(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: non-NULL, and alsa-lib's info getters return NUL-terminated
    // strings valid until the owning info record is freed or changed; copied
    // at once, so nothing borrows past that point.
    Some(
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned(),
    )
}

/// A `snd_seq_port_info_t`.
pub(crate) struct PortInfo(NonNull<sys::snd_seq_port_info_t>);

impl PortInfo {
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

impl Drop for PortInfo {
    fn drop(&mut self) {
        // SAFETY: allocated by `new` and freed here, once.
        unsafe { sys::snd_seq_port_info_free(self.0.as_ptr()) };
    }
}

/// A `snd_seq_client_info_t`.
pub(crate) struct ClientInfo(NonNull<sys::snd_seq_client_info_t>);

impl ClientInfo {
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

impl Drop for ClientInfo {
    fn drop(&mut self) {
        // SAFETY: allocated by `new` and freed here, once.
        unsafe { sys::snd_seq_client_info_free(self.0.as_ptr()) };
    }
}

impl Client {
    /// Every port of every client but this one and the kernel's own (Timer,
    /// Announce), which are not devices.
    ///
    /// Offering this client's own port back as a device invites a feedback
    /// loop, and it is never what a caller meant.
    #[must_use]
    pub fn list_ports(&self) -> Ports {
        let mut out = Ports {
            ports: Vec::new(),
            error: None,
        };
        let (cinfo, pinfo) = match (ClientInfo::new(), PortInfo::new()) {
            (Ok(cinfo), Ok(pinfo)) => (cinfo, pinfo),
            (Err(error), _) | (_, Err(error)) => {
                out.error = Some(error);
                return out;
            }
        };
        let seq = self.raw();

        // SAFETY: `cinfo` is a live record; `query_next_client` walks from the
        // id set here, and -1 starts at the first.
        unsafe { sys::snd_seq_client_info_set_client(cinfo.as_ptr(), -1) };
        loop {
            // SAFETY: `seq` is open and `cinfo` is a live record.
            let rc = unsafe { sys::snd_seq_query_next_client(seq, cinfo.as_ptr()) };
            if rc < 0 {
                out.end_of(rc, Operation::QueryNextClient);
                break;
            }
            // SAFETY: `cinfo` is a live record the query just filled.
            let client = unsafe { sys::snd_seq_client_info_get_client(cinfo.as_ptr()) };
            if client == i32::from(self.id.get()) || client == sys::SND_SEQ_CLIENT_SYSTEM {
                continue;
            }
            // SAFETY: as above; the name is copied before the record changes.
            let client_name = owned(unsafe { sys::snd_seq_client_info_get_name(cinfo.as_ptr()) })
                .unwrap_or_else(|| format!("Client {client}"));

            // SAFETY: `pinfo` is a live record.
            unsafe {
                sys::snd_seq_port_info_set_client(pinfo.as_ptr(), client);
                sys::snd_seq_port_info_set_port(pinfo.as_ptr(), -1);
            }
            let mut ump: Option<Option<Arc<EndpointInfo>>> = None;
            loop {
                // SAFETY: `seq` is open and `pinfo` is a live record.
                let rc = unsafe { sys::snd_seq_query_next_port(seq, pinfo.as_ptr()) };
                if rc < 0 {
                    out.end_of(rc, Operation::QueryNextPort);
                    break;
                }
                // SAFETY: `pinfo` is a live record the query just filled.
                let (port, caps) = unsafe {
                    (
                        sys::snd_seq_port_info_get_port(pinfo.as_ptr()),
                        sys::snd_seq_port_info_get_capability(pinfo.as_ptr()),
                    )
                };
                let Some(address) = Address::from_ints(client, port) else {
                    // A port the sequencer lists with a number past its tables
                    // is not offered, and the listing records the error.
                    out.error.get_or_insert(Error::NotAddress { client, port });
                    continue;
                };
                // SAFETY: as above; the name is copied before the record changes.
                let name = owned(unsafe { sys::snd_seq_port_info_get_name(pinfo.as_ptr()) })
                    .unwrap_or_else(|| format!("Port {port}"));
                if ump.is_none() {
                    match self.endpoint_info(address.client()) {
                        Ok(endpoint) => ump = Some(endpoint.map(Arc::new)),
                        // Not knowing a port's Endpoint is not a legacy port: the
                        // client's ports are left out and the look is short.
                        Err(error) => {
                            out.error.get_or_insert(error);
                            break;
                        }
                    }
                }
                out.ports.push(PortEntry {
                    address,
                    client_name: client_name.clone(),
                    name,
                    caps: PortCaps::from_bits(caps),
                    endpoint: ump.clone().flatten(),
                });
            }
        }
        out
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

    /// Subscribes `port` to what the port at `source` sends.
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

    /// Reads one of this client's ports into a record, lets `edit` change it,
    /// and writes it back; the sequencer announces the change.
    pub(crate) fn edit_port(
        &self,
        port: PortId,
        edit: impl FnOnce(*mut sys::snd_seq_port_info_t),
    ) -> Result<(), Error> {
        let info = PortInfo::new()?;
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

impl Ports {
    /// Records why a query ended: `-ENOENT` is the end of the list and nothing
    /// is wrong; any other code leaves the walk short.
    fn end_of(&mut self, rc: i32, operation: Operation) {
        if rc != ENOENT
            && let Err(error) = check(rc, operation)
        {
            self.error.get_or_insert(error);
        }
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
        assert_eq!(u8::from(ClientId::of(130)), 130);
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
        assert_eq!(u8::from(PortId::of(9)), 9);
        assert_eq!(PortId::from_int(-1), None);
    }

    /// The integers alsa-lib gives are an address when both are in range, and
    /// nothing otherwise, a negative included.
    #[test]
    fn alsa_integers_are_an_address_only_in_range() {
        assert_eq!(Address::from_ints(130, 9), Some(Address::of(130, 9)));
        assert_eq!(Address::from_ints(-1, 0), None);
        assert_eq!(Address::from_ints(0, 256), None);
        assert_eq!(Address::from_ints(192, 0), None);
        assert_eq!(Address::from_ints(0, 254), None);
    }

    /// Packing puts the client above the port, and every address unpacks to what
    /// went in, at the ends of both ranges.
    #[test]
    fn a_packed_address_unpacks_to_itself() {
        assert_eq!(u64::from(Address::of(5, 3)), (5 << 32) | 3);
        for client in [0, 1, 128, 191] {
            for port in [0, 1, 253] {
                let address = Address::of(client, port);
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
}
