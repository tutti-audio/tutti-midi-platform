//! A virtual destination: an endpoint this process creates that other apps write to.

use crate::client::Client;
use crate::endpoint_info::protocol_id;
use crate::error::{Error, Operation};
use crate::input::{Message, Receiver};
use crate::ports::{Destination, Endpoint};
use core_foundation::base::TCFType;
use core_foundation::string::CFString;
use coremidi_sys::{MIDIDestinationCreateWithProtocol, MIDIEndpointDispose, MIDIEndpointRef};
use std::fmt;
use tutti_ump::stream::Protocol;
use tutti_units::Losses;

/// A CoreMIDI virtual destination that receives UMP in the protocol given to
/// [`new`](Self::new): other apps see a UMP-capable destination, and every UMP message sent to it is
/// handed to the callback given at creation, on CoreMIDI's delivery thread, with
/// its time. A packet carries several messages back to back, each one's length
/// in its message type; the callback gets one call per message, in order, with
/// its packet's time. The time is the packet's own timestamp as a [`HostTime`](crate::HostTime),
/// the Mach host clock's reading ([`HostTime::now`](crate::HostTime::now) reads the same clock;
/// [`Timebase`](crate::Timebase) converts it to a duration). A packet that ends inside a message drops that tail and counts it
/// ([`losses`](Self::losses)). Owns its endpoint, which is disposed on
/// drop.
///
/// # A panic in the callback
///
/// A panic out of the callback is contained and ends the delivery: the callback
/// is not called again ([`has_panicked`](Self::has_panicked)).
///
/// # Drop
///
/// `MIDIServices.h` does not say whether a call already running on CoreMIDI's
/// thread has returned when `MIDIEndpointDispose` does, nor whether one can
/// start after it. The drop therefore disposes the endpoint, then takes the
/// callback out of the state it shares with the block under the callback's lock:
/// it waits for a call in progress, and afterwards the callback is neither
/// running nor callable, and is dropped on the dropping thread. The block itself
/// is never freed, so a call CoreMIDI still has in flight finds the state empty:
/// each destination keeps a few dozen bytes for the life of the process.
///
/// Dropping a destination from inside its own callback deadlocks, since the
/// callback holds that lock.
///
/// Whether and when the destination is listed ([`destinations`](crate::destinations))
/// is Core MIDI's: the binding disposes the endpoint on drop, and a lookup by its id
/// ([`find_destination`](crate::find_destination)) then fails with
/// `kMIDIObjectNotFound` (-10842) on macOS 26.6.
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
    /// Publishes a virtual destination named `name` carrying `protocol` on
    /// `client`; `on_ump` gets each message sent to it.
    ///
    /// # Errors
    ///
    /// [`Error::Os`] when the endpoint cannot be created.
    pub fn new<F>(client: Client, name: &str, protocol: Protocol, on_ump: F) -> Result<Self, Error>
    where
        F: FnMut(Message) + Send + 'static,
    {
        let protocol = protocol_id(protocol);
        let client = client.reference();
        let mut receiver = Receiver::for_messages(on_ump);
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

    /// The endpoint `MIDIDestinationCreateWithProtocol` made, as the [`Endpoint`] a
    /// listing or a find gives: its [`id`](Endpoint::id) is the key of
    /// [`find_destination`](crate::find_destination), and an
    /// [`Output`](crate::Output) sends to it. It stays valid until this destination
    /// is dropped; afterwards a send to it fails or is ignored and a find of its id
    /// fails.
    #[must_use]
    pub fn endpoint(&self) -> Endpoint<Destination> {
        self.endpoint
    }

    /// The events lost: each packet that ended inside a message, whose tail was
    /// dropped, counts one [`lost`](Losses::lost).
    #[must_use]
    pub fn losses(&self) -> Losses {
        self.receiver.counts().losses()
    }

    /// Whether the callback panicked. The panic was contained, and the callback
    /// is not called again.
    #[must_use]
    pub fn has_panicked(&self) -> bool {
        self.receiver.counts().has_panicked()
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
