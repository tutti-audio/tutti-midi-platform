//! What a CoreMIDI client notification says, and whether it changes the device list.

use crate::unique_id::UniqueId;

/// What kind of object a notification names (`MIDIObjectType` of `MIDIServices.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ObjectType {
    /// `kMIDIObjectType_Other` (-1).
    Other,
    /// `kMIDIObjectType_Device` (0).
    Device,
    /// `kMIDIObjectType_Entity` (1).
    Entity,
    /// `kMIDIObjectType_Source` (2).
    Source,
    /// `kMIDIObjectType_Destination` (3).
    Destination,
    /// `kMIDIObjectType_ExternalDevice` (0x10).
    ExternalDevice,
    /// `kMIDIObjectType_ExternalEntity` (0x11).
    ExternalEntity,
    /// `kMIDIObjectType_ExternalSource` (0x12).
    ExternalSource,
    /// `kMIDIObjectType_ExternalDestination` (0x13).
    ExternalDestination,
    /// A value `MIDIServices.h` does not define.
    Unknown(i32),
}

impl ObjectType {
    /// Returns the type with `MIDIObjectType` value `raw`.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_core_midi::ObjectType;
    ///
    /// assert_eq!(ObjectType::from_raw(2), ObjectType::Source);
    /// assert_eq!(ObjectType::from_raw(99), ObjectType::Unknown(99));
    /// ```
    #[must_use]
    pub const fn from_raw(raw: i32) -> Self {
        match raw {
            -1 => Self::Other,
            0 => Self::Device,
            1 => Self::Entity,
            2 => Self::Source,
            3 => Self::Destination,
            0x10 => Self::ExternalDevice,
            0x11 => Self::ExternalEntity,
            0x12 => Self::ExternalSource,
            0x13 => Self::ExternalDestination,
            _ => Self::Unknown(raw),
        }
    }
}

/// An object that a notification names: its `MIDIObjectRef` and type.
///
/// The reference is valid only while the object exists. For a removed object it names nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Object {
    /// The `MIDIObjectRef`.
    pub reference: u32,
    /// The object's type.
    pub object_type: ObjectType,
}

/// A `MIDIObjectAddRemoveNotification`: the object that was added or removed and its parent.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ObjectAddRemove {
    /// `parent`, the parent of the added or removed object: `None` when it is NULL
    /// (`parentType` is undefined then).
    pub parent: Option<Object>,
    /// `child`, the added or removed object.
    pub child: Object,
}

/// A `MIDIObjectPropertyChangeNotification`: the object whose property changed and the
/// property's name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ObjectPropertyChange {
    /// `object`, the object whose property has changed.
    pub object: Object,
    /// `propertyName`, the name of the changed property (`kMIDIPropertyName` and the
    /// like).
    pub property_name: String,
}

/// The `MIDIUMPEndpoint` a UMP notification names, by the ids of its source and destination.
///
/// The ids are read when the notification is delivered. A `MIDIEndpointRef` of an endpoint
/// that is gone may no longer be valid (`MIDIUMPEndpointManager.h`, for
/// `MIDIUMPEndpointWasRemovedNotification`), so a removed endpoint may have none.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UmpEndpoint {
    /// The unique id of the endpoint's `MIDISource`, when it has one that reads.
    pub source: Option<UniqueId>,
    /// The unique id of the endpoint's `MIDIDestination`, when it has one that reads.
    pub destination: Option<UniqueId>,
}

/// A `MIDIUMPFunctionBlockWasUpdatedNotification`: the Function Block that changed and the
/// endpoint it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UmpFunctionBlockUpdate {
    /// The block's `UMPEndpoint`: `None` when the block names none.
    pub endpoint: Option<UmpEndpoint>,
    /// The block's `functionBlockID`.
    pub function_block_id: u8,
}

/// A change in the MIDI setup, as the client's closure receives it.
///
/// It is a `MIDINotification` with its payload, or one of the four notifications of
/// `MIDIUMPEndpointManager`. To keep a device list current, see
/// [`is_endpoint_change`](Self::is_endpoint_change).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Notification {
    /// `kMIDIMsgSetupChanged`: some aspect of the MIDI setup changed. No data.
    /// A program that handles the messages that name what changed (object added and removed,
    /// property changed, the Thru connection and serial port owner notices) has no need of this
    /// one (`MIDIServices.h`).
    SetupChanged,
    /// `kMIDIMsgObjectAdded`: a device, entity or endpoint was added.
    ObjectAdded(ObjectAddRemove),
    /// `kMIDIMsgObjectRemoved`: a device, entity or endpoint was removed.
    ObjectRemoved(ObjectAddRemove),
    /// `kMIDIMsgPropertyChanged`: an object's property changed.
    PropertyChanged(ObjectPropertyChange),
    /// `kMIDIMsgThruConnectionsChanged`: a persistent MIDI Thru connection was created
    /// or destroyed. No data.
    ThruConnectionsChanged,
    /// `kMIDIMsgSerialPortOwnerChanged`. No data.
    SerialPortOwnerChanged,
    /// `kMIDIMsgIOError` (`MIDIIOErrorNotification`): a driver I/O error occurred.
    IoError {
        /// `driverDevice`, the `MIDIDeviceRef` of the driver's device.
        driver_device: u32,
        /// `errorCode`, an `OSStatus`.
        error_code: i32,
    },
    /// `MIDIUMPEndpointWasAddedNotification`: a UMP Endpoint was discovered.
    UmpEndpointAdded(UmpEndpoint),
    /// `MIDIUMPEndpointWasRemovedNotification`: a UMP Endpoint is no longer
    /// available.
    UmpEndpointRemoved(UmpEndpoint),
    /// `MIDIUMPEndpointWasUpdatedNotification`: a UMP Endpoint updated its stream
    /// configuration or changed the state of one of its Function Blocks.
    UmpEndpointUpdated(UmpEndpoint),
    /// `MIDIUMPFunctionBlockWasUpdatedNotification`: a Function Block's enabled
    /// state, Group configuration, UI hint or MIDI 1.0 status changed.
    UmpFunctionBlockUpdated(UmpFunctionBlockUpdate),
    /// Any other `messageID`, or a message too short for the structure its `messageID`
    /// names (`messageSize`), which this crate does not read.
    Other {
        /// The `messageID`.
        message_id: i32,
    },
}

impl Notification {
    /// Returns `true` if a list of sources, destinations or UMP Endpoints read before may be out of
    /// date.
    ///
    /// That is:
    ///
    /// - a source or destination added or removed;
    /// - a property changed on a source, a destination or an object of no named type;
    /// - any of the four UMP notifications.
    ///
    /// [`SetupChanged`](Self::SetupChanged) does not count: `MIDIServices.h` says to ignore it when
    /// the added, removed and changed notices are handled. A caller that does not handle those reads
    /// it itself. A device or entity added or removed has notices for its endpoints too.
    ///
    /// # Platform-specific behavior
    ///
    /// On macOS 26.6 the UMP Endpoint and Function Block objects are of type
    /// [`Other`](ObjectType::Other), and a block's enabled state changed only that way, with no UMP
    /// notification.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_core_midi::{Notification, Object, ObjectAddRemove, ObjectType};
    ///
    /// let plugged_in = Notification::ObjectAdded(ObjectAddRemove {
    ///     parent: None,
    ///     child: Object { reference: 1, object_type: ObjectType::Source },
    /// });
    /// assert!(plugged_in.is_endpoint_change());
    /// assert!(!Notification::SetupChanged.is_endpoint_change());
    /// ```
    #[must_use]
    pub const fn is_endpoint_change(&self) -> bool {
        match self {
            Self::ObjectAdded(change) | Self::ObjectRemoved(change) => matches!(
                change.child.object_type,
                ObjectType::Source | ObjectType::Destination
            ),
            Self::PropertyChanged(change) => matches!(
                change.object.object_type,
                ObjectType::Source | ObjectType::Destination | ObjectType::Other
            ),
            Self::UmpEndpointAdded(_)
            | Self::UmpEndpointRemoved(_)
            | Self::UmpEndpointUpdated(_)
            | Self::UmpFunctionBlockUpdated(_) => true,
            _ => false,
        }
    }
}

#[cfg(test)]
mod notification_tests {
    use super::*;

    fn object(object_type: ObjectType) -> Object {
        Object {
            reference: 1,
            object_type,
        }
    }

    fn add_remove(object_type: ObjectType) -> ObjectAddRemove {
        ObjectAddRemove {
            parent: None,
            child: object(object_type),
        }
    }

    fn changed(object_type: ObjectType) -> Notification {
        Notification::PropertyChanged(ObjectPropertyChange {
            object: object(object_type),
            property_name: "name".to_owned(),
        })
    }

    const UMP: UmpEndpoint = UmpEndpoint {
        source: None,
        destination: None,
    };

    /// A source or a destination added, removed or changed reaches the listing, and so does
    /// a change of an object of no named type and each UMP notification; a device or an
    /// entity, the setup change that accompanies the others, a thru, serial port or I/O
    /// notification, and an unread one do not.
    #[test]
    fn only_endpoint_notifications_change_endpoints() {
        let mut yes = vec![
            Notification::UmpEndpointAdded(UMP),
            Notification::UmpEndpointRemoved(UMP),
            Notification::UmpEndpointUpdated(UMP),
            Notification::UmpFunctionBlockUpdated(UmpFunctionBlockUpdate {
                endpoint: None,
                function_block_id: 1,
            }),
        ];
        let mut no = vec![
            Notification::SetupChanged,
            Notification::ThruConnectionsChanged,
            Notification::SerialPortOwnerChanged,
            Notification::IoError {
                driver_device: 1,
                error_code: -1,
            },
            Notification::Other { message_id: 0x1000 },
        ];
        for kind in [ObjectType::Source, ObjectType::Destination] {
            yes.push(Notification::ObjectAdded(add_remove(kind)));
            yes.push(Notification::ObjectRemoved(add_remove(kind)));
            yes.push(changed(kind));
        }
        yes.push(changed(ObjectType::Other));
        for kind in [
            ObjectType::Device,
            ObjectType::Entity,
            ObjectType::ExternalSource,
        ] {
            no.push(changed(kind));
            no.push(Notification::ObjectAdded(add_remove(kind)));
            no.push(Notification::ObjectRemoved(add_remove(kind)));
        }
        // An object of no named type is added with no endpoint.
        no.push(Notification::ObjectAdded(add_remove(ObjectType::Other)));
        for notification in yes {
            assert!(notification.is_endpoint_change(), "{notification:?}");
        }
        for notification in no {
            assert!(!notification.is_endpoint_change(), "{notification:?}");
        }
    }

    /// `MIDIObjectType` values of `MIDIServices.h`; any other value is kept.
    #[test]
    fn object_types_are_the_values_of_midi_services_h() {
        let types = [
            (-1, ObjectType::Other),
            (0, ObjectType::Device),
            (1, ObjectType::Entity),
            (2, ObjectType::Source),
            (3, ObjectType::Destination),
            (0x10, ObjectType::ExternalDevice),
            (0x11, ObjectType::ExternalEntity),
            (0x12, ObjectType::ExternalSource),
            (0x13, ObjectType::ExternalDestination),
            (4, ObjectType::Unknown(4)),
            (i32::MIN, ObjectType::Unknown(i32::MIN)),
        ];
        for (raw, expected) in types {
            assert_eq!(ObjectType::from_raw(raw), expected, "type {raw}");
        }
    }
}

#[cfg(target_os = "macos")]
mod coremidi {
    use super::*;
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use coremidi_sys::{
        MIDIIOErrorNotification, MIDINotification, MIDIObjectAddRemoveNotification,
        MIDIObjectPropertyChangeNotification,
    };

    impl Notification {
        /// The notification `message` is, with the payload its `messageID` names.
        ///
        /// A message shorter than that payload's structure (`messageSize`), or a
        /// property change with no name, is [`Other`](Self::Other) with its `messageID`.
        ///
        /// # Safety
        ///
        /// - `message` must point to a `MIDINotification` of `messageSize` bytes that stays valid for
        ///   the call, as `MIDINotifyProc` passes it.
        /// - A `propertyName` in it that is not null must be a live `CFStringRef`.
        ///
        /// Breaking either is undefined behavior.
        pub(crate) unsafe fn from_raw(message: *const MIDINotification) -> Self {
            // SAFETY: the caller's contract: the header is valid for the call.
            let MIDINotification {
                messageID: id,
                messageSize: size,
            } = unsafe { *message };
            let size = size as usize;
            let object = |reference, object_type| Object {
                reference,
                object_type: ObjectType::from_raw(object_type),
            };
            match id {
                1 => Self::SetupChanged,
                2 | 3 if size >= size_of::<MIDIObjectAddRemoveNotification>() => {
                    // SAFETY: `messageSize` covers the structure `messageID` 2 and 3 name.
                    let m = unsafe { &*message.cast::<MIDIObjectAddRemoveNotification>() };
                    let payload = ObjectAddRemove {
                        parent: (m.parent != 0).then(|| object(m.parent, m.parentType)),
                        child: object(m.child, m.childType),
                    };
                    if id == 2 {
                        Self::ObjectAdded(payload)
                    } else {
                        Self::ObjectRemoved(payload)
                    }
                }
                4 if size >= size_of::<MIDIObjectPropertyChangeNotification>() => {
                    // SAFETY: `messageSize` covers the structure `messageID` 4 names.
                    let m = unsafe { &*message.cast::<MIDIObjectPropertyChangeNotification>() };
                    if m.propertyName.is_null() {
                        return Self::Other { message_id: id };
                    }
                    // SAFETY: the name is a live CFString CoreMIDI owns; the get rule
                    // retains it for the copy.
                    let name = unsafe { CFString::wrap_under_get_rule(m.propertyName) };
                    Self::PropertyChanged(ObjectPropertyChange {
                        object: object(m.object, m.objectType),
                        property_name: name.to_string(),
                    })
                }
                5 => Self::ThruConnectionsChanged,
                6 => Self::SerialPortOwnerChanged,
                7 if size >= size_of::<MIDIIOErrorNotification>() => {
                    // SAFETY: `messageSize` covers the structure `messageID` 7 names.
                    let m = unsafe { &*message.cast::<MIDIIOErrorNotification>() };
                    Self::IoError {
                        driver_device: m.driverDevice,
                        error_code: m.errorCode,
                    }
                }
                _ => Self::Other { message_id: id },
            }
        }
    }

    #[cfg(test)]
    mod decoding_tests {
        use super::*;
        use core_foundation::string::CFStringRef;
        use std::ptr;

        fn decode<T>(message: &T) -> Notification {
            // SAFETY: every `T` here starts with a `MIDINotification` header and is
            // valid for the call; the property name is a live CFString or null.
            unsafe { Notification::from_raw(ptr::from_ref(message).cast()) }
        }

        fn add_remove(id: i32, parent: u32) -> MIDIObjectAddRemoveNotification {
            MIDIObjectAddRemoveNotification {
                messageID: id,
                messageSize: size_of::<MIDIObjectAddRemoveNotification>() as u32,
                parent,
                parentType: 0,
                child: 7,
                childType: 2,
            }
        }

        fn property(name: CFStringRef) -> MIDIObjectPropertyChangeNotification {
            MIDIObjectPropertyChangeNotification {
                messageID: 4,
                messageSize: size_of::<MIDIObjectPropertyChangeNotification>() as u32,
                object: 9,
                objectType: 0x10,
                propertyName: name,
            }
        }

        /// The messages with no data read as their variant whatever else follows, and
        /// an id `MIDIServices.h` does not define is `Other` with the id.
        #[test]
        fn a_message_with_no_data_is_its_variant() {
            let header = |id| MIDINotification {
                messageID: id,
                messageSize: size_of::<MIDINotification>() as u32,
            };
            let expected = [
                (1, Notification::SetupChanged),
                (5, Notification::ThruConnectionsChanged),
                (6, Notification::SerialPortOwnerChanged),
                (0x1000, Notification::Other { message_id: 0x1000 }),
                (0, Notification::Other { message_id: 0 }),
                (-1, Notification::Other { message_id: -1 }),
                (
                    i32::MAX,
                    Notification::Other {
                        message_id: i32::MAX,
                    },
                ),
            ];
            for (id, notification) in expected {
                assert_eq!(decode(&header(id)), notification, "id {id}");
            }
        }

        /// An object added or removed carries its child, its parent and their types; a
        /// NULL parent is `None`, whatever type the structure holds for it.
        #[test]
        fn an_added_or_removed_object_carries_its_child_and_parent() {
            let child = Object {
                reference: 7,
                object_type: ObjectType::Source,
            };
            let parent = Object {
                reference: 3,
                object_type: ObjectType::Device,
            };
            assert_eq!(
                decode(&add_remove(2, 3)),
                Notification::ObjectAdded(ObjectAddRemove {
                    parent: Some(parent),
                    child
                })
            );
            assert_eq!(
                decode(&add_remove(3, 3)),
                Notification::ObjectRemoved(ObjectAddRemove {
                    parent: Some(parent),
                    child
                })
            );
            let orphan = MIDIObjectAddRemoveNotification {
                parentType: 99,
                ..add_remove(2, 0)
            };
            assert_eq!(
                decode(&orphan),
                Notification::ObjectAdded(ObjectAddRemove {
                    parent: None,
                    child
                })
            );
        }

        /// A property change carries the object, its type and the property's name.
        #[test]
        fn a_property_change_carries_the_object_and_the_property_name() {
            let name = CFString::new("name");
            assert_eq!(
                decode(&property(name.as_concrete_TypeRef())),
                Notification::PropertyChanged(ObjectPropertyChange {
                    object: Object {
                        reference: 9,
                        object_type: ObjectType::ExternalDevice,
                    },
                    property_name: "name".to_owned(),
                })
            );
        }

        /// A driver I/O error carries its device and `OSStatus`.
        #[test]
        fn an_io_error_carries_its_device_and_status() {
            let message = MIDIIOErrorNotification {
                messageID: 7,
                messageSize: size_of::<MIDIIOErrorNotification>() as u32,
                driverDevice: 5,
                errorCode: -10830,
            };
            assert_eq!(
                decode(&message),
                Notification::IoError {
                    driver_device: 5,
                    error_code: -10830
                }
            );
        }

        /// The literal ids and types this crate matches on are coremidi-sys's
        /// `kMIDIMsg*` and `kMIDIObjectType_*` (the literals stay so the OS-free
        /// tests build off macOS).
        #[test]
        fn the_literal_ids_are_coremidi_sys_constants() {
            use coremidi_sys::{
                kMIDIMsgIOError, kMIDIMsgObjectAdded, kMIDIMsgObjectRemoved,
                kMIDIMsgPropertyChanged, kMIDIMsgSerialPortOwnerChanged, kMIDIMsgSetupChanged,
                kMIDIMsgThruConnectionsChanged, kMIDIObjectType_Destination,
                kMIDIObjectType_Device, kMIDIObjectType_Entity,
                kMIDIObjectType_ExternalDestination, kMIDIObjectType_ExternalDevice,
                kMIDIObjectType_ExternalEntity, kMIDIObjectType_ExternalSource,
                kMIDIObjectType_Other, kMIDIObjectType_Source,
            };
            let header = |id: i32| MIDINotification {
                messageID: id,
                messageSize: size_of::<MIDINotification>() as u32,
            };
            assert_eq!(
                decode(&header(kMIDIMsgSetupChanged as i32)),
                Notification::SetupChanged
            );
            assert_eq!(
                decode(&header(kMIDIMsgThruConnectionsChanged as i32)),
                Notification::ThruConnectionsChanged
            );
            assert_eq!(
                decode(&header(kMIDIMsgSerialPortOwnerChanged as i32)),
                Notification::SerialPortOwnerChanged
            );
            assert!(matches!(
                decode(&add_remove(kMIDIMsgObjectAdded as i32, 3)),
                Notification::ObjectAdded(_)
            ));
            assert!(matches!(
                decode(&add_remove(kMIDIMsgObjectRemoved as i32, 3)),
                Notification::ObjectRemoved(_)
            ));
            let name = CFString::new("name");
            let changed = MIDIObjectPropertyChangeNotification {
                messageID: kMIDIMsgPropertyChanged as i32,
                ..property(name.as_concrete_TypeRef())
            };
            assert!(matches!(decode(&changed), Notification::PropertyChanged(_)));
            let io_error = MIDIIOErrorNotification {
                messageID: kMIDIMsgIOError as i32,
                messageSize: size_of::<MIDIIOErrorNotification>() as u32,
                driverDevice: 5,
                errorCode: 1,
            };
            assert!(matches!(decode(&io_error), Notification::IoError { .. }));

            for (raw, object_type) in [
                (kMIDIObjectType_Other, ObjectType::Other),
                (kMIDIObjectType_Device, ObjectType::Device),
                (kMIDIObjectType_Entity, ObjectType::Entity),
                (kMIDIObjectType_Source, ObjectType::Source),
                (kMIDIObjectType_Destination, ObjectType::Destination),
                (kMIDIObjectType_ExternalDevice, ObjectType::ExternalDevice),
                (kMIDIObjectType_ExternalEntity, ObjectType::ExternalEntity),
                (kMIDIObjectType_ExternalSource, ObjectType::ExternalSource),
                (
                    kMIDIObjectType_ExternalDestination,
                    ObjectType::ExternalDestination,
                ),
            ] {
                assert_eq!(ObjectType::from_raw(raw), object_type);
            }
        }

        /// A message whose `messageSize` does not cover its structure is not read past
        /// its size, and a property change with no name has none to read: both are
        /// `Other` with their id.
        #[test]
        fn a_short_message_or_a_nameless_property_change_is_other() {
            for id in [2, 3] {
                let short = MIDIObjectAddRemoveNotification {
                    messageSize: size_of::<MIDINotification>() as u32,
                    ..add_remove(id, 3)
                };
                assert_eq!(decode(&short), Notification::Other { message_id: id });
            }
            let short = MIDIObjectPropertyChangeNotification {
                messageSize: size_of::<MIDINotification>() as u32,
                ..property(CFString::new("name").as_concrete_TypeRef())
            };
            assert_eq!(decode(&short), Notification::Other { message_id: 4 });
            assert_eq!(
                decode(&property(ptr::null())),
                Notification::Other { message_id: 4 }
            );
            let short = MIDIIOErrorNotification {
                messageID: 7,
                messageSize: size_of::<MIDINotification>() as u32,
                driverDevice: 5,
                errorCode: 1,
            };
            assert_eq!(decode(&short), Notification::Other { message_id: 7 });
        }
    }
}
