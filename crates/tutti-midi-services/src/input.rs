//! A connection to one endpoint: receives UMP words through a handler and sends them.
//! One type does both, so it lives here.

use std::sync::Arc;

use tutti_rt_lock::Mutex;
use tutti_rt_metrics::SharedCounter;
use tutti_rt_panic::Fuse;
use tutti_ump::Ump;
use tutti_units::Losses;
use windows_core::{HSTRING, IInspectable, Ref};

use crate::call::{abi, call, count_undelivered};
use crate::clock::Clock;
use crate::sys::Windows::Devices::Midi2::IMidiEndpointConnectionSource;
use crate::sys::Windows::Devices::Midi2::{
    IMidiEndpointMessageProcessingPlugin, IMidiMessageReceivedEventSource, MidiEndpointConnection,
    MidiEndpointConnectionSettings, MidiMessageProcessingPluginAddResult,
    MidiMessageReceivedEventArgs, MidiSendMessageResults, MidiSession,
};
use crate::sys::Windows::Foundation::TypedEventHandler;
use crate::transmission::transmissions;
use crate::{Error, Operation};

/// One message a connection received: the service's `MidiMessageReceivedEventArgs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Message {
    /// `Timestamp`: when the service received it, in ticks of its clock (see
    /// `Session::timestamp_frequency`).
    pub timestamp: u64,
    /// The message (`FillWordArray`).
    pub ump: Ump,
}

/// How a connection behaves: the service's `MidiEndpointConnectionSettings`. `Default` is
/// the service's default settings, which `Session::connect` uses.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ConnectionSettings {
    /// `WaitForEndpointReceiptOnSend`: when true, each send call waits for the service to
    /// confirm it got the message before returning. Sending gets slower, but in some cases
    /// it is more reliable. False by default.
    pub wait_for_endpoint_receipt_on_send: bool,
    /// `AutoReconnect`: when true, if the endpoint device disconnects and then comes back
    /// while the connection is still open, the connection reconnects to it automatically
    /// (and reports `EndpointDeviceEvent::Reconnected`). True by default.
    pub auto_reconnect: bool,
}

impl Default for ConnectionSettings {
    fn default() -> Self {
        Self {
            wait_for_endpoint_receipt_on_send: false,
            auto_reconnect: true,
        }
    }
}

/// What happened to the endpoint device a connection is for, as the service raises it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum EndpointDeviceEvent {
    /// `EndpointDeviceDisconnected`: the endpoint device disconnected.
    Disconnected,
    /// `EndpointDeviceReconnected`: the endpoint device reconnected. The service raises it
    /// only when `ConnectionSettings::auto_reconnect` is on.
    Reconnected,
}

/// A registered handler, by the event it is for, with the token its removal takes.
#[derive(Clone, Copy, Debug)]
enum Token {
    MessageReceived(i64),
    EndpointDeviceDisconnected(i64),
    EndpointDeviceReconnected(i64),
}

/// An open connection to an endpoint: the service's `MidiEndpointConnection`.
///
/// One connection both receives (through the handler `Session::connect` registers) and sends, so it
/// is one type with the service's word for it, not an input and an output.
///
/// [`close`](Self::close) closes it and reports how that went; dropping it closes it too, and
/// drops what fails: its handlers are removed and the session disconnects it. A
/// handler call already running finishes, and the handler is released after it.
#[derive(Debug)]
#[must_use = "dropping a connection closes it"]
pub struct Connection {
    /// The session the connection was made on, which disconnects it.
    session: MidiSession,
    connection: MidiEndpointConnection,
    clock: Clock,
    /// The connection's id, which the session disconnects it by.
    id: windows_core::GUID,
    /// The registered handlers, in the order they were registered.
    tokens: Vec<Token>,
    /// Contains a panic of a handler: the first one ends the delivery.
    fuse: Arc<Fuse>,
    /// The events no handler received: the one whose handler panicked, and each after it.
    losses: SharedCounter<Losses>,
    /// Whether `close` already undid the connection, so the drop has nothing left to do.
    closed: bool,
}

impl Connection {
    /// Creates the connection (with `settings`, or the service's defaults for `None`), adds
    /// `plugin` if there is one, registers the handlers it is given, then opens it: the service
    /// takes a plugin and sends nothing before the open, and its events are attached before it.
    pub(crate) fn open<F, G>(
        session: &MidiSession,
        clock: Clock,
        endpoint_id: &str,
        settings: Option<ConnectionSettings>,
        plugin: Option<&IMidiEndpointMessageProcessingPlugin>,
        on_message: Option<F>,
        on_device: Option<G>,
    ) -> Result<Self, Error>
    where
        F: FnMut(Result<Message, Error>) + Send + 'static,
        G: FnMut(EndpointDeviceEvent) + Send + 'static,
    {
        let (connection, id) = create_connection(session, endpoint_id, settings)?;
        let fuse = Arc::new(Fuse::new());
        let losses = SharedCounter::new();
        let registered = plugin
            .map_or(Ok(()), |plugin| add_plugin(&connection, plugin))
            .and_then(|()| register(&connection, &fuse, &losses, on_message, on_device));
        let tokens = match registered {
            Ok(tokens) => tokens,
            Err(e) => {
                // The error that came first is the one to report.
                let _ = disconnect(session, id);
                return Err(e);
            }
        };
        // From here a drop closes it, so a failed open undoes the registration.
        let this = Self {
            session: session.clone(),
            connection,
            clock,
            id,
            tokens,
            fuse,
            losses,
            closed: false,
        };
        // A failure returns with `this` dropped, which undoes the registration.
        if call!(Operation::Open, this.connection, Open() -> bool)? {
            Ok(this)
        } else {
            Err(Error::Refused {
                operation: Operation::Open,
            })
        }
    }

    /// The events no handler received: the one whose handler panicked and each after it, which
    /// count one [`lost`](Losses::lost) each.
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.losses.get()
    }

    /// Whether a handler panicked. The panic was contained, and the handlers are not called
    /// again.
    #[must_use]
    pub fn has_panicked(&self) -> bool {
        self.fuse.is_blown()
    }

    /// Sends `ump` now (`TimestampConstantSendImmediately`).
    ///
    /// # Errors
    ///
    /// `Error::Closed` for a closed connection, `Error::BufferFull` when the service cannot
    /// take the message now and `Error::MessageRefused` for any other refusal.
    pub fn send(&self, ump: &Ump) -> Result<(), Error> {
        self.send_timestamped(None, ump)
    }

    /// Sends `ump` at the timestamp `at`, in ticks of the service's clock. The service holds
    /// a message with a time ahead of its clock until then.
    ///
    /// # Errors
    ///
    /// As [`send`](Self::send), and `Error::TimestampOutOfRange` for a time too far ahead,
    /// which the service refuses.
    pub fn send_at(&self, at: u64, ump: &Ump) -> Result<(), Error> {
        self.send_timestamped(Some(at), ump)
    }

    /// The one send: at `at` ticks, or now for `None`.
    fn send_timestamped(&self, at: Option<u64>, ump: &Ump) -> Result<(), Error> {
        let timestamp = self.clock.timestamp(at);
        let words = ump.words();
        // `Ump::words` is one to four words, so both counts fit. Only the word count saturates,
        // to a count the service refuses; the array length is the slice's own, so the service
        // never reads past it (and a length that did not fit would send none).
        let count = u8::try_from(words.len()).unwrap_or(u8::MAX);
        let len = u32::try_from(words.len()).unwrap_or(0);
        let result = call!(
            Operation::SendSingleMessageWordArray,
            self.connection,
            SendSingleMessageWordArray(
                timestamp,
                0,
                count,
                len,
                words.as_ptr()
            ) -> MidiSendMessageResults
        )?;
        check_send_result(result)
    }

    /// Sends every message of `umps` now, as [`send`](Self::send) does one, in as few calls
    /// to the service as it takes. A call carries at most
    /// [`max_words_per_transmission`](Self::max_words_per_transmission) words and holds whole
    /// messages only: the split falls between messages, never inside one. Every message
    /// gets the same timestamp (now).
    ///
    /// The calls stop at the first one that fails. The calls before it were sent and have
    /// reached the endpoint, so a failure can leave a series of messages partly delivered.
    ///
    /// # Errors
    ///
    /// As [`send`](Self::send), and `Error::TransmissionWordCountExceeded` for a message that is
    /// longer than one transmission. `Error::Os` when the limit cannot be read.
    pub fn send_all(&self, umps: &[Ump]) -> Result<(), Error> {
        self.send_all_timestamped(None, umps)
    }

    /// Sends every message of `umps` at the timestamp `at`, as [`send_at`](Self::send_at) does
    /// one and [`send_all`](Self::send_all) does at once. Every message gets the same timestamp.
    ///
    /// # Errors
    ///
    /// As [`send_all`](Self::send_all), and `Error::TimestampOutOfRange` for a time too far
    /// ahead.
    pub fn send_all_at(&self, at: u64, umps: &[Ump]) -> Result<(), Error> {
        self.send_all_timestamped(Some(at), umps)
    }

    /// The one batch send: at `at` ticks, or now for `None`.
    fn send_all_timestamped(&self, at: Option<u64>, umps: &[Ump]) -> Result<(), Error> {
        if umps.is_empty() {
            return Ok(());
        }
        let max = usize::try_from(self.max_words_per_transmission()?).unwrap_or(usize::MAX);
        let calls = transmissions(umps, max).ok_or(Error::TransmissionWordCountExceeded)?;
        let words: Vec<u32> = umps.iter().flat_map(|ump| ump.words()).copied().collect();
        let timestamp = self.clock.timestamp(at);
        for range in calls {
            // Each call is handed its own words, whole messages within the service's limit
            // (a `u32`), so the count and the array length are the same and fit.
            let chunk = &words[range];
            let len =
                u32::try_from(chunk.len()).map_err(|_| Error::TransmissionWordCountExceeded)?;
            let result = call!(
                Operation::SendMultipleMessagesWordArray,
                self.connection,
                SendMultipleMessagesWordArray(timestamp, 0, len, len, chunk.as_ptr())
                    -> MidiSendMessageResults
            )?;
            check_send_result(result)?;
        }
        Ok(())
    }

    /// The most 32-bit words one call to the service carries
    /// (`GetSupportedMaxMidiWordsPerTransmission`). The service may change it, so it is read
    /// from the connection each time, never kept.
    ///
    /// # Errors
    ///
    /// `Error::Os` when the read fails.
    pub fn max_words_per_transmission(&self) -> Result<u32, Error> {
        call!(
            Operation::GetSupportedMaxMidiWordsPerTransmission,
            self.connection,
            GetSupportedMaxMidiWordsPerTransmission() -> u32
        )
    }

    /// Closes the connection: its handler is removed and the session disconnects it. The
    /// connection is gone after the call, whether it succeeds or not.
    ///
    /// A send on a connection the session or the service closed first is refused as
    /// `Error::Closed` by the service.
    ///
    /// # Errors
    ///
    /// `Error::Os` for the first step that fails (the handler's removal, then the
    /// session's disconnect). Both steps are tried, so the connection is closed as far as it
    /// can be.
    pub fn close(mut self) -> Result<(), Error> {
        self.closed = true;
        self.unregister_and_disconnect()
    }

    /// Removes the handlers and has the session disconnect the connection, trying each and
    /// returning the first failure.
    fn unregister_and_disconnect(&self) -> Result<(), Error> {
        let mut first = Ok(());
        for token in &self.tokens {
            // Each removal is tried, whatever the ones before it returned.
            first = first.and(self.unregister_handler(*token));
        }
        // A handler whose removal failed receives nothing once the session has disconnected
        // the connection.
        first.and(disconnect(&self.session, self.id))
    }

    /// Removes the handler registered under `token`.
    fn unregister_handler(&self, token: Token) -> Result<(), Error> {
        match token {
            Token::MessageReceived(token) => {
                let source: IMidiMessageReceivedEventSource = self.cast_connection()?;
                call!(
                    Operation::RemoveMessageReceived,
                    source,
                    RemoveMessageReceived(token)
                )
            }
            Token::EndpointDeviceDisconnected(token) => {
                let source: IMidiEndpointConnectionSource = self.cast_connection()?;
                call!(
                    Operation::RemoveEndpointDeviceDisconnected,
                    source,
                    RemoveEndpointDeviceDisconnected(token)
                )
            }
            Token::EndpointDeviceReconnected(token) => {
                let source: IMidiEndpointConnectionSource = self.cast_connection()?;
                call!(
                    Operation::RemoveEndpointDeviceReconnected,
                    source,
                    RemoveEndpointDeviceReconnected(token)
                )
            }
        }
    }

    /// The connection as the event source interface `I`.
    fn cast_connection<I: windows_core::Interface>(&self) -> Result<I, Error> {
        windows_core::Interface::cast(&self.connection)
            .map_err(Error::os_failure(Operation::QueryInterface))
    }
}

/// What a send's `MidiSendMessageResults` means: the first reason of a failure the call
/// names, or success.
fn check_send_result(result: MidiSendMessageResults) -> Result<(), Error> {
    if result.contains(MidiSendMessageResults::Succeeded) {
        Ok(())
    } else if result.contains(MidiSendMessageResults::EndpointConnectionClosedOrInvalid) {
        Err(Error::Closed)
    } else if result.contains(MidiSendMessageResults::BufferFull) {
        Err(Error::BufferFull)
    } else if result.contains(MidiSendMessageResults::TimestampOutOfRange) {
        Err(Error::TimestampOutOfRange)
    } else if result.contains(MidiSendMessageResults::TransmissionWordCountExceeded) {
        Err(Error::TransmissionWordCountExceeded)
    } else {
        Err(Error::MessageRefused { bits: result.0 })
    }
}

/// Has the session create the connection to `endpoint_id`, and reads its id.
fn create_connection(
    session: &MidiSession,
    endpoint_id: &str,
    settings: Option<ConnectionSettings>,
) -> Result<(MidiEndpointConnection, windows_core::GUID), Error> {
    let endpoint_id = HSTRING::from(endpoint_id);
    let connection = match settings {
        None => call!(
            Operation::CreateEndpointConnection,
            *session,
            CreateEndpointConnection(abi(&endpoint_id)) -> Option<MidiEndpointConnection>
        )?,
        Some(settings) => {
            let settings = MidiEndpointConnectionSettings::CreateInstance2(
                settings.wait_for_endpoint_receipt_on_send,
                settings.auto_reconnect,
            )
            .map_err(Error::os_failure(
                Operation::MidiEndpointConnectionSettingsCreateInstance,
            ))?;
            call!(
                Operation::CreateEndpointConnection,
                *session,
                CreateEndpointConnection2(
                    abi(&endpoint_id),
                    windows_core::Interface::as_raw(&settings)
                ) -> Option<MidiEndpointConnection>
            )?
        }
    }
    .ok_or(Error::Refused {
        operation: Operation::CreateEndpointConnection,
    })?;
    // The id is read once, so that closing never has a call to fail. A failure here leaves
    // the connection the session made registered with it until the session closes: with no
    // id there is nothing to disconnect it by.
    let source: IMidiEndpointConnectionSource = windows_core::Interface::cast(&connection)
        .map_err(Error::os_failure(Operation::QueryInterface))?;
    let id = call!(Operation::ConnectionId, source, ConnectionId() -> windows_core::GUID)?;
    Ok((connection, id))
}

/// Adds `plugin` to the connection.
fn add_plugin(
    connection: &MidiEndpointConnection,
    plugin: &IMidiEndpointMessageProcessingPlugin,
) -> Result<(), Error> {
    let added = call!(
        Operation::AddMessageProcessingPlugin,
        *connection,
        AddMessageProcessingPlugin(windows_core::Interface::as_raw(plugin))
            -> MidiMessageProcessingPluginAddResult
    )?;
    if added == MidiMessageProcessingPluginAddResult::Succeeded {
        Ok(())
    } else {
        Err(Error::Refused {
            operation: Operation::AddMessageProcessingPlugin,
        })
    }
}

/// Registers the handlers `connection` is given, and returns their tokens.
fn register<F, G>(
    connection: &MidiEndpointConnection,
    fuse: &Arc<Fuse>,
    losses: &SharedCounter<Losses>,
    on_message: Option<F>,
    on_device: Option<G>,
) -> Result<Vec<Token>, Error>
where
    F: FnMut(Result<Message, Error>) + Send + 'static,
    G: FnMut(EndpointDeviceEvent) + Send + 'static,
{
    let mut tokens = Vec::new();
    if let Some(on_message) = on_message {
        tokens.push(Token::MessageReceived(register_message(
            connection, fuse, losses, on_message,
        )?));
    }
    if let Some(on_device) = on_device {
        let on_device = Arc::new(Mutex::new(on_device));
        let source: IMidiEndpointConnectionSource = windows_core::Interface::cast(connection)
            .map_err(Error::os_failure(Operation::QueryInterface))?;
        let disconnected =
            device_handler(fuse, losses, &on_device, EndpointDeviceEvent::Disconnected);
        tokens.push(Token::EndpointDeviceDisconnected(call!(
            Operation::EndpointDeviceDisconnected,
            source,
            EndpointDeviceDisconnected(windows_core::Interface::as_raw(&disconnected)) -> i64
        )?));
        let reconnected =
            device_handler(fuse, losses, &on_device, EndpointDeviceEvent::Reconnected);
        tokens.push(Token::EndpointDeviceReconnected(call!(
            Operation::EndpointDeviceReconnected,
            source,
            EndpointDeviceReconnected(windows_core::Interface::as_raw(&reconnected)) -> i64
        )?));
    }
    Ok(tokens)
}

/// The handler of an endpoint device event: hands `event` to `on_device`, a panic of which
/// ends the delivery on `fuse` and never unwinds into the service.
fn device_handler<G: FnMut(EndpointDeviceEvent) + Send + 'static>(
    fuse: &Arc<Fuse>,
    losses: &SharedCounter<Losses>,
    on_device: &Arc<Mutex<G>>,
    event: EndpointDeviceEvent,
) -> TypedEventHandler<IMidiEndpointConnectionSource, IInspectable> {
    let (fuse, losses, on_device) = (Arc::clone(fuse), losses.clone(), Arc::clone(on_device));
    TypedEventHandler::<IMidiEndpointConnectionSource, IInspectable>::new(move |_, _| {
        let delivered = fuse.run(|| {
            let mut handler = on_device.lock();
            (*handler)(event);
        });
        count_undelivered(&losses, &delivered);
        Ok(())
    })
}

/// Registers `on_message` as the connection's message handler, and returns its token.
fn register_message<F>(
    connection: &MidiEndpointConnection,
    fuse: &Arc<Fuse>,
    losses: &SharedCounter<Losses>,
    on_message: F,
) -> Result<i64, Error>
where
    F: FnMut(Result<Message, Error>) + Send + 'static,
{
    let handler = Mutex::new(on_message);
    let (fuse, losses) = (Arc::clone(fuse), losses.clone());
    let received =
        TypedEventHandler::<IMidiMessageReceivedEventSource, MidiMessageReceivedEventArgs>::new(
            move |_, args: Ref<MidiMessageReceivedEventArgs>| {
                // A panic of the handler ends the delivery and is read off the fuse
                // (`Connection::has_panicked`); it never unwinds into the service.
                let delivered = fuse.run(|| {
                    if let Some(args) = args.as_ref() {
                        deliver(&handler, args);
                    } else {
                        let mut handler = handler.lock();
                        (*handler)(Err(Error::Refused {
                            operation: Operation::MessageArguments,
                        }));
                    }
                });
                count_undelivered(&losses, &delivered);
                Ok(())
            },
        );
    let source: IMidiMessageReceivedEventSource = windows_core::Interface::cast(connection)
        .map_err(Error::os_failure(Operation::QueryInterface))?;
    call!(
        Operation::MessageReceived,
        source,
        MessageReceived(windows_core::Interface::as_raw(&received)) -> i64
    )
}

/// Has the session disconnect the connection `id`.
fn disconnect(session: &MidiSession, id: windows_core::GUID) -> Result<(), Error> {
    call!(
        Operation::DisconnectEndpointConnection,
        *session,
        DisconnectEndpointConnection(id)
    )
}

impl Drop for Connection {
    fn drop(&mut self) {
        if !self.closed {
            // A drop runs possibly while unwinding and possibly after the session closed or
            // the service went away: there is nothing left to undo, and a failure must neither
            // panic nor be reported.
            let _ = self.unregister_and_disconnect();
        }
    }
}

/// Hands the handler one received message, or why there is none: a failed read, or a word
/// count that is not a whole message (the service sends whole messages).
fn deliver<F: FnMut(Result<Message, Error>)>(
    handler: &Mutex<F>,
    args: &MidiMessageReceivedEventArgs,
) {
    let received = read_message(args);
    let mut handler = handler.lock();
    (*handler)(received);
}

/// The message `args` carries, with its time.
fn read_message(args: &MidiMessageReceivedEventArgs) -> Result<Message, Error> {
    let mut words = [0u32; 4];
    let count = call!(
        Operation::FillWordArray,
        *args,
        FillWordArray(0, 4, words.as_mut_ptr()) -> u8
    )?;
    let ump = words
        .get(..usize::from(count))
        .and_then(|words| Ump::from_words(words).ok())
        .ok_or(Error::NotAMessage { words: count })?;
    let ticks = call!(Operation::Timestamp, *args, Timestamp() -> u64)?;
    Ok(Message {
        timestamp: ticks,
        ump,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **The default settings are the service's**: no wait for the endpoint's receipt and
    /// `AutoReconnect` on (`MidiEndpointConnectionSettings()`).
    #[test]
    fn the_default_settings_are_the_services_defaults() {
        assert_eq!(
            ConnectionSettings::default(),
            ConnectionSettings {
                wait_for_endpoint_receipt_on_send: false,
                auto_reconnect: true,
            }
        );
    }
}
