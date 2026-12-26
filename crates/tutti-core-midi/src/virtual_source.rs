//! A virtual source: an endpoint this process creates that other apps read.

use crate::client::Client;
use crate::clock::HostTime;
use crate::endpoint_info::protocol_id;
use crate::error::{Error, Operation};
use crate::output::{EventList, event_list_words};
use crate::ports::{Endpoint, Source};
use core_foundation::base::TCFType;
use core_foundation::string::CFString;
use coremidi_sys::{
    MIDIEndpointDispose, MIDIEndpointRef, MIDIProtocolID, MIDIReceivedEventList,
    MIDISourceCreateWithProtocol,
};
use tutti_ump::Ump;
use tutti_ump::stream::Protocol;

/// A source that your program makes, for other apps to read from.
///
/// Use it to send MIDI to whoever listens. It carries UMP words end to end, so JR Timestamps and
/// other MIDI 2.0 messages reach them. To be a device that also receives, or that has Function
/// Blocks, use [`VirtualEndpoint`](crate::VirtualEndpoint).
///
/// # Platform-specific behavior
///
/// Dropping it disposes the endpoint (`MIDIEndpointDispose`). A lookup by its id then fails with
/// `kMIDIObjectNotFound` (-10842) on macOS 26.6. Whether and when it is listed
/// ([`sources`](crate::sources)) is Core MIDI's choice.
///
/// # Examples
///
/// ```no_run
/// use tutti_core_midi::{Client, HostTime, VirtualSource};
/// use tutti_ump::Ump;
/// use tutti_ump::stream::Protocol;
///
/// let client = Client::new("example", |_| {})?;
/// let source = VirtualSource::new(client, "My sequencer", Protocol::Midi2)?;
/// source.send_at(HostTime::now(), &Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]))?;
/// # Ok::<(), tutti_core_midi::Error>(())
/// ```
#[derive(Debug)]
#[must_use = "dropping it removes the virtual source"]
pub struct VirtualSource {
    source: Endpoint<Source>,
    protocol: MIDIProtocolID,
}

impl VirtualSource {
    /// Creates a virtual source named `name` that carries `protocol`.
    ///
    /// See [`VirtualSource`] for an example.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Os`] when Core MIDI refuses the endpoint.
    pub fn new(client: Client, name: &str, protocol: Protocol) -> Result<Self, Error> {
        let protocol = protocol_id(protocol);
        let source_name = CFString::new(name);
        let client = client.reference();

        let mut source: MIDIEndpointRef = 0;
        // SAFETY: `client` is the live process-wide client; `source_name` outlives
        // the call and `source` is a valid out-pointer.
        let status = unsafe {
            MIDISourceCreateWithProtocol(
                client,
                source_name.as_concrete_TypeRef(),
                protocol,
                &mut source,
            )
        };
        Error::check(Operation::MIDISourceCreateWithProtocol, status)?;
        let Some(endpoint) = Endpoint::from_reference(source) else {
            // SAFETY: `source` was created above and is disposed once, here.
            unsafe { MIDIEndpointDispose(source) };
            return Err(Error::NoObject(Operation::MIDISourceCreateWithProtocol));
        };
        Ok(Self {
            source: endpoint,
            protocol,
        })
    }

    /// Returns the source as an [`Endpoint`], as a listing gives it.
    ///
    /// Its [`id`](Endpoint::id) is what [`find_source`](crate::find_source) takes. It is valid until
    /// this source is dropped. After that a read of it returns `None` and a lookup of its id fails.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_core_midi::{VirtualSource, find_source};
    ///
    /// fn check(source: &VirtualSource) -> Result<(), tutti_core_midi::Error> {
    ///     let endpoint = source.endpoint();
    ///     assert_eq!(find_source(endpoint.id())?, endpoint);
    ///     Ok(())
    /// }
    /// ```
    #[must_use]
    pub fn endpoint(&self) -> Endpoint<Source> {
        self.source
    }

    /// Sends one message to those reading the source, stamped `at`.
    ///
    /// A virtual source puts the time on what it sends: 0 is not "now" here, and readers take it as
    /// the time 0 (`MIDIServices.h`: "the driver or virtual source is responsible for putting proper
    /// timestamps in the packets"). For "now", pass [`HostTime::now`].
    ///
    /// Core MIDI copies the message's words before the call returns. See [`VirtualSource`] for an
    /// example.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Os`] when `MIDIReceivedEventList` returns a non-zero status.
    pub fn send_at(&self, at: HostTime, ump: &Ump) -> Result<(), Error> {
        publish(self.source.reference(), self.protocol, at, ump)
    }
}

/// Publishes one UMP message on the source `endpoint` in `protocol`, stamped `at`.
///
/// `endpoint` is a live source: the caller keeps it alive across the call, and
/// disposes it only when no call is running. The list CoreMIDI reads is built here and copied by the call.
pub(crate) fn publish(
    endpoint: MIDIEndpointRef,
    protocol: MIDIProtocolID,
    at: HostTime,
    ump: &Ump,
) -> Result<(), Error> {
    // A single message is at most 4 words, one packet.
    let mut buffer = [0u32; event_list_words(1, 4)];
    let list = EventList::new(&mut buffer, protocol, [(at.get(), ump.words())])?;
    // SAFETY: `endpoint` is a live source (the caller's contract), and `list`
    // points to an initialised event list that outlives the call, which CoreMIDI
    // copies.
    let status = unsafe { MIDIReceivedEventList(endpoint, list.as_ptr()) };

    Error::check(Operation::MIDIReceivedEventList, status)
}

impl Drop for VirtualSource {
    fn drop(&mut self) {
        // SAFETY: the endpoint was created in `new` and is disposed exactly once,
        // here. Its client is process-wide and outlives it.
        unsafe { MIDIEndpointDispose(self.source.reference()) };
    }
}

#[cfg(test)]
mod source_tests {
    use super::*;
    use crate::client::test_client;

    /// A message of every length reaches the endpoint: a 1-word JR Timestamp, a
    /// 2-word MIDI 2.0 note and a 4-word SysEx8 each fit the event list.
    #[test]
    fn a_message_of_each_length_is_sent() {
        let source = VirtualSource::new(test_client(), "tutti-core-midi-test", Protocol::Midi2)
            .expect("CoreMIDI");
        assert_eq!(
            source.send_at(HostTime::now(), &Ump::masked([0x0020_1234, 0, 0, 0])),
            Ok(())
        );
        assert_eq!(
            source.send_at(
                HostTime::now(),
                &Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0])
            ),
            Ok(())
        );
        assert_eq!(
            source.send_at(HostTime::now(), &Ump::masked([0x5001_0000, 1, 2, 3])),
            Ok(())
        );
    }
}
