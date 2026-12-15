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
/// the state, so a caller may try again (CoreMIDI fails a creation while its server
/// exits); a creation that succeeds keeps the created state for the life of the process.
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
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = once.create::<()>(|| panic!("creation"));
        }));
        assert!(panicked.is_err());
        assert_eq!(once.create(|| Ok(())), Ok(()));
    }
}

#[cfg(target_os = "macos")]
mod coremidi {
    use crate::Notification;
    use crate::client::ClientOnce;
    use crate::error::{Error, Operation};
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

    /// The creation state of the process's one client.
    static CLIENT_ONCE: ClientOnce = ClientOnce::new();

    /// The process's CoreMIDI client (`MIDIClientRef`): the object that owns ports and
    /// virtual endpoints and receives the setup's notifications.
    ///
    /// There is one per process: [`new`](Self::new) makes it, and a clone names the
    /// same client. Nothing disposes it. Apple's `MIDIClientDispose` documentation
    /// says not to dispose a client: the system disposes a process's clients when the
    /// app exits, and disposing the last client may make the MIDI server exit, after
    /// which creating a client fails.
    ///
    /// `Send` and `Sync` without an `unsafe impl`: the client is an opaque `u32`
    /// reference into CoreMIDI, whose objects are internally synchronised, and a shared
    /// reference to a count.
    #[derive(Clone, Copy, Debug)]
    pub struct Client {
        reference: MIDIClientRef,
        context: &'static Context,
    }

    impl core::fmt::Debug for Context {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("Context").finish_non_exhaustive()
        }
    }

    impl Client {
        /// Creates the process's client, named `name`, with one `MIDIClientCreate` call,
        /// delivering each notification it receives to `on_notification`.
        ///
        /// The closure is given here, once, because the client is made once and never
        /// disposed: it receives the notifications for the life of the process. It runs
        /// inside CoreMIDI, on the run loop that was current where `MIDIClientCreate` was
        /// first called in the process (`MIDIServices.h`, `MIDINotifyProc`). That is
        /// this call's thread unless another library in the process created a CoreMIDI
        /// client before it; then the notifications arrive on that library's run loop
        /// and not on this thread. [`run_notifications`] runs the calling thread's
        /// loop. The closure must not wait on a call into CoreMIDI. A panic out of it is contained: the notification is lost and
        /// [`panic_count`](Self::panic_count) counts it.
        ///
        /// Keep the returned client (or a clone) for the process's life: this call is
        /// not repeatable once it has succeeded.
        ///
        /// # Errors
        ///
        /// [`Error::ClientExists`] when the process's client was made, or another thread
        /// is making it. [`Error::Os`] with `MIDIClientCreate`'s status when it fails;
        /// CoreMIDI fails it while the MIDI server is exiting and this call makes no
        /// second attempt. A failed call leaves the process without a client, so a call
        /// may follow it.
        pub fn new<F>(name: &str, on_notification: F) -> Result<Self, Error>
        where
            F: Fn(Notification) + Send + Sync + 'static,
        {
            CLIENT_ONCE.create(|| {
                let context: *mut Context = Box::into_raw(Box::new(Context {
                    callback: Box::new(on_notification),
                    panics: Tally::new(),
                }));
                match create(&CFString::new(name), context) {
                    Ok(reference) => {
                        // SAFETY: `context` is the live leaked box made above. A client
                        // was made, so CoreMIDI may call `notify` with it for the
                        // process's life: it is never freed.
                        let context = unsafe { &*context };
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

        /// How many calls of the notification closure panicked. Each panic was
        /// contained and the notification it was for was lost; the next notification
        /// reaches the closure as usual.
        #[must_use]
        pub fn panic_count(&self) -> u64 {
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
    /// it ([`Error::made`]): the caller then keeps `context` alive and never frees it.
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
        Error::made(Operation::MIDIClientCreate, status, client)
    }

    /// The `MIDINotifyProc` of the client: reads the message and calls the closure
    /// the client was created with.
    ///
    /// # Safety
    ///
    /// CoreMIDI calls it with a `message` valid for the call and the `context` that
    /// [`Client::new`] made.
    unsafe extern "C" fn notify(message: *const MIDINotification, context: *mut c_void) {
        // SAFETY: `message` is valid for the call (CoreMIDI's contract), and `context`
        // is the leaked `Context` of `Client::new`, never freed once a client
        // holds it.
        let (message, context) = unsafe { (&*message, &*context.cast::<Context>()) };
        let notification = Notification::from_message_id(message.messageID);
        // Each call is independent (`Fn`), so a panic loses only its notification and is
        // counted; an unwind past this `extern "C"` function would abort the process.
        PanicTally::new(context.panics.clone()).run((), || (context.callback)(notification));
    }

    /// Calls `attempt` until it is not refused with `kMIDIServerStartErr` (-304), for at
    /// most `SERVER_WAIT`: the unit tests' own retry, since the binding makes each call
    /// once. CoreMIDI refuses every call that reaches the server while it restarts after
    /// the last client of the system left, and posts no notification a process with no
    /// client could wait on, so a bounded retry is the only wait. The bound only guards
    /// a hang.
    #[cfg(test)]
    pub(crate) fn while_server_restarts<T>(
        mut attempt: impl FnMut() -> Result<T, Error>,
    ) -> Result<T, Error> {
        use std::time::{Duration, Instant};
        const SERVER_WAIT: Duration = Duration::from_secs(20);
        const RETRY_PAUSE: Duration = Duration::from_millis(10);
        let start = Instant::now();
        loop {
            match attempt() {
                Err(error)
                    if error.raw_os_error() == Some(-304) && start.elapsed() < SERVER_WAIT =>
                {
                    std::thread::sleep(RETRY_PAUSE);
                }
                done => return done,
            }
        }
    }

    /// The client of a test process: made once, whichever test needs it first.
    #[cfg(test)]
    pub(crate) fn test_client() -> Client {
        use std::sync::OnceLock;
        static CLIENT: OnceLock<Result<Client, Error>> = OnceLock::new();
        *CLIENT
            .get_or_init(|| while_server_restarts(|| Client::new("tutti-core-midi-test", |_| {})))
            .as_ref()
            .expect("CoreMIDI client")
    }

    /// Runs the calling thread's run loop (`CFRunLoopRun`), in which a client's
    /// notifications arrive.
    ///
    /// CoreMIDI sends a client's notifications to the run loop that was current where
    /// `MIDIClientCreate` was first called in the process (`MIDIServices.h`,
    /// `MIDINotifyProc`), and only while that thread runs the loop. That is the thread
    /// of [`Client::new`](crate::Client::new) unless another library in the process
    /// created a CoreMIDI client first; then it is that library's thread, and this
    /// call on the thread of `Client::new` returns at once.
    ///
    /// **This call waits** until the loop is stopped, which nothing here does: a loop
    /// that has a source (the thread that created the client has one) keeps the thread
    /// in this call for the life of the process, so the app runs it on a thread it
    /// dedicates to it. It returns at once when the loop has no source or timer: a
    /// thread that did not create the process's client has none.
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
