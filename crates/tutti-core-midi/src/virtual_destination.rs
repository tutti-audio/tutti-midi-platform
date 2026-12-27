//! A virtual destination: an endpoint this process creates that other apps write to.

use crate::client::Client;
use crate::endpoint_info::protocol_id;
use crate::error::{Error, Operation};
use crate::input::{Event, Receiver};
use crate::ports::{Destination, Endpoint};
use core_foundation::base::TCFType;
use core_foundation::string::CFString;
use coremidi_sys::{MIDIDestinationCreateWithProtocol, MIDIEndpointDispose, MIDIEndpointRef};
use std::fmt;
use tutti_ump::stream::Protocol;

/// A destination that your program makes, for other apps to send to.
///
/// Each message sent to it is handed to your closure on Core MIDI's delivery thread as an
/// [`Event::Message`](crate::Event::Message), one call per message, with its packet's timestamp as
/// a [`HostTime`](crate::HostTime). A packet that ends inside a message loses that tail, and the
/// closure is told with an [`Event::Lost`](crate::Event::Lost) after the packet's messages.
///
/// # Platform-specific behavior
///
/// Dropping it removes the endpoint. A lookup by its id then fails with `kMIDIObjectNotFound`
/// (-10842) on macOS 26.6. Whether and when it is listed
/// ([`destinations`](crate::destinations)) is Core MIDI's choice.
///
/// # Examples
///
/// ```no_run
/// use tutti_core_midi::{Client, Event, RunLoop, VirtualDestination};
/// use tutti_ump::stream::Protocol;
///
/// let client = Client::new("example", |_| {})?;
/// let _destination = VirtualDestination::new(client, "My synth", Protocol::Midi2, |event| {
///     if let Event::Message(message) = event {
///         println!("{:08x?}", message.ump.words());
///     }
/// })?;
/// RunLoop::current().run();
/// # Ok::<(), tutti_core_midi::Error>(())
/// ```
///
/// # Dropping
///
/// The drop disposes the endpoint, then waits for a callback in progress and drops your closure on
/// the dropping thread. After it, the closure is neither running nor callable. So do not drop a
/// destination inside its own callback: that deadlocks.
///
/// `MIDIServices.h` does not say whether a call already running has returned when
/// `MIDIEndpointDispose` does, or whether one can start after it. So the block Core MIDI calls is
/// never freed, and each destination keeps a few dozen bytes for the life of the process.
///
/// # A panic in the callback
///
/// A panic out of the callback is contained and ends the delivery: the callback is not called
/// again, so nothing sent after it arrives. [`has_panicked`](Self::has_panicked) reports it.
#[must_use = "dropping it removes the virtual destination"]
pub struct VirtualDestination {
    endpoint: Endpoint<Destination>,
    // Dropped after `endpoint` is disposed (see `Drop`).
    receiver: Receiver,
}

impl fmt::Debug for VirtualDestination {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VirtualDestination")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

impl VirtualDestination {
    /// Creates a virtual destination named `name` that carries `protocol`, calling `on_event` with
    /// each [`Event`] of what is sent to it.
    ///
    /// See [`VirtualDestination`] for an example.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Os`] when the endpoint cannot be created.
    pub fn new<F>(
        client: Client,
        name: &str,
        protocol: Protocol,
        on_event: F,
    ) -> Result<Self, Error>
    where
        F: FnMut(Event) + Send + 'static,
    {
        let protocol = protocol_id(protocol);
        let client = client.reference();
        let mut receiver = Receiver::for_events(on_event);
        let name = CFString::new(name);
        let mut endpoint: MIDIEndpointRef = 0;
        // SAFETY: `client` is a live client, `name` outlives the call, `endpoint`
        // is a valid out-pointer, and the block is a valid Objective-C block
        // CoreMIDI copies (and so retains) before the call returns; the block
        // never reads its reference-constant argument.
        let status = unsafe {
            MIDIDestinationCreateWithProtocol(
                client,
                name.as_concrete_TypeRef(),
                protocol,
                &mut endpoint,
                receiver.block(),
            )
        };
        Error::check(Operation::MIDIDestinationCreateWithProtocol, status)?;
        receiver.mark_handed_over();
        let Some(listed) = Endpoint::from_reference(endpoint) else {
            // SAFETY: `endpoint` was created above and is disposed once, here; the
            // receiver, dropped on return, then empties the callback as `Drop` does.
            unsafe { MIDIEndpointDispose(endpoint) };
            return Err(Error::NoObject(
                Operation::MIDIDestinationCreateWithProtocol,
            ));
        };
        Ok(Self {
            endpoint: listed,
            receiver,
        })
    }

    /// Returns the destination as an [`Endpoint`], as a listing gives it.
    ///
    /// Its [`id`](Endpoint::id) is what [`find_destination`](crate::find_destination) takes, and an
    /// [`Output`](crate::Output) can send to it. It is valid until this destination is dropped. After
    /// that a send to it fails or is ignored.
    ///
    /// # Examples
    ///
    /// A program that sends to itself:
    ///
    /// ```no_run
    /// use tutti_core_midi::{Output, VirtualDestination};
    /// use tutti_ump::Ump;
    /// use tutti_ump::stream::Protocol;
    ///
    /// fn loop_back(
    ///     output: &mut Output,
    ///     destination: &VirtualDestination,
    /// ) -> Result<(), tutti_core_midi::Error> {
    ///     let note_on = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    ///     output.send(&destination.endpoint(), Protocol::Midi2, &[note_on])
    /// }
    /// ```
    #[must_use]
    pub fn endpoint(&self) -> Endpoint<Destination> {
        self.endpoint
    }

    /// Returns `true` if the callback panicked. It is not called again.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_core_midi::VirtualDestination;
    ///
    /// fn check(destination: &VirtualDestination) {
    ///     if destination.has_panicked() {
    ///         println!("the destination delivers nothing more");
    ///     }
    /// }
    /// ```
    #[must_use]
    pub fn has_panicked(&self) -> bool {
        self.receiver.panic_flag().has_panicked()
    }
}

impl Drop for VirtualDestination {
    fn drop(&mut self) {
        // SAFETY: the endpoint is ours, created above and disposed once. The
        // receiver, dropped after this, then empties the callback.
        unsafe {
            MIDIEndpointDispose(self.endpoint.reference());
        }
    }
}
