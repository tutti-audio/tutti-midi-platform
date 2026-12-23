//! The four notifications of `MIDIUMPEndpointManager`, delivered as
//! [`Notification`]s.

#[cfg(target_os = "macos")]
mod coremidi {
    use crate::error::catch;
    use crate::notification::{Notification, UmpEndpoint, UmpFunctionBlockUpdate};
    use crate::unique_id::UniqueId;
    use block2::RcBlock;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::AnyObject;
    use objc2_core_midi::{
        MIDIUMPEndpoint, MIDIUMPEndpointManager, MIDIUMPEndpointManagerDictionaryKey,
        MIDIUMPEndpointObjectKey, MIDIUMPEndpointWasAddedNotification,
        MIDIUMPEndpointWasRemovedNotification, MIDIUMPEndpointWasUpdatedNotification,
        MIDIUMPFunctionBlock, MIDIUMPFunctionBlockObjectKey,
        MIDIUMPFunctionBlockWasUpdatedNotification,
    };
    use objc2_foundation::{NSNotification, NSNotificationCenter, NSNotificationName, NSString};
    use std::ptr::NonNull;

    /// The ids of `endpoint`'s source and destination.
    fn ump_endpoint(endpoint: &MIDIUMPEndpoint) -> UmpEndpoint {
        // SAFETY: plain getters on a live endpoint object.
        let (source, destination) = unsafe { (endpoint.MIDISource(), endpoint.MIDIDestination()) };
        UmpEndpoint {
            source: UniqueId::from_object(source),
            destination: UniqueId::from_object(destination),
        }
    }

    /// The object of `userInfo` under `key`, if it is a `T`.
    ///
    /// The key is read for each notification, which is rare, so the blocks hold no
    /// object that is not `Send`.
    fn user_info<T: objc2::DowncastTarget>(
        notification: &NSNotification,
        key: &MIDIUMPEndpointManagerDictionaryKey,
    ) -> Option<Retained<T>> {
        let object: Retained<AnyObject> = notification.userInfo()?.objectForKey(key)?;
        object.downcast::<T>().ok()
    }

    /// Observes the four notifications once, calling `deliver` with each.
    ///
    /// The blocks run on the thread that posts the notification (no queue is given), and
    /// the observers stay for the life of the process, as the client does.
    pub(crate) fn observe(deliver: impl Fn(Notification) + Send + Sync + Clone + 'static) {
        // SAFETY: each static is a notification name CoreMIDI exports as an `NSString`
        // that lives as long as the process.
        let names: [(&NSNotificationName, fn(UmpEndpoint) -> Notification); 3] = unsafe {
            [
                (
                    MIDIUMPEndpointWasAddedNotification,
                    Notification::UmpEndpointAdded,
                ),
                (
                    MIDIUMPEndpointWasRemovedNotification,
                    Notification::UmpEndpointRemoved,
                ),
                (
                    MIDIUMPEndpointWasUpdatedNotification,
                    Notification::UmpEndpointUpdated,
                ),
            ]
        };
        // The exception catch is for CoreMIDI raising with no server; the observers are a
        // refinement of the client, so a failure to add them leaves the client as it is.
        let _ = autoreleasepool(|_| {
            catch(|| {
                // SAFETY: the first access to `sharedInstance` is what starts the
                // notifications (`MIDIUMPEndpointManager.h`).
                let _manager = unsafe { MIDIUMPEndpointManager::sharedInstance() };
                let center = NSNotificationCenter::defaultCenter();
                for (name, make) in names {
                    let deliver = deliver.clone();
                    let block = RcBlock::new(move |notification: NonNull<NSNotification>| {
                        // SAFETY: the center passes a live notification for the call.
                        let notification = unsafe { notification.as_ref() };
                        // SAFETY: the key is a constant CoreMIDI exports that lives as
                        // long as the process.
                        let key = unsafe { MIDIUMPEndpointObjectKey };
                        let endpoint = user_info::<MIDIUMPEndpoint>(notification, key)
                            .map(|endpoint| ump_endpoint(&endpoint))
                            .unwrap_or(UmpEndpoint {
                                source: None,
                                destination: None,
                            });
                        deliver(make(endpoint));
                    });
                    observe_name(&center, name, &block);
                }
                {
                    let deliver = deliver.clone();
                    let block = RcBlock::new(move |notification: NonNull<NSNotification>| {
                        // SAFETY: the center passes a live notification for the call.
                        let notification = unsafe { notification.as_ref() };
                        // SAFETY: the key is a constant CoreMIDI exports that lives as
                        // long as the process.
                        let key = unsafe { MIDIUMPFunctionBlockObjectKey };
                        let Some(block) = user_info::<MIDIUMPFunctionBlock>(notification, key)
                        else {
                            return;
                        };
                        // SAFETY: plain getters on a live function block.
                        let (id, endpoint) =
                            unsafe { (block.functionBlockID(), block.UMPEndpoint()) };
                        deliver(Notification::UmpFunctionBlockUpdated(
                            UmpFunctionBlockUpdate {
                                endpoint: endpoint.map(|endpoint| ump_endpoint(&endpoint)),
                                function_block_id: id,
                            },
                        ));
                    });
                    // SAFETY: the static is a notification name that lives as long as
                    // the process.
                    observe_name(
                        &center,
                        unsafe { MIDIUMPFunctionBlockWasUpdatedNotification },
                        &block,
                    );
                }
            })
        });
    }

    /// Has `center` call `block` for each notification named `name`, on the posting thread.
    fn observe_name(
        center: &NSNotificationCenter,
        name: &NSString,
        block: &RcBlock<dyn Fn(NonNull<NSNotification>)>,
    ) {
        // SAFETY: the block is `Send` and `Sync` data only (the closure's captures are),
        // and no queue is given, so it runs on the posting thread. The observer token the
        // call returns is dropped on purpose: the observation lasts for the process, and
        // the center keeps the block.
        drop(unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, block)
        });
    }
}

#[cfg(target_os = "macos")]
pub(crate) use coremidi::observe;
