//! The service itself: its availability and a session with it.

use windows_core::HSTRING;

use crate::call::{abi, call, statics};
use crate::clock::{Clock, TimestampFrequency};
use crate::input::{Connection, ConnectionSettings, EndpointDeviceEvent, Message};
use crate::sys::Windows::Devices::Midi2::{
    IMidiApiStatics, IMidiEndpointMessageProcessingPlugin, MidiApi,
};
use crate::sys::Windows::Devices::Midi2::{IMidiSessionStatics, MidiSession};
use crate::{Error, Operation};

/// Starts the MIDI service if it is stopped and answers whether it is running.
///
/// # Errors
///
/// `Error::ApiMissing` when the API is not present, `Error::ServiceUnavailable` when the
/// service is disabled or the PC is in its Legacy API mode.
pub fn ensure_service_available() -> Result<(), Error> {
    let api = statics::<MidiApi, IMidiApiStatics>()?;
    if call!(Operation::EnsureServiceAvailable, api, EnsureServiceAvailable() -> bool)? {
        Ok(())
    } else {
        Err(Error::ServiceUnavailable)
    }
}

/// A session: the app's identity with the service, which its endpoint connections belong to.
///
/// Dropping it closes it, and with it every connection made from it.
#[derive(Debug)]
#[must_use = "dropping a session closes it"]
pub struct Session {
    session: MidiSession,
    clock: Clock,
    closed: bool,
}

impl Session {
    /// Creates a session named `name` with the service.
    ///
    /// It does not start the service: call [`ensure_service_available`] first when it may be
    /// stopped. The first call into the API on a thread that has not initialised COM joins
    /// the process's multithreaded apartment.
    ///
    /// # Errors
    ///
    /// `Error::ApiMissing` when the API is not present, `Error::Os` when a read fails,
    /// `Error::Refused` when the service creates no session (it is not running) and
    /// `Error::ZeroClockFrequency` for a clock that reports no frequency.
    pub fn create(name: &str) -> Result<Self, Error> {
        let clock = Clock::new()?;
        let statics = statics::<MidiSession, IMidiSessionStatics>()?;
        let name = HSTRING::from(name);
        let session =
            call!(Operation::MidiSessionCreate, statics, Create(abi(&name)) -> Option<MidiSession>)?
                .ok_or(Error::Refused {
                    operation: Operation::MidiSessionCreate,
                })?;
        Ok(Self {
            session,
            clock,
            closed: false,
        })
    }

    /// The frequency of the service's clock, whose ticks are the timestamps `send` takes and
    /// `connect`'s handler receives.
    #[must_use]
    pub fn timestamp_frequency(&self) -> TimestampFrequency {
        self.clock.frequency
    }

    /// How far ahead of [`now`](Self::now) the service schedules a message, in ticks
    /// (`MidiClock.TimestampConstantMessageQueueMaximumFutureTicks`). A message sent
    /// further ahead fails with `Error::TimestampOutOfRange`.
    ///
    /// The service does not take sends as far ahead as this says. Microsoft's `MidiClock` page
    /// reads "How far ahead you can schedule a message, in ticks. It's currently five minutes."
    /// and the constant is 3e9 ticks (300 s at the clock's 10 MHz), yet on Windows 11 25H2
    /// (build 26200.10251) with Windows MIDI Services Preview 15 the service takes a send 20.0 s
    /// ahead and refuses one 20.1 s ahead. The constant is the most a send can ask for; the
    /// service may refuse a send earlier, with `Error::TimestampOutOfRange`.
    #[must_use]
    pub fn maximum_future_ticks(&self) -> u64 {
        self.clock.maximum_future_ticks
    }

    /// The service's clock now, in ticks: a point to send at or to compare a received
    /// timestamp with.
    ///
    /// # Errors
    ///
    /// `Error::ApiMissing` when the API is not present, `Error::Os` when the read fails.
    pub fn now(&self) -> Result<u64, Error> {
        self.clock.now()
    }

    /// Opens a connection to the endpoint with device id `endpoint_id` (an `Endpoint::id`).
    /// `on_message` receives each message the endpoint sends: its timestamp, in ticks of the
    /// service's clock (see [`timestamp_frequency`](Self::timestamp_frequency)), and the message. A
    /// message the service delivered that cannot be read is the `Err` it receives in its
    /// place (`Error::Os` for a failed read, `Error::NotAMessage` for a word count that is
    /// not a whole message), so a caller counts each drop.
    ///
    /// `on_message` runs on the thread the API gives the connection, not the caller's, one
    /// message at a time: the connection waits for it to finish before it hands over the next
    /// message. Microsoft's two rules for the handler:
    ///
    /// - Keep it fast. A handler that cannot keep up lets the incoming message queue fill,
    ///   which causes errors, and a device can send a lot of messages in a very short time.
    /// - For slow work on incoming messages, copy them to your own queue and process them on
    ///   another thread.
    ///
    /// A panic out of it is contained at the handler's `extern` boundary and ends the
    /// delivery ([`Connection::has_panicked`]). `on_message` is dropped on whichever thread
    /// releases the API's handler last, which can be the connection's own thread when the
    /// connection closes while a message is delivered.
    ///
    /// # Errors
    ///
    /// `Error::Refused` when the service creates no connection (no such endpoint) or does
    /// not open it, and `Error::Os` when the handler's registration fails.
    pub fn connect<F>(&self, endpoint_id: &str, on_message: F) -> Result<Connection, Error>
    where
        F: FnMut(Result<Message, Error>) + Send + 'static,
    {
        self.open_connection(
            endpoint_id,
            None,
            None,
            Some(on_message),
            None::<fn(EndpointDeviceEvent)>,
        )
    }

    /// Opens a connection to the endpoint with device id `endpoint_id` that only sends: no
    /// handler is registered, so nothing reads what the endpoint sends.
    ///
    /// # Errors
    ///
    /// As [`connect`](Self::connect), less the handler's registration.
    pub fn connect_send_only(&self, endpoint_id: &str) -> Result<Connection, Error> {
        self.open_connection(
            endpoint_id,
            None,
            None,
            None::<fn(Result<Message, Error>)>,
            None::<fn(EndpointDeviceEvent)>,
        )
    }

    /// Opens a connection of this session with everything it can be given.
    pub(crate) fn open_connection<F, G>(
        &self,
        endpoint_id: &str,
        settings: Option<ConnectionSettings>,
        plugin: Option<&IMidiEndpointMessageProcessingPlugin>,
        on_message: Option<F>,
        on_device: Option<G>,
    ) -> Result<Connection, Error>
    where
        F: FnMut(Result<Message, Error>) + Send + 'static,
        G: FnMut(EndpointDeviceEvent) + Send + 'static,
    {
        Connection::open(
            &self.session,
            self.clock,
            endpoint_id,
            settings,
            plugin,
            on_message,
            on_device,
        )
    }

    /// Starts a connection to the endpoint with device id `endpoint_id` that takes
    /// [`settings`](ConnectionBuilder::settings), a message handler and a device handler, each
    /// optional. [`connect`](Self::connect) and [`connect_send_only`](Self::connect_send_only)
    /// are the two common cases of it.
    pub fn connection<'a>(&'a self, endpoint_id: &'a str) -> ConnectionBuilder<'a> {
        ConnectionBuilder {
            session: self,
            endpoint_id,
            settings: None,
            on_message: None,
            on_device: None,
        }
    }

    /// Closes the session and its connections.
    ///
    /// # Errors
    ///
    /// `Error::Os` when the close fails; the session is closed as far as it can be.
    pub fn close(mut self) -> Result<(), Error> {
        self.closed = true;
        self.session
            .Close()
            .map_err(Error::os_failure(Operation::MidiSessionClose))
    }
}

/// A connection to open, with the options [`Session::connect`] does not take. Made by
/// [`Session::connection`] and opened by [`open`](Self::open).
#[must_use = "a connection builder does nothing until it is opened"]
pub struct ConnectionBuilder<'a> {
    session: &'a Session,
    endpoint_id: &'a str,
    settings: Option<ConnectionSettings>,
    on_message: Option<MessageHandler>,
    on_device: Option<DeviceHandler>,
}

type MessageHandler = Box<dyn FnMut(Result<Message, Error>) + Send + 'static>;
type DeviceHandler = Box<dyn FnMut(EndpointDeviceEvent) + Send + 'static>;

impl std::fmt::Debug for ConnectionBuilder<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ConnectionBuilder")
            .field("endpoint_id", &self.endpoint_id)
            .field("settings", &self.settings)
            .field("on_message", &self.on_message.is_some())
            .field("on_device", &self.on_device.is_some())
            .finish_non_exhaustive()
    }
}

impl ConnectionBuilder<'_> {
    /// Opens the connection with `settings`; the service's defaults when this is not called.
    pub fn settings(mut self, settings: ConnectionSettings) -> Self {
        self.settings = Some(settings);
        self
    }

    /// Receives each message the endpoint sends, as [`Session::connect`]'s handler does. With
    /// none, the connection only sends.
    pub fn on_message(
        mut self,
        on_message: impl FnMut(Result<Message, Error>) + Send + 'static,
    ) -> Self {
        self.on_message = Some(Box::new(on_message));
        self
    }

    /// Reports what happens to the endpoint device: `on_device` receives
    /// `EndpointDeviceEvent::Disconnected` when it disconnects and
    /// `EndpointDeviceEvent::Reconnected` when it comes back with
    /// `ConnectionSettings::auto_reconnect` on. Without it a connection learns an unplugged
    /// device only from a failed send. `on_device` follows the same rules as a message handler:
    /// it runs on the thread the API gives the connection, one call at a time, and is attached
    /// before the connection opens.
    pub fn on_device(
        mut self,
        on_device: impl FnMut(EndpointDeviceEvent) + Send + 'static,
    ) -> Self {
        self.on_device = Some(Box::new(on_device));
        self
    }

    /// Opens the connection.
    ///
    /// # Errors
    ///
    /// As [`Session::connect`], and `Error::Os` when the settings or the handlers'
    /// registration fail.
    pub fn open(self) -> Result<Connection, Error> {
        self.session.open_connection(
            self.endpoint_id,
            self.settings,
            None,
            self.on_message,
            self.on_device,
        )
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        if !self.closed {
            // A failed close leaves nothing to do: the session is released next.
            let _ = self.session.Close();
        }
    }
}
