//! A CoreMIDI client, and the run loop that delivers its notifications.

#[cfg(target_os = "macos")]
mod coremidi {
    use crate::Notification;
    use crate::error::{Error, Operation, OsStatus};
    use core_foundation::base::TCFType;
    use core_foundation::runloop::CFRunLoop;
    use core_foundation::string::CFString;
    use coremidi_sys::{MIDIClientCreate, MIDIClientRef, MIDINotification};
    use std::ffi::c_void;
    use tutti_rt_gauge::Tally;
    use tutti_rt_panic::PanicTally;

    /// What a client's notifications are delivered to.
    type Callback = Box<dyn Fn(Notification) + Send + Sync>;

    /// What `MIDIClientCreate` is given as its `refCon`: the closure and the count of its
    /// panics. Leaked, since the client it belongs to lives until the process ends.
    struct Context {
        callback: Callback,
        panics: Tally<u64>,
    }

    /// A CoreMIDI client (`MIDIClientRef`): the object that owns ports and virtual
    /// endpoints and receives the setup's notifications. A copy of it names the same
    /// client.
    ///
    /// `Send` and `Sync` without an `unsafe impl`: the client is an opaque `u32`
    /// reference into CoreMIDI, whose objects are internally synchronised, and a shared
    /// reference to a count.
    #[derive(Clone, Copy, Debug)]
    pub struct SharedClient {
        reference: MIDIClientRef,
        context: &'static Context,
    }

    impl core::fmt::Debug for Context {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("Context").finish_non_exhaustive()
        }
    }

    impl SharedClient {
        /// Creates a client named `name` with one `MIDIClientCreate` call, delivering each
        /// notification it receives to `on_notification`.
        ///
        /// The closure runs inside CoreMIDI, on the run loop of the thread that created
        /// the process's first client: it must not wait on a call into CoreMIDI. A
        /// panic out of it is contained: the notification is lost and
        /// [`panicked`](Self::panicked) counts it.
        ///
        /// # Errors
        ///
        /// [`Error::Call`] with `MIDIClientCreate`'s status when it fails. CoreMIDI
        /// fails it while the MIDI server is exiting; this call makes no second attempt.
        pub fn new<F>(name: &str, on_notification: F) -> Result<Self, Error>
        where
            F: Fn(Notification) + Send + Sync + 'static,
        {
            let context: *mut Context = Box::into_raw(Box::new(Context {
                callback: Box::new(on_notification),
                panics: Tally::new(),
            }));
            match create(&CFString::new(name), context) {
                Ok(reference) => {
                    // SAFETY: `context` is the live leaked box made above. A client was
                    // made, so CoreMIDI may call `notify` with it for the process's
                    // life: it is never freed.
                    let context = unsafe { &*context };
                    Ok(Self { reference, context })
                }
                Err(status) => {
                    // SAFETY: no client was made, so CoreMIDI holds no reference to the
                    // context, which `Box::into_raw` made and nothing else freed.
                    drop(unsafe { Box::from_raw(context) });
                    Err(Error::call(Operation::CreateClient, status))
                }
            }
        }

        /// How many calls of the notification closure panicked. Each panic was
        /// contained and the notification it was for was lost; the next notification
        /// reaches the closure as usual.
        #[must_use]
        pub fn panicked(&self) -> u64 {
            self.context.panics.get()
        }

        /// The client's reference, for creating an endpoint on it.
        pub(crate) fn get(self) -> MIDIClientRef {
            self.reference
        }
    }

    /// One `MIDIClientCreate` call.
    ///
    /// A reference CoreMIDI wrote is a client that exists, whatever status came with
    /// it ([`OsStatus::made`]): the caller then keeps `context` alive and never frees it.
    fn create(name: &CFString, context: *mut Context) -> Result<MIDIClientRef, OsStatus> {
        let mut client: MIDIClientRef = 0;
        // SAFETY: `name` outlives the call and `client` is a valid out-pointer.
        // `context` is a `Box<Context>` leaked by `SharedClient::new`, which `notify`
        // reads as one. The caller frees it only when no client was made (`client == 0`
        // after this call), so `context` is live whenever CoreMIDI can call `notify`.
        let status = unsafe {
            MIDIClientCreate(
                name.as_concrete_TypeRef(),
                Some(notify),
                context.cast::<c_void>(),
                &mut client,
            )
        };
        OsStatus::made(status, client)
    }

    /// The `MIDINotifyProc` of the client: reads the message and calls the closure
    /// the client was created with.
    ///
    /// # Safety
    ///
    /// CoreMIDI calls it with a `message` valid for the call and the `context` that
    /// [`SharedClient::new`] made.
    unsafe extern "C" fn notify(message: *const MIDINotification, context: *mut c_void) {
        // SAFETY: `message` is valid for the call (CoreMIDI's contract), and `context`
        // is the leaked `Context` of `SharedClient::new`, never freed once a client
        // holds it.
        let (message, context) = unsafe { (&*message, &*context.cast::<Context>()) };
        let notification = Notification::from_message_id(message.messageID);
        // Each call is independent (`Fn`), so a panic loses only its notification and is
        // counted; an unwind past this `extern "C"` function would abort the process.
        PanicTally::new(context.panics.clone()).run((), || (context.callback)(notification));
    }

    /// The client of a test process: made once, whichever test needs it first.
    #[cfg(test)]
    pub(crate) fn test_client() -> SharedClient {
        use std::sync::OnceLock;
        static CLIENT: OnceLock<Result<SharedClient, Error>> = OnceLock::new();
        *CLIENT
            .get_or_init(|| SharedClient::new("tutti-core-midi-test", |_| {}))
            .as_ref()
            .expect("CoreMIDI client")
    }

    /// Runs the calling thread's run loop (`CFRunLoopRun`), in which a client's
    /// notifications arrive.
    ///
    /// CoreMIDI sends a client's notifications to the run loop of the thread that
    /// created the process's first client ([`SharedClient::new`](crate::SharedClient::new)),
    /// and only while that thread runs the loop. The call returns when the loop is
    /// stopped, which nothing here does, and at once when the loop has no source or
    /// timer: a thread that did not create the process's first client has none.
    pub fn run_notifications() {
        CFRunLoop::run_current();
    }

    #[cfg(test)]
    mod run_loop_tests {
        use super::*;

        /// A thread whose run loop has no source or timer returns from the call at once.
        #[test]
        fn a_loop_with_no_source_returns_at_once() {
            std::thread::spawn(run_notifications)
                .join()
                .expect("the thread returns");
        }
    }
}

#[cfg(target_os = "macos")]
pub use coremidi::*;
