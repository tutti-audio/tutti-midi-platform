//! The sources and destinations CoreMIDI lists, and `kMIDIPropertyUniqueID`.

use crate::error::Error;
use crate::unique_id::UniqueId;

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
        pub(crate) fn from_object(object: MIDIObjectRef) -> Option<Self> {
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

    /// Which way an [`Endpoint`] goes: [`Source`] or [`Destination`]. Sealed.
    pub trait EndpointKind: sealed::Sealed {}

    /// Marks an [`Endpoint`] as a source: what a device sends from, which an
    /// [`Input`](crate::Input) connects to.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct Source;

    /// Marks an [`Endpoint`] as a destination: what a device receives at, which an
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

    /// A source or a destination that Core MIDI listed, or found by its id.
    ///
    /// `K` says which. A source is what [`Input::connect`](crate::Input::connect) takes and a
    /// destination is what [`Output::send`](crate::Output::send) takes, and the other does not
    /// compile.
    ///
    /// It is valid until the endpoint is removed. After that a read returns `None`, or the value of
    /// another object if Core MIDI reuses the reference.
    ///
    /// To keep an endpoint across restarts, store its [`id`](Self::id) and find it again with
    /// [`find_source`] or [`find_destination`].
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_core_midi::destinations;
    ///
    /// for destination in destinations() {
    ///     println!("{} {:?}", destination.id(), destination.display_name());
    /// }
    /// ```
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct Endpoint<K: EndpointKind> {
        reference: MIDIEndpointRef,
        id: UniqueId,
        kind: PhantomData<K>,
    }

    impl<K: EndpointKind> Endpoint<K> {
        /// The endpoint at `reference`, with the id it reads; `None` for the null
        /// reference or an object with no id.
        pub(crate) fn from_reference(reference: MIDIEndpointRef) -> Option<Self> {
            Some(Self {
                reference,
                id: UniqueId::from_object(reference)?,
                kind: PhantomData,
            })
        }

        /// The endpoint's object reference, for a call that takes an endpoint.
        pub(crate) fn reference(&self) -> MIDIEndpointRef {
            self.reference
        }

        /// Returns its `kMIDIPropertyUniqueID`, read when it was listed or found.
        #[must_use]
        pub fn id(&self) -> UniqueId {
            self.id
        }

        /// Returns the endpoint's name (`kMIDIPropertyName`), or `None` when it has none.
        ///
        /// `MIDIServices.h` recommends showing this name alone when no other endpoint has it, and adding
        /// the device's when one does. [`display_name`](Self::display_name) is that combination.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_core_midi::sources;
        ///
        /// for source in sources() {
        ///     // "Port 1" may belong to two devices; the display name tells them apart.
        ///     println!("{:?} / {:?}", source.name(), source.display_name());
        /// }
        /// ```
        #[must_use]
        pub fn name(&self) -> Option<String> {
            // SAFETY: the property name is a constant CFString CoreMIDI exports.
            string_property(self.reference, unsafe { kMIDIPropertyName })
        }

        /// Returns the name to show a user (`kMIDIPropertyDisplayName`, the device's and the endpoint's
        /// combined), or `None` when there is none.
        ///
        /// See [`name`](Self::name) for an example.
        #[must_use]
        pub fn display_name(&self) -> Option<String> {
            // SAFETY: the property name is a constant CFString CoreMIDI exports.
            string_property(self.reference, unsafe { kMIDIPropertyDisplayName })
        }

        /// Returns the protocol the endpoint reports (`kMIDIPropertyProtocolID`), or `None` if it reports
        /// none.
        ///
        /// 1 (`kMIDIProtocol_1_0`) is MIDI 1.0, 2 (`kMIDIProtocol_2_0`) is MIDI 2.0, and any other value
        /// is reserved.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_core_midi::destinations;
        /// use tutti_ump::reserved::MaybeReserved;
        /// use tutti_ump::stream::Protocol;
        ///
        /// let midi2 = destinations()
        ///     .into_iter()
        ///     .find(|endpoint| endpoint.protocol() == Some(MaybeReserved::Value(Protocol::Midi2)));
        /// ```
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

    /// Returns the sources Core MIDI lists now.
    ///
    /// A device that comes or goes while this runs may be missing, but is never paired with another's
    /// id. A source whose [`UniqueId`] cannot be read is left out: `MIDIServices.h` says every object
    /// has one, so it was removed meanwhile.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// for source in tutti_core_midi::sources() {
    ///     println!("{:?}", source.display_name());
    /// }
    /// ```
    #[must_use]
    pub fn sources() -> Vec<Endpoint<Source>> {
        // SAFETY: a plain query.
        let count = unsafe { MIDIGetNumberOfSources() };
        (0..count)
            .filter_map(|index: ItemCount| {
                // SAFETY: a plain query; an index past the list (it shrank) returns
                // 0, the null reference, which `Endpoint::from_reference` reads as `None`.
                let reference = unsafe { MIDIGetSource(index) };
                Endpoint::from_reference(reference)
            })
            .collect()
    }

    /// Returns the destinations Core MIDI lists now, as [`sources`] does for sources.
    ///
    /// See [`Endpoint`] for an example.
    #[must_use]
    pub fn destinations() -> Vec<Endpoint<Destination>> {
        // SAFETY: a plain query.
        let count = unsafe { MIDIGetNumberOfDestinations() };
        (0..count)
            .filter_map(|index: ItemCount| {
                // SAFETY: as in `sources`.
                let reference = unsafe { MIDIGetDestination(index) };
                Endpoint::from_reference(reference)
            })
            .collect()
    }

    /// Returns the source with unique id `id`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Os`] from `MIDIObjectFindByUniqueID` when no object has the id
    /// (`kMIDIObjectNotFound`, -10842), [`Error::WrongObjectType`] when the object is not a source,
    /// and [`Error::ObjectChanged`] when it now reads another id.
    ///
    /// [`Error::is_object_not_found`] is `true` for all three.
    ///
    /// # Examples
    ///
    /// Connecting again to the device used last time:
    ///
    /// ```no_run
    /// use tutti_core_midi::{Endpoint, Error, Source, UniqueId, find_source};
    ///
    /// fn last_used(stored: i32) -> Result<Option<Endpoint<Source>>, Error> {
    ///     match find_source(UniqueId::new(stored)) {
    ///         Ok(source) => Ok(Some(source)),
    ///         // It is not plugged in.
    ///         Err(error) if error.is_object_not_found() => Ok(None),
    ///         Err(error) => Err(error),
    ///     }
    /// }
    /// ```
    pub fn find_source(id: UniqueId) -> Result<Endpoint<Source>, Error> {
        find(id)
    }

    /// Returns the destination with unique id `id`, as [`find_source`] does for a source.
    ///
    /// # Errors
    ///
    /// As [`find_source`], for a destination.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_core_midi::{UniqueId, find_destination};
    ///
    /// let synth = find_destination(UniqueId::new(-1_290_301))?;
    /// println!("{:?}", synth.display_name());
    /// # Ok::<(), tutti_core_midi::Error>(())
    /// ```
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
        check_object(
            id,
            K::OBJECT_TYPE,
            object_type,
            UniqueId::from_object(object),
        )?;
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
            assert_eq!(Endpoint::<Source>::from_reference(0), None);
            assert_eq!(Endpoint::<Destination>::from_reference(0), None);
            assert_eq!(UniqueId::from_object(0), None);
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
