//! A CoreMIDI client, and the run loop that delivers its notifications.
//!
//! A process has one client. Apple's `MIDIClientDispose` discussion says not to
//! dispose a client: the system disposes a process's clients when the app exits, and
//! disposing the last client may make the MIDI server exit, after which creating a
//! client fails. So a client is created once, never disposed, and its clones share it.

#[cfg(any(test, target_os = "macos"))]
use crate::error::Error;
#[cfg(any(test, target_os = "macos"))]
use std::sync::atomic::{AtomicU8, Ordering};

/// Whether the process's one client is made, or being made.
///
/// A creation runs only when none has run or is running; a creation that fails resets
/// the state, so a caller may try again (`MIDIClientCreate` returns an error status, for
/// example `kMIDIServerStartErr`, when the MIDI server cannot be reached); a creation that succeeds keeps the created state for the life of the process.
#[cfg(any(test, target_os = "macos"))]
pub(crate) struct ClientOnce(AtomicU8);

#[cfg(any(test, target_os = "macos"))]
impl ClientOnce {
    const NOT_CREATED: u8 = 0;
    const CREATING: u8 = 1;
    const CREATED: u8 = 2;

    pub(crate) const fn new() -> Self {
        Self(AtomicU8::new(Self::NOT_CREATED))
    }

    /// Runs `make` if no client was made and no other creation is running.
    ///
    /// # Errors
    ///
    /// [`Error::ClientExists`] when the client has been made or another creation is
    /// running; `make`'s error otherwise, after which a creation may run again.
    pub(crate) fn create<T>(&self, make: impl FnOnce() -> Result<T, Error>) -> Result<T, Error> {
        self.0
            .compare_exchange(
                Self::NOT_CREATED,
                Self::CREATING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map_err(|_| Error::ClientExists)?;
        // A panic in `make` resets the state to not created.
        struct RestoreOnDrop<'a>(&'a AtomicU8, u8);
        impl Drop for RestoreOnDrop<'_> {
            fn drop(&mut self) {
                self.0.store(self.1, Ordering::Release);
            }
        }
        let mut restore = RestoreOnDrop(&self.0, Self::NOT_CREATED);
        let made = make()?;
        restore.1 = Self::CREATED;
        Ok(made)
    }
}

#[cfg(test)]
mod client_once_tests {
    use super::*;

    fn exists(result: Result<(), Error>) -> bool {
        result == Err(Error::ClientExists)
    }

    #[test]
    fn a_made_client_is_the_only_one() {
        let once = ClientOnce::new();
        assert_eq!(once.create(|| Ok(7)), Ok(7));
        assert!(exists(once.create(|| Ok(()))));
        assert!(
            exists(once.create(|| Ok(()))),
            "the created state is kept for good"
        );
    }

    #[test]
    fn a_creation_that_runs_blocks_a_second() {
        let once = ClientOnce::new();
        let inner = once.create(|| {
            assert!(exists(once.create(|| Ok(()))));
            Ok(())
        });
        assert_eq!(inner, Ok(()));
    }

    #[test]
    fn a_failed_creation_resets_to_not_created() {
        let once = ClientOnce::new();
        let status = Error::Os {
            operation: crate::error::Operation::MIDIClientCreate,
            code: -304,
        };
        assert_eq!(once.create::<()>(|| Err(status.clone())), Err(status));
        assert_eq!(once.create(|| Ok(1)), Ok(1), "a retry after a failure runs");
        assert!(exists(once.create(|| Ok(()))));
    }

    #[test]
    fn a_creation_that_panics_resets_to_not_created() {
        let once = ClientOnce::new();
        let panicked = tutti_rt_panic::catch(|| {
            let _ = once.create::<()>(|| panic!("creation"));
        });
        assert!(panicked.is_err());
        assert_eq!(once.create(|| Ok(())), Ok(()));
    }
}

#[cfg(target_os = "macos")]
mod coremidi {
    use crate::Notification;
    use crate::client::ClientOnce;
    use crate::clock::Timebase;
    use crate::error::{Error, Operation};
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use coremidi_sys::{MIDIClientCreate, MIDIClientRef, MIDINotification};
    use std::ffi::c_void;
    use tutti_rt_metrics::{SharedCounterWriter, shared_counter};
    use tutti_rt_panic::PanicCounter;

    /// What a client's notifications are delivered to.
    type Callback = Box<dyn Fn(Notification) + Send + Sync>;

    /// What `MIDIClientCreate` is given as its `refCon`: the closure and the count of its
    /// panics. Leaked, since the client it belongs to lives until the process ends.
    struct Context {
        callback: Callback,
        panics: SharedCounterWriter<u64>,
    }

    /// The creation state of the process's one client.
    static CLIENT_ONCE: ClientOnce = ClientOnce::new();

    /// The process's Core MIDI client: ports and virtual devices are made on it.
    ///
    /// A process has one. [`new`](Self::new) makes it, a clone is the same client, and nothing
    /// disposes it. Apple's `MIDIClientDispose` documentation says not to dispose a client: the system
    /// does when the app exits, and disposing the last one may make the MIDI server exit, after which
    /// creating a client fails.
    ///
    /// It is `Send`, `Sync` and `Copy`.
    #[derive(Clone, Copy, Debug)]
    pub struct Client {
        reference: MIDIClientRef,
        context: &'static Context,
    }

    impl Context {
        /// Calls the closure with `notification`. A panic out of it is contained and counted,
        /// whichever thread the notification arrives on.
        fn deliver(&self, notification: Notification) {
            // Each call is independent (`Fn`), so a panic loses only its notification and is
            // counted; an unwind past an `extern "C"` function or an Objective-C block would
            // abort the process. The `Err` payload of a panic is dropped.
            let _ = PanicCounter::new(self.panics.clone()).run(|| (self.callback)(notification));
        }
    }

    impl core::fmt::Debug for Context {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("Context").finish_non_exhaustive()
        }
    }

    impl Client {
        /// Creates the process's client, named `name`, calling `on_notification` for each change in the
        /// MIDI setup.
        ///
        /// Keep the returned client, or a copy, for as long as the process lives: once this has succeeded
        /// it cannot be done again. The closure is given here, once, and receives notifications for the
        /// life of the process.
        ///
        /// # Platform-specific behavior
        ///
        /// It runs on the run loop that was current where `MIDIClientCreate` was first called in the
        /// process (`MIDIServices.h`, `MIDINotifyProc`). That is this call's thread, unless another
        /// library created a Core MIDI client first. [`RunLoop::current`](crate::RunLoop::current) names
        /// the calling thread's loop and [`RunLoop::run`](crate::RunLoop::run) runs it.
        ///
        /// The closure also receives the four notifications of `MIDIUMPEndpointManager`
        /// ([`UmpEndpointAdded`](Notification::UmpEndpointAdded),
        /// [`UmpEndpointRemoved`](Notification::UmpEndpointRemoved),
        /// [`UmpEndpointUpdated`](Notification::UmpEndpointUpdated) and
        /// [`UmpFunctionBlockUpdated`](Notification::UmpFunctionBlockUpdated)).
        /// `MIDIUMPEndpointManager.h` names no thread for them: each is delivered on the thread that posts
        /// it. So the closure can be called from more than one thread.
        ///
        /// On macOS 26.6 that was the thread of the client's own notifications, and a UMP Endpoint's change
        /// also arrived as a [`PropertyChanged`](Notification::PropertyChanged) of an object of type
        /// [`Other`](crate::ObjectType::Other).
        ///
        /// The closure must not wait on a call into Core MIDI. A panic out of it is contained: that
        /// notification is lost and [`panic_count`](Self::panic_count) counts it.
        ///
        /// Creating the client also reads the host clock's [`Timebase`](crate::Timebase), so that no
        /// receive callback makes the first read, which is a system call.
        ///
        /// # Errors
        ///
        /// Returns [`Error::ClientExists`] when the client was made, or another thread is making it.
        /// Returns [`Error::Os`] with `MIDIClientCreate`'s status when it fails, such as
        /// `kMIDIServerStartErr` for a server that cannot be started. The call is not repeated for you,
        /// and after a failure you may call again.
        ///
        /// That does not help where [`Error::is_server_gone`] is `true`: the process met the MIDI server
        /// as it exited. On macOS 26.6 every later call of such a process failed the same way, for as
        /// long as it was tried (90 seconds), while other processes got their client. The program has to
        /// be started again.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_core_midi::{Client, Error, RunLoop};
        ///
        /// let client = Client::new("my app", |notification| {
        ///     if notification.is_endpoint_change() {
        ///         println!("list the devices again");
        ///     }
        /// })?;
        /// // There is only one.
        /// assert_eq!(Client::new("second", |_| {}).err(), Some(Error::ClientExists));
        /// // Delivers notifications until the loop is stopped.
        /// RunLoop::current().run();
        /// # Ok::<(), Error>(())
        /// ```
        pub fn new<F>(name: &str, on_notification: F) -> Result<Self, Error>
        where
            F: Fn(Notification) + Send + Sync + 'static,
        {
            CLIENT_ONCE.create(|| {
                let context: *mut Context = Box::into_raw(Box::new(Context {
                    callback: Box::new(on_notification),
                    panics: shared_counter().0,
                }));
                match create(&CFString::new(name), context) {
                    Ok(reference) => {
                        // SAFETY: `context` is the live leaked box made above. A client
                        // was made, so CoreMIDI may call `notify` with it for the
                        // process's life: it is never freed.
                        let context = unsafe { &*context };
                        // The host clock's ratio is read here, so no receive callback of
                        // CoreMIDI's makes the first read, which is a system call.
                        let _ = Timebase::current();
                        crate::ump_observer::observe(|notification| context.deliver(notification));
                        Ok(Self { reference, context })
                    }
                    Err(error) => {
                        // SAFETY: no client was made, so CoreMIDI holds no reference to
                        // the context, which `Box::into_raw` made and nothing else freed.
                        drop(unsafe { Box::from_raw(context) });
                        Err(error)
                    }
                }
            })
        }

        /// Returns how many calls of the notification closure panicked.
        ///
        /// Each panic was contained and lost its notification. The next one reaches the closure as usual.
        #[must_use]
        pub fn panic_count(&self) -> u64 {
            self.context.panics.reader().get()
        }

        /// The client's reference, for creating an endpoint on it.
        pub(crate) fn reference(self) -> MIDIClientRef {
            self.reference
        }
    }

    /// One `MIDIClientCreate` call.
    ///
    /// A reference CoreMIDI wrote is a client that exists, whatever status came with
    /// it ([`Error::check_created`]): the caller then keeps `context` alive and never frees it.
    fn create(name: &CFString, context: *mut Context) -> Result<MIDIClientRef, Error> {
        let mut client: MIDIClientRef = 0;
        // SAFETY: `name` outlives the call and `client` is a valid out-pointer.
        // `context` is a `Box<Context>` leaked by `Client::new`, which `notify`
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
        Error::check_created(Operation::MIDIClientCreate, status, client)
    }

    /// The `MIDINotifyProc` of the client: reads the message and calls the closure
    /// the client was created with.
    ///
    /// # Safety
    ///
    /// - `message` must point to a `MIDINotification` that is valid for the call.
    /// - `context` must be the pointer that [`Client::new`] gave `MIDIClientCreate`, for a client
    ///   that was made.
    unsafe extern "C" fn notify(message: *const MIDINotification, context: *mut c_void) {
        // SAFETY: `message` is valid for the call (CoreMIDI's contract), and `context`
        // is the leaked `Context` of `Client::new`, never freed once a client
        // holds it.
        let context = unsafe { &*context.cast::<Context>() };
        // SAFETY: `message` is valid for the call (`MIDINotifyProc`'s contract).
        let notification = unsafe { Notification::from_raw(message) };
        context.deliver(notification);
    }

    /// The client of a test process: made once, whichever test needs it first.
    #[cfg(test)]
    pub(crate) fn test_client() -> Client {
        use std::sync::OnceLock;
        static CLIENT: OnceLock<Result<Client, Error>> = OnceLock::new();
        *CLIENT
            .get_or_init(|| Client::new("tutti-core-midi-test", |_| {}))
            .as_ref()
            .expect("CoreMIDI client")
    }
}

#[cfg(target_os = "macos")]
pub use coremidi::*;
