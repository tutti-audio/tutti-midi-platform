//! The service's endpoint device watcher (`MidiEndpointDeviceWatcher`) and the notifications it
//! reports: endpoints appearing, disappearing and changing.

use std::sync::Arc;

use tutti_rt_lock::Mutex;
use tutti_rt_metrics::{SharedCounter, SharedCounterWriter, shared_counter};
use tutti_rt_panic::Fuse;
use tutti_units::Losses;
use windows_core::{IInspectable, Ref};

use crate::call::{call, count_undelivered, statics};
use crate::ports::{Endpoint, read_endpoint};
use crate::sys::Windows::Devices::Midi2::Enumeration::{
    IMidiEndpointDeviceWatcherStatics, MidiEndpointDeviceInformation,
    MidiEndpointDeviceInformationAddedEventArgs, MidiEndpointDeviceInformationFilters,
    MidiEndpointDeviceInformationRemovedEventArgs, MidiEndpointDeviceInformationUpdatedEventArgs,
    MidiEndpointDeviceWatcher,
};
use crate::sys::Windows::Foundation::TypedEventHandler;
use crate::{Error, Operation};

/// A device-change notification of the endpoints the service lists.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Notification {
    /// An endpoint appeared. The monitor also reports each endpoint present when it starts
    /// this way.
    Added(Endpoint),
    /// The endpoint with this device id left.
    Removed(String),
    /// An endpoint's properties changed, its name among them.
    Updated(Endpoint),
    /// The first pass of finding endpoints is done (`MidiEndpointDeviceWatcher.EnumerationCompleted`):
    /// every endpoint present when the monitor started has been reported as `Added`. Endpoints
    /// can still be added or removed after it. Use it to decide when the list is enough to
    /// show a first list.
    EnumerationCompleted,
}

/// A running `MidiEndpointDeviceWatcher` over the service's endpoint list. The type is one
/// object with the service's handlers, not a stream of `Notification`s.
///
/// Dropping it removes its handlers and stops it. A handler call already running finishes.
#[derive(Debug)]
#[must_use = "dropping a monitor stops it"]
pub struct EndpointDeviceMonitor {
    device_watcher: MidiEndpointDeviceWatcher,
    /// The tokens of the registered handlers, in the order they were registered, so a drop
    /// removes exactly those that were.
    tokens: Vec<Token>,
    /// Contains a panic of the change handler: the first one ends the delivery.
    fuse: Arc<Fuse>,
    /// The changes the handler did not receive: the one whose handler panicked, and each
    /// after it.
    losses: SharedCounter<Losses>,
}

/// The change handler and the fuse that contains its panics, shared by the five
/// event handlers.
struct HandlerState<F> {
    handler: Mutex<F>,
    fuse: Arc<Fuse>,
    losses: SharedCounterWriter<Losses>,
}

/// A registered handler, by the event it is for.
#[derive(Clone, Copy, Debug)]
enum Token {
    Added(i64),
    Removed(i64),
    Updated(i64),
    EnumerationCompleted(i64),
    Stopped(i64),
}

impl EndpointDeviceMonitor {
    /// The changes the handler did not receive: the one whose handler panicked and each after
    /// it, which count one [`lost`](Losses::lost) each.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.losses.get()
    }

    /// Starts reporting changes to the endpoints that match `filters`.
    /// `on_change` receives each change on a thread the API owns, not the caller's, one at a
    /// time: the monitor raises its events and waits for the handler, which may be a different
    /// thread from one call to the next. Microsoft's rules for the handler:
    ///
    /// - Do not do slow work in it.
    /// - Do not create or remove virtual devices, loopbacks or network connections in it, and
    ///   do not change properties in a way that causes more Plug and Play events.
    /// - If unsure, pass the data to a worker thread and return from the handler quickly.
    ///
    /// A panic out of it is contained at the handler's `extern` boundary and ends the
    /// delivery ([`has_panicked`](Self::has_panicked)).
    /// A change that cannot be read, and the monitor stopping on its own
    /// (`Error::MonitorStopped`), is the `Err` it receives in its place: the list it is
    /// keeping is then out of date.
    ///
    /// The service reports every endpoint already present as an `Added` first, then
    /// `Notification::EnumerationCompleted`.
    ///
    /// `on_change` is dropped when the service releases the last reference to its handlers,
    /// which can be on a thread of the API after the monitor is dropped, so its `Drop`
    /// must not panic.
    ///
    /// # Errors
    ///
    /// `Error::ApiMissing` when the API is not present, `Error::Os` when a call fails and
    /// `Error::Refused` when the service creates no monitor.
    pub fn start<F>(
        filters: MidiEndpointDeviceInformationFilters,
        on_change: F,
    ) -> Result<Self, Error>
    where
        F: FnMut(Result<Notification, Error>) + Send + 'static,
    {
        let statics = statics::<MidiEndpointDeviceWatcher, IMidiEndpointDeviceWatcherStatics>()?;
        let device_watcher = call!(
            Operation::MidiEndpointDeviceWatcherCreate,
            statics,
            Create2(filters) -> Option<MidiEndpointDeviceWatcher>
        )?
        .ok_or(Error::Refused {
            operation: Operation::MidiEndpointDeviceWatcherCreate,
        })?;
        let fuse = Arc::new(Fuse::new());
        let (writer, losses) = shared_counter();
        let state = Arc::new(HandlerState {
            handler: Mutex::new(on_change),
            fuse: Arc::clone(&fuse),
            losses: writer,
        });
        // From here a drop undoes whatever is registered, so a failure returns with `this`.
        let mut this = Self {
            device_watcher,
            tokens: Vec::new(),
            fuse,
            losses,
        };
        this.register(&state)?;
        call!(Operation::Start, this.device_watcher, Start())?;
        Ok(this)
    }

    /// Registers the five handlers, each recording its token as it succeeds.
    fn register<F>(&mut self, state: &Arc<HandlerState<F>>) -> Result<(), Error>
    where
        F: FnMut(Result<Notification, Error>) + Send + 'static,
    {
        let added = {
            let state = Arc::clone(state);
            TypedEventHandler::<
                MidiEndpointDeviceWatcher,
                MidiEndpointDeviceInformationAddedEventArgs,
            >::new(
                move |_, args: Ref<MidiEndpointDeviceInformationAddedEventArgs>| {
                    deliver_event(&state, args.as_ref(), |args| {
                        call!(Operation::AddedDevice, *args, AddedDevice() -> Option<MidiEndpointDeviceInformation>)
                            .and_then(|device| device.ok_or(Error::Refused { operation: Operation::AddedDevice }))
                            .and_then(|device| read_endpoint(&device))
                            .map(Notification::Added)
                    })
                },
            )
        };
        let token = call!(
            Operation::Added,
            self.device_watcher,
            Added(windows_core::Interface::as_raw(&added)) -> i64
        )?;
        self.tokens.push(Token::Added(token));
        let removed = {
            let state = Arc::clone(state);
            TypedEventHandler::<
                MidiEndpointDeviceWatcher,
                MidiEndpointDeviceInformationRemovedEventArgs,
            >::new(
                move |_, args: Ref<MidiEndpointDeviceInformationRemovedEventArgs>| {
                    deliver_event(&state, args.as_ref(), |args| {
                        // Only the id is read: what else a departed device still answers
                        // is not defined.
                        call!(Operation::RemovedDevice, *args, RemovedDevice() -> Option<MidiEndpointDeviceInformation>)
                            .and_then(|device| device.ok_or(Error::Refused { operation: Operation::RemovedDevice }))
                            .and_then(|device| {
                                call!(Operation::EndpointDeviceId, device, EndpointDeviceId() -> windows_core::HSTRING)
                            })
                            .map(|id| Notification::Removed(id.to_string_lossy()))
                    })
                },
            )
        };
        let token = call!(
            Operation::Removed,
            self.device_watcher,
            Removed(windows_core::Interface::as_raw(&removed)) -> i64
        )?;
        self.tokens.push(Token::Removed(token));
        let updated = {
            let state = Arc::clone(state);
            TypedEventHandler::<
                MidiEndpointDeviceWatcher,
                MidiEndpointDeviceInformationUpdatedEventArgs,
            >::new(
                move |_, args: Ref<MidiEndpointDeviceInformationUpdatedEventArgs>| {
                    deliver_event(&state, args.as_ref(), |args| {
                        call!(Operation::UpdatedDevice, *args, UpdatedDevice() -> Option<MidiEndpointDeviceInformation>)
                            .and_then(|device| device.ok_or(Error::Refused { operation: Operation::UpdatedDevice }))
                            .and_then(|device| read_endpoint(&device))
                            .map(Notification::Updated)
                    })
                },
            )
        };
        let token = call!(
            Operation::Updated,
            self.device_watcher,
            Updated(windows_core::Interface::as_raw(&updated)) -> i64
        )?;
        self.tokens.push(Token::Updated(token));
        let completed = {
            let state = Arc::clone(state);
            TypedEventHandler::<MidiEndpointDeviceWatcher, IInspectable>::new(move |_, _| {
                deliver(&state, Ok(Notification::EnumerationCompleted));
                Ok(())
            })
        };
        let token = call!(
            Operation::EnumerationCompleted,
            self.device_watcher,
            EnumerationCompleted(windows_core::Interface::as_raw(&completed)) -> i64
        )?;
        self.tokens.push(Token::EnumerationCompleted(token));
        let stopped = {
            let state = Arc::clone(state);
            TypedEventHandler::<MidiEndpointDeviceWatcher, IInspectable>::new(move |_, _| {
                deliver(&state, Err(Error::MonitorStopped));
                Ok(())
            })
        };
        let token = call!(
            Operation::Stopped,
            self.device_watcher,
            Stopped(windows_core::Interface::as_raw(&stopped)) -> i64
        )?;
        self.tokens.push(Token::Stopped(token));
        Ok(())
    }
}

/// Hands the handler one change, or why there is none.
fn deliver<F: FnMut(Result<Notification, Error>)>(
    state: &HandlerState<F>,
    change: Result<Notification, Error>,
) {
    // A panic of the handler is read off the fuse (`EndpointDeviceMonitor::has_panicked`).
    let delivered = state.fuse.run(|| {
        let mut handler = state.handler.lock();
        (*handler)(change);
    });
    count_undelivered(&state.losses, &delivered);
}

/// The body of an event handler: delivers what `read` makes of the event's arguments, or
/// `Error::Refused` when the service passes none.
fn deliver_event<F, A>(
    state: &HandlerState<F>,
    args: Option<&A>,
    read: impl FnOnce(&A) -> Result<Notification, Error>,
) -> windows_core::Result<()>
where
    F: FnMut(Result<Notification, Error>),
{
    let change = args.map_or(
        Err(Error::Refused {
            operation: Operation::EventArguments,
        }),
        read,
    );
    deliver(state, change);
    Ok(())
}

impl EndpointDeviceMonitor {
    /// Whether the change handler panicked. The panic was contained, and the handler is not
    /// called again.
    #[must_use]
    pub fn has_panicked(&self) -> bool {
        self.fuse.is_blown()
    }
}

impl Drop for EndpointDeviceMonitor {
    fn drop(&mut self) {
        // Failures are dropped on purpose, as in the drop of a `Connection`: a drop has nothing left
        // to undo and must neither panic nor report. The handlers go first, so the stop's own
        // `Stopped` event reaches nobody.
        for token in &self.tokens {
            let _ = match *token {
                Token::Added(t) => {
                    call!(Operation::RemoveAdded, self.device_watcher, RemoveAdded(t))
                }
                Token::Removed(t) => {
                    call!(
                        Operation::RemoveRemoved,
                        self.device_watcher,
                        RemoveRemoved(t)
                    )
                }
                Token::Updated(t) => {
                    call!(
                        Operation::RemoveUpdated,
                        self.device_watcher,
                        RemoveUpdated(t)
                    )
                }
                Token::EnumerationCompleted(t) => call!(
                    Operation::RemoveEnumerationCompleted,
                    self.device_watcher,
                    RemoveEnumerationCompleted(t)
                ),
                Token::Stopped(t) => {
                    call!(
                        Operation::RemoveStopped,
                        self.device_watcher,
                        RemoveStopped(t)
                    )
                }
            };
        }
        let _ = call!(Operation::Stop, self.device_watcher, Stop());
    }
}
