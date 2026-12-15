//! The sources and destinations CoreMIDI lists, and `kMIDIPropertyUniqueID`.

use crate::error::Error;
use std::fmt;

/// A CoreMIDI object's `kMIDIPropertyUniqueID`: an `SInt32` that persists across
/// restarts and device list refreshes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UniqueId(i32);

impl UniqueId {
    /// The id with value `raw`.
    #[must_use]
    pub const fn new(raw: i32) -> Self {
        Self(raw)
    }

    /// The value.
    #[must_use]
    pub const fn get(self) -> i32 {
        self.0
    }
}

impl fmt::Display for UniqueId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// The `MIDIObjectType` of a source: `kMIDIObjectType_Source` of `MIDIServices.h`.
pub(crate) const OBJECT_TYPE_SOURCE: i32 = 2;
/// The `MIDIObjectType` of a destination: `kMIDIObjectType_Destination` of
/// `MIDIServices.h`.
pub(crate) const OBJECT_TYPE_DESTINATION: i32 = 3;

/// Checks an object CoreMIDI returned for `requested`: it has the `MIDIObjectType`
/// `expected` and reads `requested` as its unique id.
pub(crate) fn check_object(
    requested: UniqueId,
    expected: i32,
    object_type: i32,
    found: Option<UniqueId>,
) -> Result<(), Error> {
    if object_type != expected {
        return Err(Error::WrongObjectType(requested));
    }
    if found != Some(requested) {
        return Err(Error::ObjectChanged { requested, found });
    }
    Ok(())
}

#[cfg(test)]
mod find_tests {
    use super::*;

    /// An id prints as its number, which is what Audio MIDI Setup and `MIDIObjectFindByUniqueID`
    /// callers write.
    #[test]
    fn a_unique_id_prints_as_its_number() {
        assert_eq!(UniqueId::new(1234).to_string(), "1234");
        assert_eq!(UniqueId::new(-77).to_string(), "-77");
        assert_eq!(UniqueId::new(i32::MIN).to_string(), "-2147483648");
    }

    const REQUESTED: UniqueId = UniqueId::new(1234);

    /// `kMIDIObjectType_Source` is 2 and `kMIDIObjectType_Destination` is 3.
    #[test]
    fn an_object_of_the_kind_asked_for_with_the_id_asked_for_is_taken() {
        assert_eq!(
            check_object(REQUESTED, OBJECT_TYPE_SOURCE, 2, Some(REQUESTED)),
            Ok(())
        );
        assert_eq!(
            check_object(REQUESTED, OBJECT_TYPE_DESTINATION, 3, Some(REQUESTED)),
            Ok(())
        );
    }

    /// A list shift between listing and find leaves the object with another id:
    /// the find fails and names both.
    #[test]
    fn an_object_with_another_id_is_refused() {
        let other = UniqueId::new(-77);
        assert_eq!(
            check_object(REQUESTED, OBJECT_TYPE_SOURCE, 2, Some(other)),
            Err(Error::ObjectChanged {
                requested: REQUESTED,
                found: Some(other)
            })
        );
        assert_eq!(
            check_object(REQUESTED, OBJECT_TYPE_DESTINATION, 3, None),
            Err(Error::ObjectChanged {
                requested: REQUESTED,
                found: None
            })
        );
    }

    /// A source is not a destination, nor a device, entity or external endpoint.
    #[test]
    fn an_object_of_another_kind_is_refused() {
        for object_type in [-1, 0, 1, 3, 16, 17, 18, 19] {
            assert_eq!(
                check_object(REQUESTED, OBJECT_TYPE_SOURCE, object_type, Some(REQUESTED)),
                Err(Error::WrongObjectType(REQUESTED)),
                "type {object_type}"
            );
        }
        assert_eq!(
            check_object(REQUESTED, OBJECT_TYPE_DESTINATION, 2, Some(REQUESTED)),
            Err(Error::WrongObjectType(REQUESTED))
        );
    }
}

#[cfg(target_os = "macos")]
mod coremidi {
    use super::*;
    use crate::UniqueId;
    use crate::error::Operation;
    use core_foundation::base::TCFType;
    use core_foundation::string::{CFString, CFStringRef};
    use coremidi_sys::{
        ItemCount, MIDIEndpointRef, MIDIGetDestination, MIDIGetNumberOfDestinations,
        MIDIGetNumberOfSources, MIDIGetSource, MIDIObjectFindByUniqueID,
        MIDIObjectGetIntegerProperty, MIDIObjectGetStringProperty, MIDIObjectRef, MIDIObjectType,
        kMIDIPropertyDisplayName, kMIDIPropertyName, kMIDIPropertyProtocolID,
        kMIDIPropertyUniqueID,
    };
    use std::marker::PhantomData;
    use std::ptr;
    use tutti_ump::reserved::MaybeReserved;
    use tutti_ump::stream::Protocol;

    impl UniqueId {
        /// The id of `object`, `None` for the null reference (an endpoint with no
        /// source or no destination) or an object that has none.
        pub(crate) fn of(object: MIDIObjectRef) -> Option<Self> {
            if object == 0 {
                return None;
            }
            let mut id: i32 = 0;
            // SAFETY: `kMIDIPropertyUniqueID` is a constant CFString CoreMIDI exports,
            // and `id` is a valid out-pointer for the call. A stale reference makes the
            // call return an error status, which reads as `None`.
            let status =
                unsafe { MIDIObjectGetIntegerProperty(object, kMIDIPropertyUniqueID, &mut id) };
            (status == 0).then_some(Self::new(id))
        }
    }

    mod sealed {
        /// The `MIDIObjectType` of the objects of one kind. Nameable only in this
        /// crate, so no other crate can mark an endpoint as a kind CoreMIDI lacks.
        pub trait Sealed {
            /// The `MIDIObjectType` an endpoint of this kind has.
            const OBJECT_TYPE: i32;
        }
    }

    /// Which end of a connection an [`Endpoint`] is: [`Source`] or [`Destination`].
    /// Sealed.
    pub trait EndpointKind: sealed::Sealed {}

    /// The marker of a source: what a device sends from, which an
    /// [`Input`](crate::Input) connects to.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct Source;

    /// The marker of a destination: what a device receives at, which an
    /// [`Output`](crate::Output) sends to.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct Destination;

    impl sealed::Sealed for Source {
        const OBJECT_TYPE: i32 = OBJECT_TYPE_SOURCE;
    }

    impl sealed::Sealed for Destination {
        const OBJECT_TYPE: i32 = OBJECT_TYPE_DESTINATION;
    }

    impl EndpointKind for Source {}
    impl EndpointKind for Destination {}

    /// A source or destination CoreMIDI listed or was asked for by id, as `K` says.
    ///
    /// It owns its object reference privately and has no list position. The
    /// reference is CoreMIDI's, valid until the endpoint is removed; a read after
    /// that returns `None`, or the value of another object if CoreMIDI reuses the
    /// reference.
    ///
    /// A source is what [`Input::connect`](crate::Input::connect) takes and a
    /// destination is what [`Output::send`](crate::Output::send) takes; the
    /// other kind does not compile.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct Endpoint<K: EndpointKind> {
        reference: MIDIEndpointRef,
        id: UniqueId,
        kind: PhantomData<K>,
    }

    impl<K: EndpointKind> Endpoint<K> {
        /// The endpoint at `reference`, with the id it reads; `None` for the null
        /// reference or an object with no id.
        pub(crate) fn of(reference: MIDIEndpointRef) -> Option<Self> {
            Some(Self {
                reference,
                id: UniqueId::of(reference)?,
                kind: PhantomData,
            })
        }

        /// The endpoint's object reference, for a call that takes an endpoint.
        pub(crate) fn reference(&self) -> MIDIEndpointRef {
            self.reference
        }

        /// Its `kMIDIPropertyUniqueID`, read when it was listed or found.
        #[must_use]
        pub fn id(&self) -> UniqueId {
            self.id
        }

        /// The endpoint's name (`kMIDIPropertyName`); `None` when it is not a
        /// non-empty string. `MIDIServices.h` recommends displaying only this name when
        /// it is unique among the endpoints, and prepending the device's when it is not;
        /// [`display_name`](Self::display_name) is that combination.
        #[must_use]
        pub fn name(&self) -> Option<String> {
            // SAFETY: the property name is a constant CFString CoreMIDI exports.
            string_property(self.reference, unsafe { kMIDIPropertyName })
        }

        /// The user-visible name Apple recommends (`kMIDIPropertyDisplayName`: "by
        /// combining the device and endpoint names"); `None` when it is not a non-empty
        /// string.
        #[must_use]
        pub fn display_name(&self) -> Option<String> {
            // SAFETY: the property name is a constant CFString CoreMIDI exports.
            string_property(self.reference, unsafe { kMIDIPropertyDisplayName })
        }

        /// The Protocol `kMIDIPropertyProtocolID` names: 1 (`kMIDIProtocol_1_0`) is
        /// MIDI 1.0, 2 (`kMIDIProtocol_2_0`) is MIDI 2.0 and any other value is
        /// reserved; `None` when the endpoint does not report one.
        #[must_use]
        pub fn protocol(&self) -> Option<MaybeReserved<Protocol>> {
            let mut value: i32 = 0;
            // SAFETY: `kMIDIPropertyProtocolID` is a constant CFString CoreMIDI
            // exports and `value` is a valid out-pointer; a stale reference or an
            // absent property returns an error status, which reads as `None`.
            let status = unsafe {
                MIDIObjectGetIntegerProperty(self.reference, kMIDIPropertyProtocolID, &mut value)
            };
            (status == 0).then(|| MaybeReserved::from_raw(u8::try_from(value).unwrap_or(u8::MAX)))
        }
    }

    /// `object`'s string property `property`, `None` when it has none or it is empty.
    fn string_property(object: MIDIObjectRef, property: CFStringRef) -> Option<String> {
        let mut value: CFStringRef = ptr::null();
        // SAFETY: `property` is a CFString CoreMIDI exports and `value` is a valid
        // out-pointer. A stale reference or an absent property returns an error
        // status and leaves `value` null.
        let status = unsafe { MIDIObjectGetStringProperty(object, property, &mut value) };
        if status != 0 || value.is_null() {
            return None;
        }
        // SAFETY: the call returned a CFString it created for the caller (CoreMIDI's
        // `Get...Property` functions follow the Create rule), which this takes over
        // and releases once.
        let text = unsafe { CFString::wrap_under_create_rule(value) }.to_string();
        (!text.is_empty()).then_some(text)
    }

    /// The sources CoreMIDI lists now. A device that comes or goes while this runs
    /// may be missing from the list, never paired with another's id.
    ///
    /// A source whose [`UniqueId`] cannot be read is left out. `MIDIServices.h` says
    /// for `kMIDIPropertyUniqueID` that "the system assigns unique ID's to all objects",
    /// so a failed read means the object was removed since `MIDIGetSource` returned it.
    #[must_use]
    pub fn sources() -> Vec<Endpoint<Source>> {
        // SAFETY: a plain query.
        let count = unsafe { MIDIGetNumberOfSources() };
        (0..count)
            .filter_map(|index: ItemCount| {
                // SAFETY: a plain query; an index past the list (it shrank) returns
                // 0, the null reference, which `Endpoint::of` reads as `None`.
                let reference = unsafe { MIDIGetSource(index) };
                Endpoint::of(reference)
            })
            .collect()
    }

    /// The destinations CoreMIDI lists now, as [`sources`] lists sources, and a destination
    /// whose [`UniqueId`] cannot be read is left out for the same reason.
    #[must_use]
    pub fn destinations() -> Vec<Endpoint<Destination>> {
        // SAFETY: a plain query.
        let count = unsafe { MIDIGetNumberOfDestinations() };
        (0..count)
            .filter_map(|index: ItemCount| {
                // SAFETY: as in `sources`.
                let reference = unsafe { MIDIGetDestination(index) };
                Endpoint::of(reference)
            })
            .collect()
    }

    /// The source with unique id `id`.
    ///
    /// # Errors
    ///
    /// [`Error::Os`] from `MIDIObjectFindByUniqueID` when no object has the id
    /// (`kMIDIObjectNotFound`, -10842), [`Error::WrongObjectType`] when it is not a
    /// source, and [`Error::ObjectChanged`] when the object reads another id.
    pub fn find_source(id: UniqueId) -> Result<Endpoint<Source>, Error> {
        find(id)
    }

    /// The destination with unique id `id`.
    ///
    /// # Errors
    ///
    /// As [`find_source`], for a destination.
    pub fn find_destination(id: UniqueId) -> Result<Endpoint<Destination>, Error> {
        find(id)
    }

    fn find<K: EndpointKind>(id: UniqueId) -> Result<Endpoint<K>, Error> {
        let mut object: MIDIObjectRef = 0;
        let mut object_type: MIDIObjectType = 0;
        // SAFETY: `object` and `object_type` are valid out-pointers; an id no object
        // has returns an error status.
        let status = unsafe { MIDIObjectFindByUniqueID(id.get(), &mut object, &mut object_type) };
        Error::check(Operation::MIDIObjectFindByUniqueID, status)?;
        if object == 0 {
            return Err(Error::NoObject(Operation::MIDIObjectFindByUniqueID));
        }
        check_object(id, K::OBJECT_TYPE, object_type, UniqueId::of(object))?;
        Ok(Endpoint {
            reference: object,
            id,
            kind: PhantomData,
        })
    }

    #[cfg(test)]
    mod endpoint_tests {
        use super::*;

        /// The `MIDIObjectType` literals the endpoint check compares with are
        /// coremidi-sys's `kMIDIObjectType_*` (the literals stay so the OS-free
        /// tests build off macOS).
        #[test]
        fn the_object_type_literals_are_coremidi_sys_constants() {
            assert_eq!(OBJECT_TYPE_SOURCE, coremidi_sys::kMIDIObjectType_Source);
            assert_eq!(
                OBJECT_TYPE_DESTINATION,
                coremidi_sys::kMIDIObjectType_Destination
            );
        }
        use crate::client::test_client;
        use crate::{VirtualDestination, VirtualSource};

        /// The null reference has no id, so no endpoint is made of it (a listing never
        /// yields it), and a find that finds no object (`find` fails) never reaches
        /// the id check.
        #[test]
        fn the_null_reference_has_no_endpoint() {
            assert_eq!(Endpoint::<Source>::of(0), None);
            assert_eq!(Endpoint::<Destination>::of(0), None);
            assert_eq!(UniqueId::of(0), None);
        }

        /// A name no other endpoint, test or process has: the process id and a count.
        fn unique_name() -> String {
            use std::sync::atomic::{AtomicU64, Ordering};
            static NEXT: AtomicU64 = AtomicU64::new(0);
            format!(
                "tutti-core-midi-ports-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )
        }

        fn source() -> VirtualSource {
            VirtualSource::new(test_client(), &unique_name(), Protocol::Midi2).expect("CoreMIDI")
        }

        fn destination() -> VirtualDestination {
            VirtualDestination::new(test_client(), &unique_name(), Protocol::Midi2, |_| {})
                .expect("CoreMIDI")
        }

        /// An id no endpoint has fails `MIDIObjectFindByUniqueID` with
        /// `kMIDIObjectNotFound` (-10842), never yields another device: the id is the
        /// one of a source this test created and disposed, a destination's likewise.
        #[test]
        fn an_id_no_endpoint_has_is_missing() {
            let (created_source, created_destination) = (source(), destination());
            let source_id = created_source.endpoint().id();
            let destination_id = created_destination.endpoint().id();
            drop((created_source, created_destination));
            let missing = Error::Os {
                operation: Operation::MIDIObjectFindByUniqueID,
                code: -10842,
            };
            for id in [source_id, destination_id] {
                assert_eq!(find_source(id).map(drop), Err(missing.clone()));
                assert_eq!(find_destination(id).map(drop), Err(missing.clone()));
            }
        }

        /// `name` reads `kMIDIPropertyName`, the name the endpoint was created with, and
        /// `display_name` reads `kMIDIPropertyDisplayName`, which is some string.
        #[test]
        fn an_endpoint_reads_the_name_it_was_created_with() {
            let name = unique_name();
            let made = VirtualSource::new(test_client(), &name, Protocol::Midi2).expect("CoreMIDI");
            assert_eq!(made.endpoint().name(), Some(name));
            assert!(made.endpoint().display_name().is_some());
        }

        /// An endpoint is found again by its id as the same endpoint, and as the kind
        /// it was made as: a source is not a destination.
        #[test]
        fn a_listed_endpoint_is_taken_again_by_its_id() {
            let (made_source, made_destination) = (source(), destination());
            let source = made_source.endpoint();
            assert_eq!(find_source(source.id()), Ok(source));
            assert_eq!(
                find_destination(source.id()).map(drop),
                Err(Error::WrongObjectType(source.id()))
            );
            let destination = made_destination.endpoint();
            assert_eq!(find_destination(destination.id()), Ok(destination));
            assert_eq!(
                find_source(destination.id()).map(drop),
                Err(Error::WrongObjectType(destination.id()))
            );
        }
    }
}

#[cfg(target_os = "macos")]
pub use coremidi::*;
