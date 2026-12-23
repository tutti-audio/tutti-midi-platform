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

/// A CoreMIDI virtual source (`MIDISourceCreateWithProtocol`) that speaks the UMP protocol it was created with.
///
/// It carries UMP words end to end, so JR Timestamps and other MIDI-2-only
/// messages survive to the wire. Owns its endpoint, which is disposed on drop.
///
/// Whether and when the source is listed ([`sources`](crate::sources)) is Core MIDI's:
/// the binding disposes the endpoint (`MIDIEndpointDispose`) on drop, and a lookup by
/// its id ([`find_source`](crate::find_source)) then fails with `kMIDIObjectNotFound`
/// (-10842) on macOS 26.6.
///
/// `Send` and `Sync` without an `unsafe impl`: the endpoint is an opaque `u32`
/// handle into CoreMIDI, whose objects are internally synchronised.
#[derive(Debug)]
#[must_use = "dropping it removes the virtual source"]
pub struct VirtualSource {
    source: Endpoint<Source>,
    protocol: MIDIProtocolID,
}

impl VirtualSource {
    /// Creates a virtual source named `name` carrying `protocol` on `client`,
    /// visible to other apps as a UMP-capable MIDI source.
    ///
    /// # Errors
    ///
    /// [`Error::Os`] when CoreMIDI refuses the endpoint.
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

    /// The endpoint `MIDISourceCreateWithProtocol` made, as the [`Endpoint`] a
    /// listing or a find gives: its [`id`](Endpoint::id) is the key of
    /// [`find_source`](crate::find_source). It stays valid until this source is
    /// dropped; afterwards a read of it returns `None` and a find of its id fails.
    #[must_use]
    pub fn endpoint(&self) -> Endpoint<Source> {
        self.source
    }

    /// Publishes one UMP message to the endpoint's subscribers, stamped `at`.
    ///
    /// A virtual source puts the time on what it publishes: a timestamp of 0 is
    /// not "now" for `MIDIReceivedEventList`, and subscribers read it as the time
    /// 0 (`MIDIServices.h`: "the driver or virtual source is responsible for
    /// putting proper timestamps in the packets"). For "now" pass
    /// [`HostTime::now`].
    ///
    /// The message's words are its type's length (`Ump::words`: a JR Timestamp
    /// is 1 word, a note 1 to 2, SysEx8 4). CoreMIDI copies them, so no lifetime
    /// escapes this call.
    ///
    /// # Errors
    ///
    /// [`Error::Os`] when `MIDIReceivedEventList` returns a non-zero status. A
    /// message is at most 4 words, so it always fits an event list.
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
