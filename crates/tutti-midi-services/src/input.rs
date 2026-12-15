//! A connection to one endpoint: receives UMP words through a handler and sends them.
//! One type does both, so it lives here.

use std::sync::Arc;

use tutti_rt_lock::Mutex;
use tutti_rt_panic::Fuse;
use tutti_ump::Ump;
use windows_core::{HSTRING, Ref};

use crate::call::{abi, call};
use crate::clock::Clock;
use crate::sys::Windows::Devices::Midi2::IMidiEndpointConnectionSource;
use crate::sys::Windows::Devices::Midi2::{
    IMidiMessageReceivedEventSource, MidiEndpointConnection, MidiMessageReceivedEventArgs,
    MidiSendMessageResults, MidiSession,
};
use crate::sys::Windows::Foundation::TypedEventHandler;
use crate::transmission::transmissions;
use crate::{Error, Operation};

/// An open connection to an endpoint: the service's `MidiEndpointConnection`.
///
/// One connection both receives (through the handler `Session::connect` registers) and sends, so it
/// is one type with the service's word for it, not an input and an output.
///
/// [`close`](Self::close) closes it and reports how that went; dropping it closes it too, and
/// drops what fails: its message handler is removed and the session disconnects it. A
/// handler call already running finishes, and the handler is released after it.
#[derive(Debug)]
pub struct Connection {
    /// The session the connection was made on, which disconnects it.
    session: MidiSession,
    connection: MidiEndpointConnection,
    clock: Clock,
    /// The connection's id, which the session disconnects it by.
    id: windows_core::GUID,
    /// The token of the registered message handler, `None` for a connection that receives
    /// into none.
    token: Option<i64>,
    /// Contains a panic of the message handler: the first one ends the delivery.
    fuse: Arc<Fuse>,
    /// Whether `close` already undid the connection, so the drop has nothing left to do.
    closed: bool,
}

impl Connection {
    /// Creates the connection, registers `on_message` as its handler, then opens it: the
    /// service sends nothing before the open.
    pub(crate) fn open_receiving<F>(
        session: &MidiSession,
        clock: Clock,
        endpoint_id: &str,
        on_message: F,
    ) -> Result<Self, Error>
    where
        F: FnMut(Result<(u64, Ump), Error>) + Send + 'static,
    {
        let (connection, id) = create(session, endpoint_id)?;
        let fuse = Arc::new(Fuse::new());
        match register(&connection, &fuse, on_message) {
            Ok(token) => Self::open(session, clock, connection, id, Some((token, fuse))),
            Err(e) => {
                // The registration's error is the one to report.
                let _ = disconnect(session, id);
                Err(e)
            }
        }
    }

    /// Creates the connection and opens it with no handler: nothing reads what the endpoint
    /// sends.
    pub(crate) fn open_send_only(
        session: &MidiSession,
        clock: Clock,
        endpoint_id: &str,
    ) -> Result<Self, Error> {
        let (connection, id) = create(session, endpoint_id)?;
        Self::open(session, clock, connection, id, None)
    }

    /// Opens `connection`, whose handler is registered under `token` if it has one.
    fn open(
        session: &MidiSession,
        clock: Clock,
        connection: MidiEndpointConnection,
        id: windows_core::GUID,
        registered: Option<(i64, Arc<Fuse>)>,
    ) -> Result<Self, Error> {
        let (token, fuse) = match registered {
            Some((token, fuse)) => (Some(token), fuse),
            None => (None, Arc::new(Fuse::new())),
        };
        // From here a drop closes it, so a failed open undoes the registration.
        let this = Self {
            session: session.clone(),
            connection,
            clock,
            id,
            token,
            fuse,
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

    /// Whether the message handler panicked. The panic was contained, and the handler is
    /// not called again.
    #[must_use]
    pub fn panicked(&self) -> bool {
        self.fuse.is_blown()
    }

    /// Sends `ump` at the timestamp `at`, in ticks of the service's clock, or now for
    /// `None`. The service holds a message with a time ahead of its clock until then.
    ///
    /// # Errors
    ///
    /// `Error::Closed` for a closed connection, `Error::TimestampOutOfRange` for one too far ahead, which the service
    /// refuses, `Error::BufferFull` when the service cannot take the message now and
    /// `Error::MessageRefused` for any other refusal.
    pub fn send(&self, at: Option<u64>, ump: &Ump) -> Result<(), Error> {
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
        send_result(result)
    }

    /// Sends every message of `umps` at the timestamp `at`, as `send` does one, in as few calls
    /// to the service as it takes. A call carries at most
    /// [`max_words_per_transmission`](Self::max_words_per_transmission) words and holds whole
    /// messages only: the split falls between messages, never inside one. Every message
    /// gets the same timestamp.
    ///
    /// The calls stop at the first one that fails. The calls before it were sent and have
    /// reached the endpoint, so a failure can leave a run of messages partly delivered.
    ///
    /// # Errors
    ///
    /// As [`send`](Self::send), and `Error::TransmissionWordCountExceeded` for a message that is
    /// longer than one transmission. `Error::Os` when the limit cannot be read.
    pub fn send_all(&self, at: Option<u64>, umps: &[Ump]) -> Result<(), Error> {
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
            send_result(result)?;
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
        self.undo()
    }

    /// Removes the handler and has the session disconnect the connection, trying both and
    /// returning the first failure.
    fn undo(&self) -> Result<(), Error> {
        let removed = match self.token {
            Some(token) => {
                let source: Result<IMidiMessageReceivedEventSource, _> =
                    windows_core::Interface::cast(&self.connection);
                match source {
                    Ok(source) => call!(
                        Operation::RemoveMessageReceived,
                        source,
                        RemoveMessageReceived(token)
                    ),
                    Err(e) => Err(crate::error::call(Operation::QueryInterface)(e)),
                }
            }
            None => Ok(()),
        };
        // A handler whose removal failed receives nothing once the session has disconnected
        // the connection.
        removed.and(disconnect(&self.session, self.id))
    }
}

/// What a send's `MidiSendMessageResults` means: the first reason of a failure the call
/// names, or success.
fn send_result(result: MidiSendMessageResults) -> Result<(), Error> {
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
fn create(
    session: &MidiSession,
    endpoint_id: &str,
) -> Result<(MidiEndpointConnection, windows_core::GUID), Error> {
    let endpoint_id = HSTRING::from(endpoint_id);
    let connection = call!(
        Operation::CreateEndpointConnection,
        *session,
        CreateEndpointConnection(abi(&endpoint_id)) -> Option<MidiEndpointConnection>
    )?
    .ok_or(Error::Refused {
        operation: Operation::CreateEndpointConnection,
    })?;
    // The id is read once, so that closing never has a call to fail. A failure here leaves
    // the connection the session made registered with it until the session closes: with no
    // id there is nothing to disconnect it by.
    let source: IMidiEndpointConnectionSource = windows_core::Interface::cast(&connection)
        .map_err(crate::error::call(Operation::QueryInterface))?;
    let id = call!(Operation::ConnectionId, source, ConnectionId() -> windows_core::GUID)?;
    Ok((connection, id))
}

/// Registers `on_message` as the connection's message handler, and returns its token.
fn register<F>(
    connection: &MidiEndpointConnection,
    fuse: &Arc<Fuse>,
    on_message: F,
) -> Result<i64, Error>
where
    F: FnMut(Result<(u64, Ump), Error>) + Send + 'static,
{
    let handler = Mutex::new(on_message);
    let fuse = Arc::clone(fuse);
    let received =
        TypedEventHandler::<IMidiMessageReceivedEventSource, MidiMessageReceivedEventArgs>::new(
            move |_, args: Ref<MidiMessageReceivedEventArgs>| {
                // A panic of the handler ends the delivery and is read off the fuse
                // (`Connection::panicked`); it never unwinds into the service.
                let _ = fuse.run(|| {
                    if let Some(args) = args.as_ref() {
                        deliver(&handler, args);
                    } else {
                        let mut handler = handler.lock();
                        (*handler)(Err(Error::Refused {
                            operation: Operation::MessageArguments,
                        }));
                    }
                });
                Ok(())
            },
        );
    let source: IMidiMessageReceivedEventSource = windows_core::Interface::cast(connection)
        .map_err(crate::error::call(Operation::QueryInterface))?;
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
            let _ = self.undo();
        }
    }
}

/// Hands the handler one received message, or why there is none: a failed read, or a word
/// count that is not a whole message (the service sends whole messages).
fn deliver<F: FnMut(Result<(u64, Ump), Error>)>(
    handler: &Mutex<F>,
    args: &MidiMessageReceivedEventArgs,
) {
    let received = read(args);
    let mut handler = handler.lock();
    (*handler)(received);
}

/// The message `args` carries, with its time.
fn read(args: &MidiMessageReceivedEventArgs) -> Result<(u64, Ump), Error> {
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
    Ok((ticks, ump))
}
