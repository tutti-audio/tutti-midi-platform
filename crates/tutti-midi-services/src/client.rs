//! The service itself: its availability and a session with it.

use tutti_ump::Ump;
use windows_core::HSTRING;

use crate::call::{abi, call, statics};
use crate::clock::{Clock, TimestampFrequency};
use crate::input::{Connection, ConnectionSettings, EndpointDeviceEvent};
use crate::sys::Windows::Devices::Midi2::{IMidiApiStatics, MidiApi};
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
    /// delivery ([`Connection::panicked`]). `on_message` is dropped on whichever thread
    /// releases the API's handler last, which can be the connection's own thread when the
    /// connection closes while a message is delivered.
    ///
    /// # Errors
    ///
    /// `Error::Refused` when the service creates no connection (no such endpoint) or does
    /// not open it, and `Error::Os` when the handler's registration fails.
    pub fn connect<F>(&self, endpoint_id: &str, on_message: F) -> Result<Connection, Error>
    where
        F: FnMut(Result<(u64, Ump), Error>) + Send + 'static,
    {
        Connection::open(
            &self.session,
            self.clock,
            endpoint_id,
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
        Connection::open(
            &self.session,
            self.clock,
            endpoint_id,
            None,
            None::<fn(Result<(u64, Ump), Error>)>,
            None::<fn(EndpointDeviceEvent)>,
        )
    }

    /// Opens a connection as [`connect`](Self::connect) does, with `settings`, and reports what
    /// happens to the endpoint device: `on_device` receives
    /// `EndpointDeviceEvent::Disconnected` when it disconnects and
    /// `EndpointDeviceEvent::Reconnected` when it comes back with
    /// `ConnectionSettings::auto_reconnect` on. Without it a connection learns an unplugged
    /// device only from a failed send. `on_device` follows the same rules as `on_message`: it
    /// runs on the thread the API gives the connection, one call at a time, and is attached
    /// before the connection opens.
    ///
    /// # Errors
    ///
    /// As [`connect`](Self::connect), and `Error::Os` when the settings or the handlers'
    /// registration fail.
    pub fn connect_with<F, G>(
        &self,
        endpoint_id: &str,
        settings: ConnectionSettings,
        on_message: F,
        on_device: G,
    ) -> Result<Connection, Error>
    where
        F: FnMut(Result<(u64, Ump), Error>) + Send + 'static,
        G: FnMut(EndpointDeviceEvent) + Send + 'static,
    {
        Connection::open(
            &self.session,
            self.clock,
            endpoint_id,
            Some(settings),
            Some(on_message),
            Some(on_device),
        )
    }

    /// Opens a send-only connection as [`connect_send_only`](Self::connect_send_only) does,
    /// with `settings`, and reports what happens to the endpoint device to `on_device`, as
    /// [`connect_with`](Self::connect_with) does.
    ///
    /// # Errors
    ///
    /// As [`connect_with`](Self::connect_with), less the message handler's registration.
    pub fn connect_send_only_with<G>(
        &self,
        endpoint_id: &str,
        settings: ConnectionSettings,
        on_device: G,
    ) -> Result<Connection, Error>
    where
        G: FnMut(EndpointDeviceEvent) + Send + 'static,
    {
        Connection::open(
            &self.session,
            self.clock,
            endpoint_id,
            Some(settings),
            None::<fn(Result<(u64, Ump), Error>)>,
            Some(on_device),
        )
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
            .map_err(crate::error::call(Operation::MidiSessionClose))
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
