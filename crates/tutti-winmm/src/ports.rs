//! Listing the ports winmm has.
//!
//! A port is a value that owns its list position privately; nothing outside
//! this crate sees the position or opens by it.

use std::marker::PhantomData;
use std::ops::{BitAnd, BitOr, BitOrAssign};
use std::sync::OnceLock;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Get_DevNode_PropertyW, CM_Get_Device_Interface_PropertyW, CM_LOCATE_DEVNODE_NORMAL,
    CM_Locate_DevNodeW, CR_BUFFER_SMALL, CR_SUCCESS,
};
use windows_sys::Win32::Devices::Properties::{
    DEVPKEY_Device_FriendlyName, DEVPKEY_Device_InstanceId, DEVPROP_TYPE_STRING,
};
use windows_sys::Win32::Media::Audio::{
    MIDICAPS_CACHE, MIDICAPS_LRVOLUME, MIDICAPS_STREAM, MIDICAPS_VOLUME, MIDIINCAPS2W, MIDIINCAPSW,
    MIDIOUTCAPS2W, MIDIOUTCAPSW, MOD_FMSYNTH, MOD_MAPPER, MOD_MIDIPORT, MOD_SQSYNTH, MOD_SWSYNTH,
    MOD_SYNTH, MOD_WAVETABLE, midiInGetDevCapsW, midiOutGetDevCapsW,
};
use windows_sys::Win32::Media::Multimedia::{
    DRV_QUERYDEVICEINTERFACE, DRV_QUERYDEVICEINTERFACESIZE,
};
use windows_sys::core::GUID;

use crate::error::{Error, Operation, check, utf16_text};

/// What a driver reports of one port (`MIDIINCAPS2W` or `MIDIOUTCAPS2W`).
///
/// Get it from [`Port::caps`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Caps {
    /// The manufacturer id (`wMid`).
    pub manufacturer: u16,
    /// The product id (`wPid`).
    pub product: u16,
    /// The driver's version (`vDriverVersion`): the high-order byte is the major
    /// version and the low-order byte the minor version.
    pub driver_version: u32,
    /// The product name (`szPname`), which winmm cuts to 31 characters.
    pub name: String,
    /// The kind of device (`wTechnology`); `None` on an input, whose caps
    /// have no such field.
    pub technology: Option<Technology>,
    /// The number of voices a synthesizer supports (`wVoices`), which is 0 on a
    /// port that is not one; `None` on an input.
    pub voices: Option<u16>,
    /// The number of notes a synthesizer plays at once (`wNotes`); `None` on an
    /// input.
    pub notes: Option<u16>,
    /// The channels the device answers to (`wChannelMask`): bit `n` is channel
    /// `n` (0 to 15); `None` on an input.
    pub channel_mask: Option<u16>,
    /// What the driver supports (`dwSupport`).
    pub support: Support,
    /// The manufacturer's GUID (`ManufacturerGuid`), in the order of
    /// `GUID::from_u128`.
    pub manufacturer_guid: u128,
    /// The product's GUID (`ProductGuid`), in the order of `GUID::from_u128`.
    pub product_guid: u128,
    /// The name's GUID (`NameGuid`), in the order of `GUID::from_u128`.
    pub name_guid: u128,
}

/// What kind of device an output is (`wTechnology`, the `MOD_*` constants).
///
/// # Examples
///
/// ```
/// use tutti_winmm::Technology;
///
/// assert_eq!(Technology::from(1), Technology::MidiPort);
/// assert_eq!(Technology::from(7), Technology::SwSynth);
/// assert_eq!(Technology::from(99), Technology::Other(99));
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Technology {
    /// `MOD_MIDIPORT`: a MIDI hardware port.
    MidiPort,
    /// `MOD_SYNTH`: a synthesizer.
    Synth,
    /// `MOD_SQSYNTH`: a square wave synthesizer.
    SquareSynth,
    /// `MOD_FMSYNTH`: an FM synthesizer.
    FmSynth,
    /// `MOD_MAPPER`: the Microsoft MIDI mapper.
    Mapper,
    /// `MOD_WAVETABLE`: a hardware wavetable synthesizer.
    Wavetable,
    /// `MOD_SWSYNTH`: a software synthesizer.
    SwSynth,
    /// A value the header defines no name for.
    Other(u16),
}

impl From<u16> for Technology {
    fn from(raw: u16) -> Self {
        match u32::from(raw) {
            MOD_MIDIPORT => Self::MidiPort,
            MOD_SYNTH => Self::Synth,
            MOD_SQSYNTH => Self::SquareSynth,
            MOD_FMSYNTH => Self::FmSynth,
            MOD_MAPPER => Self::Mapper,
            MOD_WAVETABLE => Self::Wavetable,
            MOD_SWSYNTH => Self::SwSynth,
            _ => Self::Other(raw),
        }
    }
}

/// What a driver supports (`dwSupport`): a set of `MIDICAPS_*` flags.
///
/// An input's `dwSupport` is reserved, so its value is whatever the driver wrote.
///
/// # Examples
///
/// ```
/// use tutti_winmm::Support;
///
/// let support = Support::VOLUME | Support::LRVOLUME;
/// assert!(support.contains(Support::VOLUME));
/// assert!(!support.contains(Support::CACHE));
/// ```
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Support(u32);

impl Support {
    /// `MIDICAPS_VOLUME`: the device supports volume control.
    pub const VOLUME: Self = Self(MIDICAPS_VOLUME);
    /// `MIDICAPS_LRVOLUME`: the device supports separate left and right volume
    /// control.
    pub const LRVOLUME: Self = Self(MIDICAPS_LRVOLUME);
    /// `MIDICAPS_CACHE`: the device supports patch caching.
    pub const CACHE: Self = Self(MIDICAPS_CACHE);
    /// `MIDICAPS_STREAM`: the driver supports `midiStreamOut` directly.
    pub const STREAM: Self = Self(MIDICAPS_STREAM);

    /// Returns the flags as `dwSupport` holds them.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_winmm::Support;
    ///
    /// // `MIDICAPS_VOLUME` is 1 and `MIDICAPS_LRVOLUME` is 2.
    /// assert_eq!((Support::VOLUME | Support::LRVOLUME).bits(), 3);
    /// ```
    #[must_use]
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// Returns `true` if every flag of `other` is set. See [`Support`] for an example.
    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }
}

impl From<u32> for Support {
    fn from(raw: u32) -> Self {
        Self(raw)
    }
}

impl From<Support> for u32 {
    fn from(support: Support) -> Self {
        support.bits()
    }
}

impl BitOr for Support {
    type Output = Self;

    fn bitor(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

impl BitOrAssign for Support {
    fn bitor_assign(&mut self, other: Self) {
        self.0 |= other.0;
    }
}

impl BitAnd for Support {
    type Output = Self;

    fn bitand(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

/// The `u128` of `GUID::from_u128` for `guid`.
fn guid_bits(guid: GUID) -> u128 {
    (u128::from(guid.data1) << 96)
        | (u128::from(guid.data2) << 80)
        | (u128::from(guid.data3) << 64)
        | u128::from(u64::from_be_bytes(guid.data4))
}

/// What the driver reports of input position `index`.
///
/// # Errors
///
/// The driver's refusal, [`is_bad_device_id`](Error::is_bad_device_id) when the position is past
/// the list.
pub(crate) fn input_caps(index: u32) -> Result<Caps, Error> {
    let mut caps = MIDIINCAPS2W::default();
    // SAFETY: `caps` is a live, writable `MIDIINCAPS2W` and the size passed is
    // its size, so winmm writes within it.
    let code = unsafe {
        midiInGetDevCapsW(
            index as usize,
            (&raw mut caps).cast::<MIDIINCAPSW>(),
            size_of::<MIDIINCAPS2W>() as u32,
        )
    };
    check(Operation::MidiInGetDevCaps, code)?;
    // The struct is packed: read each field by value, never by reference.
    let name = caps.szPname;
    Ok(Caps {
        manufacturer: caps.wMid,
        product: caps.wPid,
        driver_version: caps.vDriverVersion,
        name: utf16_text(&name),
        technology: None,
        voices: None,
        notes: None,
        channel_mask: None,
        support: Support(caps.dwSupport),
        manufacturer_guid: guid_bits(caps.ManufacturerGuid),
        product_guid: guid_bits(caps.ProductGuid),
        name_guid: guid_bits(caps.NameGuid),
    })
}

/// What the driver reports of output position `index`.
///
/// # Errors
///
/// The driver's refusal, [`is_bad_device_id`](Error::is_bad_device_id) when the position is past
/// the list.
pub(crate) fn output_caps(index: u32) -> Result<Caps, Error> {
    let mut caps = MIDIOUTCAPS2W::default();
    // SAFETY: `caps` is a live, writable `MIDIOUTCAPS2W` and the size passed is
    // its size, so winmm writes within it.
    let code = unsafe {
        midiOutGetDevCapsW(
            index as usize,
            (&raw mut caps).cast::<MIDIOUTCAPSW>(),
            size_of::<MIDIOUTCAPS2W>() as u32,
        )
    };
    check(Operation::MidiOutGetDevCaps, code)?;
    let name = caps.szPname;
    Ok(Caps {
        manufacturer: caps.wMid,
        product: caps.wPid,
        driver_version: caps.vDriverVersion,
        name: utf16_text(&name),
        technology: Some(Technology::from(caps.wTechnology)),
        voices: Some(caps.wVoices),
        notes: Some(caps.wNotes),
        channel_mask: Some(caps.wChannelMask),
        support: Support(caps.dwSupport),
        manufacturer_guid: guid_bits(caps.ManufacturerGuid),
        product_guid: guid_bits(caps.ProductGuid),
        name_guid: guid_bits(caps.NameGuid),
    })
}

/// The longest interface path read, in bytes: a path past it is not one.
const MAX_INTERFACE_BYTES: u32 = 4096;

pub(crate) mod sealed {
    use super::Caps;
    use crate::{Error, Operation};

    /// The winmm calls of one direction. Nameable only in this crate, so no
    /// other crate can call them by a position.
    pub trait Sealed {
        /// The `open` function of this direction, which names a [`Error::PortMoved`].
        const OPEN: Operation;

        /// How many ports winmm lists now.
        fn count() -> u32;

        /// What the driver reports of position `index`.
        fn caps(index: u32) -> Result<Caps, Error>;

        /// The device interface path (a `\\?\usb#vid_...` string) of
        /// position `index`, which names the device across a replug where the
        /// position does not; `None` when the driver gives none.
        fn interface(index: u32) -> Option<String>;
    }
}

/// Which way a [`Port`] goes: [`Input`](crate::Input) or [`Output`](crate::Output). Sealed.
pub trait Direction: sealed::Sealed {}

/// Asks the driver, through `send(message, dw1, dw2)`, for the path's size in
/// bytes (`DRV_QUERYDEVICEINTERFACESIZE` writes a `u32` at `dw1`) and then for
/// the path (`DRV_QUERYDEVICEINTERFACE` writes a NUL-terminated UTF-16 string
/// into the buffer at `dw1` of `dw2` bytes). The pointers passed are live
/// buffers of those sizes for the call.
pub(crate) fn interface(send: impl Fn(u32, usize, usize) -> u32) -> Option<String> {
    let mut bytes = 0u32;
    if send(DRV_QUERYDEVICEINTERFACESIZE, (&raw mut bytes) as usize, 0) != 0
        || bytes == 0
        || bytes > MAX_INTERFACE_BYTES
    {
        return None;
    }
    let mut path = vec![0u16; (bytes as usize).div_ceil(2)];
    let room = path.len() * 2;
    if send(DRV_QUERYDEVICEINTERFACE, path.as_mut_ptr() as usize, room) != 0 {
        return None;
    }
    let path = utf16_text(&path);
    (!path.is_empty()).then_some(path)
}

/// What names a port's device: the driver's report at one position.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Device {
    caps: Caps,
    interface: Option<String>,
}

impl Device {
    /// The driver's report at position `index` of `D`'s list; `None` when it
    /// will not describe it.
    fn read<D: Direction>(index: u32) -> Option<Self> {
        Some(Self {
            caps: D::caps(index).ok()?,
            interface: D::interface(index),
        })
    }

    /// Whether `now`, read at the same position later, is this device. The
    /// interface paths agree, or, for a driver that gives none, the caps do.
    /// The interface path alone decides: two ports of one device that share a
    /// path are not told apart.
    fn is_same(&self, now: &Self) -> bool {
        match (&self.interface, &now.interface) {
            (Some(listed), Some(now)) => listed == now,
            (None, None) => self.caps == now.caps,
            _ => false,
        }
    }
}

/// `Ok` when `now`, the report at a listed port's position, is the `listed`
/// device; [`Error::PortMoved`] when it is another, or the driver reports
/// nothing there any more.
fn check_same_device(
    operation: Operation,
    listed: &Device,
    now: Option<&Device>,
) -> Result<(), Error> {
    if now.is_some_and(|now| listed.is_same(now)) {
        Ok(())
    } else {
        Err(Error::PortMoved { operation })
    }
}

/// The friendly name of the device behind interface path `path`
/// (`DEVPKEY_Device_FriendlyName`, which is not cut to 31 characters), or
/// `None` when the device has none.
fn friendly_name(path: &str) -> Option<String> {
    let path: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    // The interface names its device by instance id; the name is the device's.
    let instance = read_string(|buffer, size, kind| {
        // SAFETY: `path` is NUL-terminated; `buffer` is null or at least
        // `*size` writable bytes, and `size` and `kind` are live (see
        // `read_string`).
        unsafe {
            CM_Get_Device_Interface_PropertyW(
                path.as_ptr(),
                &DEVPKEY_Device_InstanceId,
                kind,
                buffer,
                size,
                0,
            )
        }
    })?;
    let instance: Vec<u16> = instance.encode_utf16().chain(Some(0)).collect();
    let mut node = 0u32;
    // SAFETY: `node` is a live out-pointer and `instance` is NUL-terminated.
    if unsafe { CM_Locate_DevNodeW(&raw mut node, instance.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) }
        != CR_SUCCESS
    {
        return None;
    }
    read_string(|buffer, size, kind| {
        // SAFETY: as above, for the device node found just now.
        unsafe {
            CM_Get_DevNode_PropertyW(node, &DEVPKEY_Device_FriendlyName, kind, buffer, size, 0)
        }
    })
    .filter(|name| !name.is_empty())
}

/// Reads a string property through `get(buffer, size, kind)`, a configuration
/// manager call: first with a null buffer for the size it needs
/// (`CR_BUFFER_SMALL`), then into a buffer of that size, which the second call
/// is given as at least `size` bytes. The pointers passed are live for each
/// call. The text is the property's `size` bytes up to a NUL; a size of 0 or
/// past [`MAX_INTERFACE_BYTES`], or a property that is not a string, is `None`.
fn read_string(get: impl Fn(*mut u8, *mut u32, *mut u32) -> u32) -> Option<String> {
    let (mut size, mut kind) = (0u32, 0u32);
    if get(std::ptr::null_mut(), &raw mut size, &raw mut kind) != CR_BUFFER_SMALL
        || size == 0
        || size > MAX_INTERFACE_BYTES
    {
        return None;
    }
    let mut text = vec![0u16; (size as usize).div_ceil(2)];
    if get(text.as_mut_ptr().cast(), &raw mut size, &raw mut kind) != CR_SUCCESS
        || kind != DEVPROP_TYPE_STRING
    {
        return None;
    }
    let units = (size as usize / 2).min(text.len());
    Some(utf16_text(&text[..units]))
}

/// A port that [`ports`] listed, which [`Input::open`](crate::Input::open) or
/// [`Output::open`](crate::Output::open) takes.
///
/// `D` says which way it goes, so an input port cannot be opened as an output.
///
/// # Examples
///
/// ```no_run
/// use tutti_winmm::{OutputPort, ports};
///
/// let outputs: Vec<OutputPort> = ports();
/// for port in &outputs {
///     println!("{port}: {:?}", port.caps().technology);
/// }
/// ```
pub struct Port<D: Direction> {
    /// The position in winmm's list when listed: opened by, and shown only by `Debug`.
    index: u32,
    device: Device,
    /// The friendly name, read on the first [`name`](Self::name).
    friendly: OnceLock<Option<String>>,
    direction: PhantomData<fn() -> D>,
}

/// Two ports are equal when they are the same position holding the same
/// device; the friendly name, which is only a cache, is not compared.
impl<D: Direction> PartialEq for Port<D> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index && self.device == other.device
    }
}

impl<D: Direction> Eq for Port<D> {}

impl<D: Direction> std::hash::Hash for Port<D> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.index.hash(state);
        self.device.hash(state);
    }
}

/// The port's [`name`](Port::name).
impl<D: Direction> std::fmt::Display for Port<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl<D: Direction> Clone for Port<D> {
    fn clone(&self) -> Self {
        Self {
            index: self.index,
            device: self.device.clone(),
            friendly: self.friendly.clone(),
            direction: PhantomData,
        }
    }
}

impl<D: Direction> std::fmt::Debug for Port<D> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Port")
            .field("index", &self.index)
            .field("device", &self.device)
            .finish_non_exhaustive()
    }
}

/// Returns the ports that winmm lists now, in its order.
///
/// `D` picks inputs or outputs, usually from the type you collect into. A device removed while
/// this runs is left out.
///
/// # Platform-specific behavior
///
/// On Windows this calls `midiInGetNumDevs` or `midiOutGetNumDevs`, then asks each device for its
/// capabilities and interface path.
///
/// # Examples
///
/// ```no_run
/// use tutti_winmm::{Input, InputPort, Output, ports};
///
/// let inputs: Vec<InputPort> = ports();
/// let outputs = ports::<Output>();
/// println!("{} inputs, {} outputs", inputs.len(), outputs.len());
/// ```
#[must_use]
pub fn ports<D: Direction>() -> Vec<Port<D>> {
    (0..D::count())
        .filter_map(|index| {
            let device = Device::read::<D>(index)?;
            Some(Port {
                index,
                device,
                friendly: OnceLock::new(),
                direction: PhantomData,
            })
        })
        .collect()
}

impl<D: Direction> Port<D> {
    /// Returns what the driver reported of the port.
    #[must_use]
    pub fn caps(&self) -> &Caps {
        &self.device.caps
    }

    /// Returns the device interface path, which names the device across a replug, or `None` when the
    /// driver gives none.
    ///
    /// # Examples
    ///
    /// Finding the port used last time:
    ///
    /// ```no_run
    /// use tutti_winmm::{InputPort, ports};
    ///
    /// fn last_used(stored: &str) -> Option<InputPort> {
    ///     ports().into_iter().find(|port: &InputPort| port.interface() == Some(stored))
    /// }
    /// ```
    #[must_use]
    pub fn interface(&self) -> Option<&str> {
        self.device.interface.as_deref()
    }

    /// Returns the name to show a user.
    ///
    /// It is the device's friendly name, or else the driver's product name, which winmm cuts to 31
    /// characters. The ports of one device may share a name, so it does not tell ports apart. It is
    /// read on the first call. `Display` prints the same.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_winmm::{InputPort, ports};
    ///
    /// let inputs: Vec<InputPort> = ports();
    /// for port in &inputs {
    ///     assert_eq!(port.to_string(), port.name());
    /// }
    /// ```
    #[must_use]
    pub fn name(&self) -> &str {
        self.friendly
            .get_or_init(|| self.device.interface.as_deref().and_then(friendly_name))
            .as_deref()
            .unwrap_or(&self.device.caps.name)
    }

    /// The position, for the open that takes this port.
    pub(crate) fn index(&self) -> u32 {
        self.index
    }

    /// Reads the port's position again and fails unless the device there is
    /// the one listed. An open calls this before it opens, and again once the
    /// port is open: winmm answers the interface query for a device id and
    /// refuses a handle, so the check is of the position, not of the open
    /// handle.
    ///
    /// # Errors
    ///
    /// [`Error::PortMoved`] when the device at the position is another, or the
    /// driver reports nothing there.
    pub(crate) fn verify(&self) -> Result<(), Error> {
        check_same_device(
            D::OPEN,
            &self.device,
            Device::read::<D>(self.index).as_ref(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Devices::Properties::DEVPROP_TYPE_UINT32;

    fn device(interface: Option<&str>, name: &str) -> Device {
        Device {
            caps: Caps {
                manufacturer: 1,
                product: 2,
                driver_version: 0,
                name: name.to_string(),
                technology: None,
                voices: None,
                notes: None,
                channel_mask: None,
                support: Support::default(),
                manufacturer_guid: 0,
                product_guid: 0,
                name_guid: 0,
            },
            interface: interface.map(str::to_string),
        }
    }

    #[test]
    fn a_guid_reads_as_the_u128_it_is_built_from() {
        let bits = 0x0123_4567_89ab_cdef_0123_4567_89ab_cdef_u128;
        assert_eq!(guid_bits(GUID::from_u128(bits)), bits);
    }

    #[test]
    fn a_technology_has_the_name_of_its_constant() {
        assert_eq!(Technology::from(MOD_MIDIPORT as u16), Technology::MidiPort);
        assert_eq!(
            Technology::from(MOD_SQSYNTH as u16),
            Technology::SquareSynth
        );
        assert_eq!(Technology::from(MOD_SWSYNTH as u16), Technology::SwSynth);
        assert_eq!(Technology::from(99), Technology::Other(99));
    }

    #[test]
    fn support_holds_the_flags_it_is_given() {
        let both = Support::from(MIDICAPS_VOLUME | MIDICAPS_STREAM);
        assert!(both.contains(Support::VOLUME) && both.contains(Support::STREAM));
        assert!(!both.contains(Support::CACHE));
        assert_eq!(both.bits(), 9);
        assert_eq!(u32::from(both), 9);
        assert_eq!(Support::VOLUME | Support::STREAM, both);
        assert_eq!(both & Support::STREAM, Support::STREAM);
        let mut built = Support::VOLUME;
        built |= Support::STREAM;
        assert_eq!(built, both);
    }

    #[test]
    fn a_position_that_now_holds_another_interface_is_moved() {
        let listed = device(Some(r"\\?\usb#a"), "Keys");
        let same = device(Some(r"\\?\usb#a"), "Keys");
        assert!(check_same_device(Operation::MidiInOpen, &listed, Some(&same)).is_ok());
        for now in [device(Some(r"\\?\usb#b"), "Keys"), device(None, "Keys")] {
            assert!(matches!(
                check_same_device(Operation::MidiInOpen, &listed, Some(&now)),
                Err(Error::PortMoved {
                    operation: Operation::MidiInOpen
                })
            ));
        }
    }

    #[test]
    fn without_an_interface_the_caps_decide() {
        let listed = device(None, "Keys");
        assert!(
            check_same_device(Operation::MidiOutOpen, &listed, Some(&device(None, "Keys"))).is_ok()
        );
        assert!(
            check_same_device(Operation::MidiOutOpen, &listed, Some(&device(None, "Pads")))
                .is_err()
        );
        assert!(
            check_same_device(
                Operation::MidiOutOpen,
                &listed,
                Some(&device(Some("x"), "Keys"))
            )
            .is_err()
        );
    }

    #[test]
    fn a_position_that_vanished_is_moved_not_a_bad_device_id() {
        let listed = device(Some(r"\\?\usb#a"), "Keys");
        assert!(matches!(
            check_same_device(Operation::MidiOutOpen, &listed, None),
            Err(Error::PortMoved {
                operation: Operation::MidiOutOpen
            })
        ));
    }

    /// A configuration manager call that answers `first` to the size query and
    /// then writes `text` into the buffer; `size` and `kind` are what it
    /// reports.
    fn property(
        first: u32,
        size: u32,
        kind: u32,
        text: &[u16],
    ) -> impl Fn(*mut u8, *mut u32, *mut u32) -> u32 {
        let text = text.to_vec();
        move |buffer, out_size, out_kind| {
            // SAFETY: `read_string` passes live pointers to a `u32` each.
            unsafe {
                *out_size = size;
                *out_kind = kind;
            }
            if buffer.is_null() {
                return first;
            }
            let room = (size as usize).div_ceil(2);
            // SAFETY: `read_string` passes a buffer of `room` units
            // (`size.div_ceil(2)`), and no more than that is copied.
            unsafe {
                std::ptr::copy_nonoverlapping(
                    text.as_ptr(),
                    buffer.cast::<u16>(),
                    text.len().min(room),
                );
            }
            CR_SUCCESS
        }
    }

    fn units(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    const NO_SUCH_VALUE: u32 = 37;

    #[test]
    fn a_string_property_reads_up_to_its_nul() {
        let text = units("Keys\0junk");
        let get = property(CR_BUFFER_SMALL, 18, DEVPROP_TYPE_STRING, &text);
        assert_eq!(read_string(get).as_deref(), Some("Keys"));
    }

    #[test]
    fn an_unterminated_property_reads_to_its_size_and_an_odd_size_drops_the_half_unit() {
        let text = units("Keys");
        let get = property(CR_BUFFER_SMALL, 8, DEVPROP_TYPE_STRING, &text);
        assert_eq!(read_string(get).as_deref(), Some("Keys"));
        // Five bytes hold two whole units; the third is not part of the value.
        let abc = units("abc");
        let get = property(CR_BUFFER_SMALL, 5, DEVPROP_TYPE_STRING, &abc);
        assert_eq!(read_string(get).as_deref(), Some("ab"));
    }

    #[test]
    fn a_property_that_is_missing_empty_too_large_or_not_a_string_is_none() {
        let text = units("Keys\0");
        assert_eq!(
            read_string(property(NO_SUCH_VALUE, 12, DEVPROP_TYPE_STRING, &text)),
            None
        );
        assert_eq!(
            read_string(property(CR_BUFFER_SMALL, 0, DEVPROP_TYPE_STRING, &text)),
            None
        );
        assert_eq!(
            read_string(property(
                CR_BUFFER_SMALL,
                MAX_INTERFACE_BYTES + 1,
                DEVPROP_TYPE_STRING,
                &text
            )),
            None
        );
        let number = property(CR_BUFFER_SMALL, 12, DEVPROP_TYPE_UINT32, &text);
        assert_eq!(read_string(number), None);
    }

    /// A driver that answers the size message with `size` (or fails it with
    /// `size_code`) and the path message with `path`.
    fn driver(
        size_code: u32,
        size: u32,
        path_code: u32,
        path: &[u16],
    ) -> impl Fn(u32, usize, usize) -> u32 {
        let path = path.to_vec();
        move |message, dw1, dw2| {
            if message == DRV_QUERYDEVICEINTERFACESIZE {
                // SAFETY: `interface` passes a live `u32` at `dw1`.
                unsafe { *(dw1 as *mut u32) = size };
                return size_code;
            }
            let room = dw2 / 2;
            // SAFETY: `interface` passes a live buffer of `dw2` bytes at `dw1`.
            unsafe {
                std::ptr::copy_nonoverlapping(path.as_ptr(), dw1 as *mut u16, path.len().min(room));
            }
            path_code
        }
    }

    #[test]
    fn an_interface_path_is_what_the_driver_wrote_up_to_its_nul() {
        let path = units("\\\\?\\usb#a\0");
        assert_eq!(
            interface(driver(0, 22, 0, &path)).as_deref(),
            Some(r"\\?\usb#a")
        );
    }

    #[test]
    fn an_interface_the_driver_refuses_sizes_wrongly_or_leaves_empty_is_none() {
        let path = units("\\\\?\\usb#a\0");
        assert_eq!(interface(driver(1, 22, 0, &path)), None);
        assert_eq!(interface(driver(0, 0, 0, &path)), None);
        assert_eq!(
            interface(driver(0, MAX_INTERFACE_BYTES + 1, 0, &path)),
            None
        );
        assert_eq!(interface(driver(0, 22, 1, &path)), None);
        assert_eq!(interface(driver(0, 2, 0, &units("\0"))), None);
    }

    fn port(interface: Option<&str>, name: &str, friendly: Option<&str>) -> Port<crate::Input> {
        Port {
            index: 0,
            device: device(interface, name),
            friendly: OnceLock::from(friendly.map(str::to_string)),
            direction: PhantomData,
        }
    }

    /// A port prints as its name: the friendly name when the device has one, else the driver's.
    #[test]
    fn a_port_prints_as_its_name() {
        assert_eq!(port(None, "driver name", None).to_string(), "driver name");
        assert_eq!(
            port(None, "driver name", Some("Friendly")).to_string(),
            "Friendly"
        );
    }

    /// Ports that compare equal hash equal.
    #[test]
    fn equal_ports_hash_equal() {
        use std::hash::{BuildHasher, RandomState};
        let state = RandomState::new();
        let a = port(Some("a"), "x", None);
        let b = port(Some("a"), "x", Some("Friendly"));
        assert_eq!(a, b);
        assert_eq!(state.hash_one(&a), state.hash_one(&b));
        assert_ne!(a, port(Some("b"), "x", None));
    }
}
