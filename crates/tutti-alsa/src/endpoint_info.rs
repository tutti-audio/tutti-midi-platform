//! What the sequencer says about a client's UMP Endpoint and its Function
//! Blocks (the kernel's Group Terminal Blocks).
//!
//! For a USB MIDI 2.0 device the kernel runs the UMP discovery itself when the
//! device is plugged in and keeps the answer: the Endpoint's protocol now, and
//! the protocols it offers, are the kernel's record of it, and the blocks are
//! the ones the device declared (or its Group Terminal Blocks). A user-space
//! client may publish the same records for itself.

use std::ffi::CStr;
#[cfg(alsa_ump_create)]
use std::ffi::CString;
use std::os::raw::c_char;
use tutti_midi1::device_inquiry::{IdentityReply, SoftwareRevisionLevel};
use tutti_midi1::sysex::ManufacturerId;
#[cfg(alsa_ump_create)]
use tutti_midi1::{U7, U14};
use tutti_ump::Group;
use tutti_ump::discovery::Protocols;
use tutti_ump::function_block::{
    GroupsSpanned, Info, Midi1Bandwidth, MidiCiVersion, Number, UserInterfaceHint,
};
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::{self, ProductInstanceId, Protocol, UmpVersion};
use tutti_ump::sysex8::MaxStreams;

#[cfg(alsa_ump_create)]
use crate::client::c_name;
use crate::client::{Client, ClientId};
use crate::error::{Error, Operation, check};
use crate::record::Record;
use crate::sys;

/// Function Blocks a UMP Endpoint has: numbered 0 to 31.
const MAX_BLOCKS: u32 = 32;

/// `SND_UMP_EP_INFO_STATIC_BLOCKS`: the Endpoint's blocks never change.
const EP_STATIC_BLOCKS: u32 = 0x01;
/// Where the MIDI protocol bits (`SND_UMP_EP_INFO_PROTO_MIDI_MASK`) start.
const PROTO_MIDI_SHIFT: u32 = 8;
/// `SND_UMP_EP_INFO_PROTO_MIDI1`: set in `protocol` (the one in use) or
/// `protocol_caps` (those offered).
const PROTO_MIDI1: u32 = 0x0100;
/// `SND_UMP_EP_INFO_PROTO_MIDI2`.
const PROTO_MIDI2: u32 = 0x0200;
/// `SND_UMP_EP_INFO_PROTO_JRTS_TX`: the Endpoint sends JR Timestamps.
const PROTO_JRTS_TX: u32 = 0x0001;
/// `SND_UMP_EP_INFO_PROTO_JRTS_RX`: the Endpoint receives JR Timestamps.
const PROTO_JRTS_RX: u32 = 0x0002;

/// `SND_UMP_BLOCK_IS_MIDI1`: the block is a MIDI 1.0 port.
const BLOCK_IS_MIDI1: u32 = 1;
/// `SND_UMP_BLOCK_IS_LOWSPEED`: the block's port is limited to 31.25 kbps.
const BLOCK_IS_LOWSPEED: u32 = 2;

/// Block `id` as the number alsa-lib takes.
pub(crate) fn block_number(id: u32) -> Result<i32, Error> {
    if id >= MAX_BLOCKS {
        return Err(Error::BlockId { id });
    }
    i32::try_from(id).map_err(|_| Error::BlockId { id })
}

#[cfg(alsa_ump_create)]
/// A name as a C string; none is the empty name.
pub(crate) fn c_name_of(name: Option<&str>) -> Result<CString, Error> {
    name.map_or_else(|| Ok(CString::default()), c_name)
}

/// Whether a failed record query means the sequencer has none: `ENODEV` for a
/// user client that never published a UMP Endpoint or block, `EBADFD` for a
/// kernel client (the System, Midi Through or a hardware port). Any other code,
/// `ENOENT` for a client that has exited among them, is a failure.
fn is_absent(rc: i32) -> bool {
    matches!(rc.checked_neg(), Some(libc::ENODEV | libc::EBADFD))
}

/// What the sequencer records of one UMP Endpoint, as an Endpoint Info Notification (M2-104
/// §7.1.2) says it, with its Device Identity and Product Instance Id (§7.1.3, §7.1.5) and the
/// [`FunctionBlockInfo`] of each of its blocks.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EndpointInfo {
    /// The protocol in use now. A record that names neither MIDI protocol, or
    /// both, is reserved, with the raw protocol bits as read.
    pub protocol: MaybeReserved<Protocol>,
    /// What the Endpoint offers, as its Endpoint Info Notification: the UMP
    /// version, whether its blocks are static, how many it has, and the
    /// protocols and JR Timestamp directions it supports. Publishing writes the
    /// version, the static flag and the protocols and JR directions; the count is
    /// that of [`blocks`](Self::blocks).
    pub info: stream::EndpointInfo,
    /// The Endpoint's name, when it has one.
    pub name: Option<String>,
    /// Its Device Identity (M2-104 §7.1.3), when the record holds one: a record
    /// whose manufacturer bytes are no id (the kernel's zero before a device
    /// answers) has none.
    pub device: Option<IdentityReply>,
    /// Its Product Instance Id (§7.1.5), when the record holds a valid one. The
    /// record's field is 128 bytes and the Id at most 42, so every Id fits. An
    /// empty field is the record's "no Id", so an empty Id reads as `None`.
    pub instance: Option<ProductInstanceId>,
    /// Its blocks, by number, as many as the sequencer answered for.
    pub blocks: Vec<FunctionBlockInfo>,
}

/// What the sequencer records of one Function Block (Group Terminal Block), as a Function
/// Block Info Notification (M2-104 §7.1.8) says it, and its name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FunctionBlockInfo {
    /// What the record says of the block, as a Function Block Info
    /// Notification carries it. A value the record has that the spec does not
    /// define is the field's reserved raw, as read, except where the kernel has
    /// already changed it when it filled the record from a device's Function Block
    /// Info Notification (Linux `sound/core/ump.c`, `fill_fb_info`): a MIDI 1.0
    /// field of 2 or more is stored as MIDI 1.0 at the restricted bandwidth
    /// (`midi1` is never a reserved value there), and a MIDI 1.0 block's Group
    /// span is forced to 1.
    pub info: Info,
    /// Its name, when it has one, as long as the sequencer holds it.
    pub name: Option<String>,
}

/// The numbers of a `snd_ump_endpoint_info_t`'s Device Identity, as alsa-lib gets
/// and sets them. The record is the kernel's own, filled from a device's Device
/// Identity Notification with the wire's bytes in these positions (Linux
/// `sound/core/ump.c`, `ump_handle_device_info_msg`), so a number
/// here is the Notification's bytes (M2-104 §7.1.3) in the wire's order: the
/// manufacturer's three System Exclusive id bytes first byte most significant,
/// and a 16-bit family or model with the Notification's second byte (the most
/// significant) in the high byte. The one mapping is [`Self::device`] and, where a
/// record is published (`cfg(alsa_ump_create)`), its inverse `from_device`; the types stop
/// here, at the C record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct IdentityNumbers {
    pub(crate) manufacturer: u32,
    pub(crate) family: u16,
    pub(crate) model: u16,
    pub(crate) revision: [u8; 4],
}

impl IdentityNumbers {
    #[cfg(alsa_ump_create)]
    /// The record's numbers for `device`.
    pub(crate) fn from_device(device: &IdentityReply) -> Self {
        let [a, b, c] = device.manufacturer.to_bytes().map(U7::get);
        let pair = |value: U14| u16::from(value.msb().get()) << 8 | u16::from(value.lsb().get());
        Self {
            manufacturer: u32::from(a) << 16 | u32::from(b) << 8 | u32::from(c),
            family: pair(device.family_code),
            model: pair(device.family_member_code),
            revision: device.software_revision_level.get().map(U7::get),
        }
    }

    /// The Device Identity the numbers are, or `None` when the record holds what
    /// the spec cannot: manufacturer bytes that are no id, a non-zero top byte
    /// of the manufacturer word, or any byte past 7 bits.
    fn device(self) -> Option<IdentityReply> {
        let [0, a, b, c] = self.manufacturer.to_be_bytes() else {
            return None;
        };
        let [family_msb, family_lsb] = self.family.to_be_bytes();
        let [model_msb, model_lsb] = self.model.to_be_bytes();
        Some(IdentityReply {
            manufacturer: ManufacturerId::new([a, b, c])?,
            family_code: U14::from_msb_lsb(U7::new(family_msb)?, U7::new(family_lsb)?),
            family_member_code: U14::from_msb_lsb(U7::new(model_msb)?, U7::new(model_lsb)?),
            software_revision_level: SoftwareRevisionLevel::from([
                U7::new(self.revision[0])?,
                U7::new(self.revision[1])?,
                U7::new(self.revision[2])?,
                U7::new(self.revision[3])?,
            ]),
        })
    }
}

/// A number alsa-lib reports as the byte the spec's field `what` holds.
///
/// # Errors
///
/// [`Error::OsValue`] for a number past a byte: the sequencer's fault, which no field of
/// the spec holds.
fn byte(what: &'static str, value: u32) -> Result<u8, Error> {
    u8::try_from(value).map_err(|_| Error::OsValue { what, value })
}

/// A field where `0` is none and any other byte is the field's value or its reserved raw.
fn none_or_value<T: Copy + TryFrom<u8>>(raw: u8) -> Option<MaybeReserved<T>> {
    (raw != 0).then(|| MaybeReserved::from_raw(raw))
}

/// The numbers of a `snd_ump_block_info_t`, as alsa-lib gets and sets them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BlockFields {
    pub(crate) id: u32,
    pub(crate) active: bool,
    pub(crate) flags: u32,
    pub(crate) direction: u32,
    pub(crate) first_group: u32,
    pub(crate) num_groups: u32,
    pub(crate) midi_ci_version: u32,
    pub(crate) sysex8_streams: u32,
    pub(crate) ui_hint: u32,
}

#[cfg(alsa_ump_create)]
/// A field's number, or [`Error::Reserved`] naming `what` for a reserved raw: the
/// record holds only the numbers the spec defines.
fn defined<T: Copy>(
    field: MaybeReserved<T>,
    what: &'static str,
    get: fn(T) -> u8,
) -> Result<u32, Error> {
    match field {
        MaybeReserved::Value(value) => Ok(u32::from(get(value))),
        MaybeReserved::Reserved(_) => Err(Error::Reserved { what }),
    }
}

impl BlockFields {
    /// The record's numbers as a Function Block Info, read as the decoder
    /// reads the wire.
    ///
    /// # Errors
    ///
    /// [`Error::OsValue`] for a number past a byte, and for a UI hint the spec's two-bit
    /// field does not hold.
    fn info(self) -> Result<Info, Error> {
        let midi1 = match (
            self.flags & BLOCK_IS_MIDI1 != 0,
            self.flags & BLOCK_IS_LOWSPEED != 0,
        ) {
            (false, _) => None,
            (true, false) => Some(MaybeReserved::Value(Midi1Bandwidth::Unrestricted)),
            (true, true) => Some(MaybeReserved::Value(Midi1Bandwidth::Restricted)),
        };
        // The kernel's hint is the two bits the wire carries (`SND_UMP_BLOCK_UI_HINT_*`): a
        // larger number is the kernel's fault.
        let ui_hint = byte("UI hint", self.ui_hint)?;
        let user_interface_hint =
            UserInterfaceHint::try_from(ui_hint).map_err(|_| Error::OsValue {
                what: "UI hint",
                value: self.ui_hint,
            })?;
        Ok(Info {
            active: self.active,
            number: MaybeReserved::from_raw(byte("Function Block number", self.id)?),
            direction: MaybeReserved::from_raw(byte("direction", self.direction)?),
            user_interface_hint,
            midi1,
            first_group: MaybeReserved::from_raw(byte("first Group", self.first_group)?),
            groups_spanned: MaybeReserved::from_raw(byte("Group span", self.num_groups)?),
            // The record's number as the kernel holds it, read as the wire does: `0` is
            // none and a byte above 0x1F is reserved.
            midi_ci_version: none_or_value(byte("MIDI-CI version", self.midi_ci_version)?),
            max_sysex8_streams: MaxStreams::new(byte("SysEx 8 streams", self.sysex8_streams)?),
        })
    }

    #[cfg(alsa_ump_create)]
    /// The numbers that record `info`.
    ///
    /// # Errors
    ///
    /// [`Error::Reserved`] for a reserved field (the block number, direction,
    /// first Group, Group span, MIDI-CI version or MIDI 1.0 port), which the record cannot hold.
    pub(crate) fn from_info(info: &Info) -> Result<Self, Error> {
        let flags = match info.midi1 {
            None => 0,
            Some(MaybeReserved::Value(Midi1Bandwidth::Unrestricted)) => BLOCK_IS_MIDI1,
            Some(MaybeReserved::Value(Midi1Bandwidth::Restricted)) => {
                BLOCK_IS_MIDI1 | BLOCK_IS_LOWSPEED
            }
            Some(MaybeReserved::Reserved(_)) => {
                return Err(Error::Reserved {
                    what: "MIDI 1.0 port",
                });
            }
        };
        Ok(Self {
            id: defined(info.number, "block number", Number::get)?,
            active: info.active,
            flags,
            direction: defined(info.direction, "direction", u8::from)?,
            first_group: defined(info.first_group, "first Group", Group::get)?,
            num_groups: defined(info.groups_spanned, "Group span", GroupsSpanned::get)?,
            midi_ci_version: match info.midi_ci_version {
                None => 0,
                Some(version) => defined(version, "MIDI-CI version", MidiCiVersion::get)?,
            },
            sysex8_streams: u32::from(info.max_sysex8_streams.get()),
            ui_hint: u32::from(u8::from(info.user_interface_hint)),
        })
    }
}

/// The protocol in use as the record's bits name it: the two protocol bits, which fit a byte.
fn protocol_of(bits: u32) -> MaybeReserved<Protocol> {
    let raw = u8::try_from((bits & (PROTO_MIDI1 | PROTO_MIDI2)) >> PROTO_MIDI_SHIFT)
        .expect("two bits fit a byte");
    MaybeReserved::from_raw(raw)
}

#[cfg(alsa_ump_create)]
/// The bits that record `protocol` in use.
///
/// # Errors
///
/// [`Error::Reserved`] for a reserved protocol.
pub(crate) fn protocol_bits(protocol: MaybeReserved<Protocol>) -> Result<u32, Error> {
    match protocol {
        MaybeReserved::Value(Protocol::Midi1) => Ok(PROTO_MIDI1),
        MaybeReserved::Value(Protocol::Midi2) => Ok(PROTO_MIDI2),
        MaybeReserved::Reserved(_) => Err(Error::Reserved { what: "protocol" }),
    }
}

/// The Endpoint Info Notification a record's numbers are. A count past the 32 blocks an
/// Endpoint has is the field's reserved raw (M2-104 §7.1.2), as the sequencer gave it.
///
/// # Errors
///
/// [`Error::OsValue`] for a version or a count past a byte.
fn endpoint_info_of(
    version: u32,
    flags: u32,
    num_blocks: u32,
    caps: u32,
) -> Result<stream::EndpointInfo, Error> {
    Ok(stream::EndpointInfo {
        version: UmpVersion {
            major: byte("UMP major version", version >> 8)?,
            minor: byte("UMP minor version", version & 0xFF)?,
        },
        static_function_blocks: flags & EP_STATIC_BLOCKS != 0,
        number_of_function_blocks: MaybeReserved::from_raw(byte(
            "number of Function Blocks",
            num_blocks,
        )?),
        protocols: Protocols::from_bits(caps & PROTO_MIDI1 != 0, caps & PROTO_MIDI2 != 0),
        rx_jr: caps & PROTO_JRTS_RX != 0,
        tx_jr: caps & PROTO_JRTS_TX != 0,
    })
}

#[cfg(alsa_ump_create)]
/// The record's version word: the major version over the minor.
pub(crate) fn version_word(version: UmpVersion) -> u32 {
    u32::from(version.major) << 8 | u32::from(version.minor)
}

#[cfg(alsa_ump_create)]
/// The record's flags: whether the Endpoint's blocks are static.
pub(crate) fn endpoint_flags(info: &stream::EndpointInfo) -> u32 {
    if info.static_function_blocks {
        EP_STATIC_BLOCKS
    } else {
        0
    }
}

#[cfg(alsa_ump_create)]
/// The protocols and JR Timestamp directions an Endpoint Info Notification
/// offers, as the record's bits.
pub(crate) fn protocol_caps_bits(info: &stream::EndpointInfo) -> u32 {
    let protocols = |protocol| info.protocols.is_some_and(|set| set.contains(protocol));
    [
        (protocols(Protocol::Midi1), PROTO_MIDI1),
        (protocols(Protocol::Midi2), PROTO_MIDI2),
        (info.rx_jr, PROTO_JRTS_RX),
        (info.tx_jr, PROTO_JRTS_TX),
    ]
    .into_iter()
    .filter(|&(set, _)| set)
    .fold(0, |bits, (_, bit)| bits | bit)
}

/// The size of a record's `product_id` field (`unsigned char product_id[128]`
/// in `struct snd_ump_endpoint_info`, `sound/asound.h`).
const PRODUCT_ID_BYTES: usize = 128;

/// The text of a `product_id` field: up to its first NUL, `None` when empty,
/// when there is no NUL within the field, or when it is not UTF-8. Another
/// process sets the field through the raw ioctl and the kernel NUL-terminates
/// only the endpoint and block names, so the read never goes past the array.
fn product_id_text(field: &[u8; PRODUCT_ID_BYTES]) -> Option<String> {
    let text = CStr::from_bytes_until_nul(field).ok()?.to_str().ok()?;
    (!text.is_empty()).then(|| text.to_owned())
}

/// A name alsa-lib owns, copied; `None` for NULL or an empty name. Only for the
/// endpoint and block names, which the kernel NUL-terminates when a client sets
/// them (`terminate_ump_info_strings`).
fn name(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: non-NULL, and the kernel NUL-terminates the name getters' strings
    // (valid until the owning record is freed or changed); copied at once.
    let text = unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .into_owned();
    (!text.is_empty()).then_some(text)
}

impl Client {
    /// The UMP Endpoint of `client`, and its blocks; `None` when the sequencer
    /// has none for it: a legacy client, reached through the kernel's
    /// converter, or a UMP client that never published one.
    ///
    /// # Errors
    ///
    /// The code of a query that failed for any other reason than the Endpoint
    /// being absent.
    pub fn endpoint_info(&self, client: ClientId) -> Result<Option<EndpointInfo>, Error> {
        let info = Record::<sys::snd_ump_endpoint_info_t>::new()?;
        // SAFETY: `self.raw()` is open and `info` is a live record; the call's
        // `info` is typed `void *` in alsa-lib's header.
        let rc = unsafe {
            sys::snd_seq_get_ump_endpoint_info(
                self.raw(),
                i32::from(client.get()),
                info.as_ptr().cast(),
            )
        };
        if is_absent(rc) {
            return Ok(None);
        }
        check(rc, Operation::GetUmpEndpointInfo)?;
        let ptr = info.as_ptr();
        // SAFETY: `info` is a live record the call just filled; each getter
        // reads it and the name is copied before the record is used again.
        let (protocol, caps, count, version, flags, ep_name) = unsafe {
            (
                sys::snd_ump_endpoint_info_get_protocol(ptr),
                sys::snd_ump_endpoint_info_get_protocol_caps(ptr),
                sys::snd_ump_endpoint_info_get_num_blocks(ptr),
                sys::snd_ump_endpoint_info_get_version(ptr),
                sys::snd_ump_endpoint_info_get_flags(ptr),
                name(sys::snd_ump_endpoint_info_get_name(ptr)),
            )
        };
        // SAFETY: as above; alsa-lib returns the record's own `sw_revision` array
        // (four bytes, never NULL) and `product_id` array (128 bytes, not
        // necessarily NUL-terminated), each valid while `info` lives and copied at
        // once.
        let (words, instance) = unsafe {
            let revision = sys::snd_ump_endpoint_info_get_sw_revision(ptr);
            let product_id = sys::snd_ump_endpoint_info_get_product_id(ptr);
            (
                IdentityNumbers {
                    manufacturer: sys::snd_ump_endpoint_info_get_manufacturer_id(ptr),
                    // The kernel's family and model are 16-bit (`unsigned short`
                    // in asound.h), so the conversion always holds; `device()`
                    // refuses 0xFFFF, a byte past 7 bits, should it not.
                    family: u16::try_from(sys::snd_ump_endpoint_info_get_family_id(ptr))
                        .unwrap_or(u16::MAX),
                    model: u16::try_from(sys::snd_ump_endpoint_info_get_model_id(ptr))
                        .unwrap_or(u16::MAX),
                    revision: revision.cast::<[u8; 4]>().read(),
                },
                product_id_text(&*product_id.cast::<[u8; PRODUCT_ID_BYTES]>()),
            )
        };
        // The UMP limit: blocks are numbered 0 to 31.
        let mut blocks = Vec::new();
        for id in 0..count.min(MAX_BLOCKS) {
            blocks.extend(self.function_block_info(client, id)?);
        }
        Ok(Some(EndpointInfo {
            protocol: protocol_of(protocol),
            info: endpoint_info_of(version, flags, count, caps)?,
            name: ep_name,
            device: words.device(),
            instance: instance
                .as_deref()
                .and_then(|text| ProductInstanceId::new(text).ok()),
            blocks,
        }))
    }

    /// Block `id` of `client`'s Endpoint; `None` when the sequencer has no such
    /// block.
    fn function_block_info(
        &self,
        client: ClientId,
        id: u32,
    ) -> Result<Option<FunctionBlockInfo>, Error> {
        let info = Record::<sys::snd_ump_block_info_t>::new()?;
        // SAFETY: `self.raw()` is open and `info` is a live record; the call's
        // `info` is typed `void *` in alsa-lib's header.
        let rc = unsafe {
            sys::snd_seq_get_ump_block_info(
                self.raw(),
                i32::from(client.get()),
                block_number(id)?,
                info.as_ptr().cast(),
            )
        };
        if is_absent(rc) {
            return Ok(None);
        }
        check(rc, Operation::GetUmpBlockInfo)?;
        let p = info.as_ptr();
        // SAFETY: `info` is a live record the call just filled.
        let (fields, block_name) = unsafe {
            (
                BlockFields {
                    id: sys::snd_ump_block_info_get_block_id(p),
                    active: sys::snd_ump_block_info_get_active(p) != 0,
                    flags: sys::snd_ump_block_info_get_flags(p),
                    direction: sys::snd_ump_block_info_get_direction(p),
                    first_group: sys::snd_ump_block_info_get_first_group(p),
                    num_groups: sys::snd_ump_block_info_get_num_groups(p),
                    midi_ci_version: sys::snd_ump_block_info_get_midi_ci_version(p),
                    sysex8_streams: sys::snd_ump_block_info_get_sysex8_streams(p),
                    ui_hint: sys::snd_ump_block_info_get_ui_hint(p),
                },
                name(sys::snd_ump_block_info_get_name(p)),
            )
        };
        Ok(Some(FunctionBlockInfo {
            info: fields.info()?,
            name: block_name,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tutti_ump::function_block::Direction;

    fn u7(byte: u8) -> U7 {
        U7::new(byte).unwrap()
    }

    /// Blocks are numbered 0 to 31: a number past that, or one that does not fit
    /// alsa-lib's int, is refused, never published as another block.
    #[test]
    fn a_block_number_past_31_is_refused() {
        assert_eq!(block_number(0).unwrap(), 0);
        assert_eq!(block_number(31).unwrap(), 31);
        assert!(matches!(block_number(32), Err(Error::BlockId { id: 32 })));
        assert!(matches!(
            block_number(u32::MAX),
            Err(Error::BlockId { id: u32::MAX })
        ));
    }

    /// A kernel or legacy client has no record (`ENODEV`, `EBADFD`); a client
    /// that exited (`ENOENT`) or any other code is a failure.
    #[test]
    fn only_no_record_codes_mean_absent() {
        assert!(is_absent(-libc::ENODEV));
        assert!(is_absent(-libc::EBADFD));
        assert!(!is_absent(-libc::ENOENT));
        assert!(!is_absent(-libc::EINVAL));
        assert!(!is_absent(0));
    }

    fn fields() -> BlockFields {
        BlockFields {
            id: 3,
            active: true,
            flags: 0,
            direction: 3,
            first_group: 4,
            num_groups: 2,
            midi_ci_version: 2,
            sysex8_streams: 5,
            ui_hint: 3,
        }
    }

    /// A Device Identity whose every byte differs, with a 21-bit manufacturer.
    fn identity() -> IdentityReply {
        IdentityReply {
            manufacturer: ManufacturerId::new([0x00, 0x21, 0x09]).unwrap(),
            family_code: U14::from_msb_lsb(u7(0x22), u7(0x11)),
            family_member_code: U14::from_msb_lsb(u7(0x44), u7(0x33)),
            software_revision_level: SoftwareRevisionLevel::from([0x55, 0x66, 0x77, 0x7F].map(u7)),
        }
    }

    /// The numbers a record holds read as the identity they are, and a record no
    /// identity can be read from is `None`, never a default.
    #[test]
    fn the_identity_words_read_as_the_identity_and_refuse_what_the_spec_cannot_hold() {
        let words = IdentityNumbers {
            manufacturer: 0x00_21_09,
            family: 0x2211,
            model: 0x4433,
            revision: [0x55, 0x66, 0x77, 0x7F],
        };
        assert_eq!(words.device(), Some(identity()));
        let one_byte = IdentityNumbers {
            manufacturer: 0x7D_00_00,
            ..words
        };
        assert_eq!(
            one_byte.device(),
            Some(IdentityReply {
                manufacturer: ManufacturerId::NON_COMMERCIAL,
                ..identity()
            })
        );
        // The kernel's zero manufacturer before a device answers.
        let unset = IdentityNumbers {
            manufacturer: 0,
            ..words
        };
        assert_eq!(unset.device(), None);
        let wide = |edit: fn(&mut IdentityNumbers)| {
            let mut w = words;
            edit(&mut w);
            w.device()
        };
        assert_eq!(wide(|w| w.family = 0x2280), None);
        assert_eq!(wide(|w| w.model = 0x8033), None);
        assert_eq!(wide(|w| w.revision[2] = 0x80), None);
        assert_eq!(wide(|w| w.manufacturer = 0x01_00_21_09), None);
        // A byte past 7 bits in the manufacturer word.
        assert_eq!(wide(|w| w.manufacturer = 0x00_80_00_00), None);
        // A one-byte id followed by a non-zero byte is no id.
        assert_eq!(wide(|w| w.manufacturer = 0x7D_00_21), None);
    }

    /// The product id is read from the 128-byte field and never past it: a field
    /// with no NUL is no id, and one with a NUL is the text before it.
    #[test]
    fn a_product_id_field_without_a_nul_is_none_and_with_one_is_its_text() {
        assert_eq!(product_id_text(&[b'a'; PRODUCT_ID_BYTES]), None);
        let mut field = [0; PRODUCT_ID_BYTES];
        assert_eq!(product_id_text(&field), None);
        field[..3].copy_from_slice(b"abc");
        field[3 + 1..3 + 4].copy_from_slice(b"zzz");
        assert_eq!(product_id_text(&field).as_deref(), Some("abc"));
        let mut full = [b'x'; PRODUCT_ID_BYTES];
        full[PRODUCT_ID_BYTES - 1] = 0;
        assert_eq!(
            product_id_text(&full).map(|t| t.len()),
            Some(PRODUCT_ID_BYTES - 1)
        );
    }

    /// A record the spec can hold reads as the Function Block Info it says.
    #[test]
    fn a_record_the_spec_holds_reads_as_the_info_it_says() {
        let info = fields().info().unwrap();
        assert_eq!(info.number.value().map(Number::get), Some(3));
        assert_eq!(
            info.direction,
            MaybeReserved::Value(Direction::Bidirectional)
        );
        assert_eq!(info.first_group.value().map(Group::get), Some(4));
        assert_eq!(info.groups_spanned.value().map(GroupsSpanned::get), Some(2));
        assert_eq!(info.user_interface_hint, UserInterfaceHint::Both);
        assert_eq!(
            (
                info.midi_ci_version.and_then(MaybeReserved::value),
                info.max_sysex8_streams.get()
            ),
            (Some(MidiCiVersion::new(2).unwrap()), 5)
        );
    }

    /// The sequencer's two flag bits are the spec's three port values: not a
    /// port, a port, and a port restricted to 31.25 kbps; a low-speed bit on a
    /// block that is no port is no port.
    #[test]
    fn the_flag_bits_are_the_midi1_port_value() {
        let port = |flags| BlockFields { flags, ..fields() }.info().unwrap().midi1;
        let value = |bandwidth| Some(MaybeReserved::Value(bandwidth));
        assert_eq!(port(0), None);
        assert_eq!(port(BLOCK_IS_LOWSPEED), None);
        assert_eq!(port(BLOCK_IS_MIDI1), value(Midi1Bandwidth::Unrestricted));
        assert_eq!(
            port(BLOCK_IS_MIDI1 | BLOCK_IS_LOWSPEED),
            value(Midi1Bandwidth::Restricted)
        );
    }

    /// A value the sequencer holds that the spec does not define is the field's
    /// reserved raw, never another value: direction 0, block 40, a span of 0 and
    /// a first Group of 200.
    #[test]
    fn an_undefined_value_is_reserved_not_defaulted() {
        let info = BlockFields {
            id: 40,
            direction: 0,
            num_groups: 0,
            first_group: 200,
            ..fields()
        }
        .info()
        .unwrap();
        assert!(matches!(info.direction, MaybeReserved::Reserved(r) if r.get() == 0));
        assert!(matches!(info.number, MaybeReserved::Reserved(r) if r.get() == 40));
        assert!(matches!(info.groups_spanned, MaybeReserved::Reserved(r) if r.get() == 0));
        assert!(matches!(info.first_group, MaybeReserved::Reserved(r) if r.get() == 200));
    }

    /// A number past a byte is the OS's fault, named by its field: it is neither saturated
    /// to a byte nor read as its low bits.
    #[test]
    fn a_number_past_a_byte_is_refused_by_its_field() {
        let refused = |edit: fn(&mut BlockFields), what, value| {
            let mut record = fields();
            edit(&mut record);
            is_os_value_of(what, value)(&record.info())
        };
        assert!(refused(|r| r.id = 256, "Function Block number", 256));
        assert!(refused(|r| r.direction = 300, "direction", 300));
        assert!(refused(|r| r.first_group = 300, "first Group", 300));
        assert!(refused(|r| r.num_groups = 1 << 16, "Group span", 1 << 16));
        assert!(refused(|r| r.midi_ci_version = 256, "MIDI-CI version", 256));
        assert!(refused(|r| r.sysex8_streams = 256, "SysEx 8 streams", 256));
    }

    /// Whether a read was refused as the OS's `value` for the field `what`.
    fn is_os_value_of(what: &'static str, value: u32) -> impl Fn(&Result<Info, Error>) -> bool {
        move |read| matches!(read, Err(Error::OsValue { what: w, value: v }) if *w == what && *v == value)
    }

    /// The UI hint is the two bits the wire carries: a number above 3 is the kernel's fault,
    /// refused by name and never masked to its low two bits.
    #[test]
    fn a_ui_hint_above_3_is_refused_not_masked() {
        let hint = |ui_hint| {
            BlockFields {
                ui_hint,
                ..fields()
            }
            .info()
            .map(|info| info.user_interface_hint)
        };
        assert!(matches!(hint(0), Ok(UserInterfaceHint::Unknown)));
        assert!(matches!(hint(1), Ok(UserInterfaceHint::Receiver)));
        assert!(matches!(hint(2), Ok(UserInterfaceHint::Sender)));
        assert!(matches!(hint(3), Ok(UserInterfaceHint::Both)));
        for value in [4, 6, 0x103, 256] {
            assert!(
                matches!(hint(value), Err(Error::OsValue { what: "UI hint", value: v }) if v == value),
                "{value}"
            );
        }
    }

    /// `0` is no MIDI-CI version, and any other byte is the field's value or its reserved raw.
    #[test]
    fn a_ci_version_of_zero_is_none_and_a_byte_above_the_table_is_reserved() {
        let version = |midi_ci_version| {
            BlockFields {
                midi_ci_version,
                ..fields()
            }
            .info()
            .unwrap()
            .midi_ci_version
        };
        assert_eq!(version(0), None);
        assert_eq!(
            version(2),
            Some(MaybeReserved::Value(MidiCiVersion::new(2).unwrap()))
        );
        assert!(matches!(version(0x40), Some(MaybeReserved::Reserved(r)) if r.get() == 0x40));
    }

    /// The record's protocol bits name one of the two protocols; none or both is
    /// reserved with the raw bits, and the offered protocols and JR directions
    /// are the Endpoint Info's bools.
    #[test]
    fn the_protocol_bits_read_as_the_spec_names_them() {
        assert_eq!(
            protocol_of(PROTO_MIDI1),
            MaybeReserved::Value(Protocol::Midi1)
        );
        assert_eq!(
            protocol_of(PROTO_MIDI2 | PROTO_JRTS_TX),
            MaybeReserved::Value(Protocol::Midi2)
        );
        assert!(matches!(protocol_of(0), MaybeReserved::Reserved(r) if r.get() == 0));
        assert!(matches!(
            protocol_of(PROTO_MIDI1 | PROTO_MIDI2),
            MaybeReserved::Reserved(r) if r.get() == 3
        ));
        let info =
            endpoint_info_of(0x0101, EP_STATIC_BLOCKS, 2, PROTO_MIDI2 | PROTO_JRTS_RX).unwrap();
        assert_eq!(info.version, UmpVersion::V1_1);
        assert!(info.static_function_blocks);
        assert_eq!(info.protocols, Some(Protocols::Midi2));
        assert!(info.rx_jr && !info.tx_jr);
    }

    /// M2-104 §7.1.2 reserves a count of Function Blocks above 32: it is kept as the raw the
    /// sequencer gave, not clamped to a valid 32. A number that is no byte is refused.
    #[test]
    fn a_block_count_above_32_is_reserved_and_one_past_a_byte_is_refused() {
        let count = |num_blocks| {
            endpoint_info_of(0, 0, num_blocks, 0).map(|info| info.number_of_function_blocks)
        };
        assert!(matches!(count(32), Ok(MaybeReserved::Value(c)) if c.get() == 32));
        assert!(matches!(count(33), Ok(MaybeReserved::Reserved(r)) if r.get() == 33));
        assert!(matches!(count(40), Ok(MaybeReserved::Reserved(r)) if r.get() == 40));
        assert!(matches!(
            count(256),
            Err(Error::OsValue {
                what: "number of Function Blocks",
                value: 256
            })
        ));
        assert!(matches!(
            endpoint_info_of(0x1_0000, 0, 0, 0),
            Err(Error::OsValue {
                what: "UMP major version",
                ..
            })
        ));
    }

    /// A name with a NUL is refused; none is the empty name.
    #[cfg(alsa_ump_create)]
    #[test]
    fn a_name_is_nul_free_or_refused() {
        assert!(matches!(
            c_name_of(Some("a\0b")),
            Err(Error::NulInName { .. })
        ));
        assert_eq!(c_name_of(None).unwrap().as_bytes(), b"");
        assert_eq!(c_name_of(Some("ok")).unwrap().as_bytes(), b"ok");
    }

    /// The reserved MIDI 1.0 port value the spec's table leaves open.
    #[cfg(alsa_ump_create)]
    fn reserved_port() -> Option<MaybeReserved<Midi1Bandwidth>> {
        Some(MaybeReserved::from_raw(3))
    }

    /// The record's numbers are the Device Identity Notification's bytes (M2-104
    /// §7.1.3): word 1 holds the three manufacturer id bytes (`00 21 09` for a
    /// 21-bit id), word 2 the family then model, each least significant byte
    /// first, and word 3 the revision in order. Family and model are 16-bit numbers with the second byte high.
    #[cfg(alsa_ump_create)]
    #[test]
    fn the_identity_words_are_the_notification_bytes_in_wire_order() {
        let words = IdentityNumbers::from_device(&identity());
        assert_eq!(words.manufacturer, 0x00_21_09);
        assert_eq!(words.family, 0x2211);
        assert_eq!(words.model, 0x4433);
        assert_eq!(words.revision, [0x55, 0x66, 0x77, 0x7F]);
        // A one-byte id is `xx 00 00`.
        let one = IdentityReply {
            manufacturer: ManufacturerId::NON_COMMERCIAL,
            ..identity()
        };
        assert_eq!(IdentityNumbers::from_device(&one).manufacturer, 0x7D_00_00);
        assert_eq!(
            IdentityNumbers::from_device(&identity()).device(),
            Some(identity())
        );
        assert_eq!(IdentityNumbers::from_device(&one).device(), Some(one));
    }

    /// The numbers that record a Function Block Info are the record's, and
    /// reading them back loses no field.
    #[cfg(alsa_ump_create)]
    #[test]
    fn the_numbers_that_record_an_info_are_read_without_loss() {
        for flags in [0, BLOCK_IS_MIDI1, BLOCK_IS_MIDI1 | BLOCK_IS_LOWSPEED] {
            let record = BlockFields { flags, ..fields() };
            assert_eq!(
                BlockFields::from_info(&record.info().unwrap()).unwrap(),
                record
            );
        }
    }

    /// A reserved value is refused where a record is published: the block number,
    /// direction, first Group, Group span, MIDI 1.0 port and protocol.
    #[cfg(alsa_ump_create)]
    #[test]
    fn a_reserved_value_is_refused_where_a_record_is_published() {
        let refused = |edit: fn(&mut BlockFields)| {
            let mut record = fields();
            edit(&mut record);
            BlockFields::from_info(&record.info().unwrap())
        };
        assert!(matches!(
            refused(|r| r.id = 40),
            Err(Error::Reserved { .. })
        ));
        assert!(matches!(
            refused(|r| r.direction = 0),
            Err(Error::Reserved { .. })
        ));
        assert!(matches!(
            refused(|r| r.first_group = 16),
            Err(Error::Reserved { .. })
        ));
        assert!(matches!(
            refused(|r| r.num_groups = 0),
            Err(Error::Reserved { .. })
        ));
        assert!(refused(|_| {}).is_ok());
        let reserved_port = Info {
            midi1: reserved_port(),
            ..fields().info().unwrap()
        };
        assert!(matches!(
            BlockFields::from_info(&reserved_port),
            Err(Error::Reserved { .. })
        ));
        assert!(matches!(
            protocol_bits(MaybeReserved::from_raw(0)),
            Err(Error::Reserved { .. })
        ));
    }

    /// The offered protocols and JR directions, the version and the static flag
    /// survive a publish and a read.
    #[cfg(alsa_ump_create)]
    #[test]
    fn the_offered_numbers_survive_a_publish_and_a_read() {
        let info =
            endpoint_info_of(0x0101, EP_STATIC_BLOCKS, 2, PROTO_MIDI2 | PROTO_JRTS_RX).unwrap();
        assert_eq!(protocol_caps_bits(&info), PROTO_MIDI2 | PROTO_JRTS_RX);
        let back = endpoint_info_of(
            version_word(info.version),
            endpoint_flags(&info),
            2,
            protocol_caps_bits(&info),
        )
        .unwrap();
        assert_eq!(back.version, info.version);
        assert_eq!(back.protocols, info.protocols);
        assert!(back.static_function_blocks);
        assert_eq!(
            protocol_bits(protocol_of(PROTO_MIDI2)).unwrap(),
            PROTO_MIDI2
        );
    }
}
