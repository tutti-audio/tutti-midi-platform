//! The four notifications of `MIDIUMPEndpointManager` (macOS 15), delivered as
//! [`Notification`]s.

#[cfg(target_os = "macos")]
mod coremidi {
    use crate::error::catch;
    use crate::notification::{Notification, UmpEndpoint, UmpFunctionBlockUpdate};
    use crate::unique_id::UniqueId;
    use block2::RcBlock;
    use objc2::rc::{Retained, autoreleasepool};
    use objc2::runtime::{AnyClass, AnyObject};
    use objc2_core_midi::{MIDIUMPEndpoint, MIDIUMPEndpointManager, MIDIUMPFunctionBlock};
    use objc2_foundation::{NSNotification, NSNotificationCenter, NSString};
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr::NonNull;

    unsafe extern "C" {
        fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
    }

    /// `RTLD_DEFAULT` of `<dlfcn.h>` on macOS: the search of every image the process loaded.
    const RTLD_DEFAULT: *mut c_void = -2_isize as *mut c_void;

    /// The `NSString` constant CoreMIDI exports as `symbol`, or `None` when this macOS does
    /// not export it.
    ///
    /// The constants are looked up at run time because a binary that names one as a linked
    /// symbol does not start on a macOS that lacks it.
    fn constant(symbol: &CStr) -> Option<Retained<NSString>> {
        // SAFETY: `dlsym` takes a handle and a NUL-terminated name, and returns null for a
        // name no image exports.
        let address = unsafe { dlsym(RTLD_DEFAULT, symbol.as_ptr()) };
        let address = address.cast::<*mut NSString>();
        if address.is_null() {
            return None;
        }
        // SAFETY: CoreMIDI exports each of these names as a pointer to an `NSString` that
        // lives as long as the process (`NSNotificationName` and
        // `MIDIUMPEndpointManagerDictionaryKey` constants), so the address is readable as
        // a pointer, and the object it holds is retained for the copy.
        unsafe { Retained::retain(*address) }
    }

    /// The ids of `endpoint`'s source and destination.
    fn ump_endpoint(endpoint: &MIDIUMPEndpoint) -> UmpEndpoint {
        // SAFETY: plain getters on a live endpoint object.
        let (source, destination) = unsafe { (endpoint.MIDISource(), endpoint.MIDIDestination()) };
        UmpEndpoint {
            source: UniqueId::of(source),
            destination: UniqueId::of(destination),
        }
    }

    /// The object of `userInfo` under the key CoreMIDI exports as `key`, if it is a `T`.
    ///
    /// The key is looked up for each notification, which is rare, so the blocks hold no
    /// object that is not `Send`.
    fn user_info<T: objc2::DowncastTarget>(
        notification: &NSNotification,
        key: &CStr,
    ) -> Option<Retained<T>> {
        let key = constant(key)?;
        let object: Retained<AnyObject> = notification.userInfo()?.objectForKey(&key)?;
        object.downcast::<T>().ok()
    }

    /// Observes the four notifications once, calling `deliver` with each. Does nothing
    /// before macOS 15, where the manager does not exist: a caller then has the
    /// notifications of the client alone.
    ///
    /// The blocks run on the thread that posts the notification (no queue is given), and
    /// the observers stay for the life of the process, as the client does.
    pub(crate) fn observe(deliver: impl Fn(Notification) + Send + Sync + Clone + 'static) {
        // `ClassType::class` panics on a missing class; the lookup by name is the
        // availability check.
        if AnyClass::get(c"MIDIUMPEndpointManager").is_none() {
            return;
        }
        let names: [(&CStr, fn(UmpEndpoint) -> Notification); 3] = [
            (
                c"MIDIUMPEndpointWasAddedNotification",
                Notification::UmpEndpointAdded,
            ),
            (
                c"MIDIUMPEndpointWasRemovedNotification",
                Notification::UmpEndpointRemoved,
            ),
            (
                c"MIDIUMPEndpointWasUpdatedNotification",
                Notification::UmpEndpointUpdated,
            ),
        ];
        // The exception catch is for CoreMIDI raising with no server; the observers are a
        // refinement of the client, so a failure to add them leaves the client as it is.
        let _ = autoreleasepool(|_| {
            catch(|| {
                // SAFETY: the class exists (checked above). The first access to
                // `sharedInstance` is what starts the notifications
                // (`MIDIUMPEndpointManager.h`).
                let _manager = unsafe { MIDIUMPEndpointManager::sharedInstance() };
                let center = NSNotificationCenter::defaultCenter();
                for (symbol, make) in names {
                    let Some(name) = constant(symbol) else {
                        continue;
                    };
                    let deliver = deliver.clone();
                    let block = RcBlock::new(move |notification: NonNull<NSNotification>| {
                        // SAFETY: the center passes a live notification for the call.
                        let notification = unsafe { notification.as_ref() };
                        let endpoint =
                            user_info::<MIDIUMPEndpoint>(notification, c"MIDIUMPEndpointObjectKey")
                                .map(|endpoint| ump_endpoint(&endpoint))
                                .unwrap_or(UmpEndpoint {
                                    source: None,
                                    destination: None,
                                });
                        deliver(make(endpoint));
                    });
                    observe_name(&center, &name, &block);
                }
                if let Some(name) = constant(c"MIDIUMPFunctionBlockWasUpdatedNotification") {
                    let deliver = deliver.clone();
                    let block = RcBlock::new(move |notification: NonNull<NSNotification>| {
                        // SAFETY: the center passes a live notification for the call.
                        let notification = unsafe { notification.as_ref() };
                        let Some(block) = user_info::<MIDIUMPFunctionBlock>(
                            notification,
                            c"MIDIUMPFunctionBlockObjectKey",
                        ) else {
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
                    observe_name(&center, &name, &block);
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
