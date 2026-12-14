//! An output port, and the event lists it sends.

#[cfg(target_os = "macos")]
mod coremidi {
    use crate::client::SharedClient;
    use crate::clock::Timebase;
    use crate::error::{Error, Operation, OsStatus};
    use crate::ports::{Destination, Endpoint};
    use crate::virtual_endpoint::protocol_id;
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use coremidi_sys::{
        ByteCount, MIDIEventList, MIDIEventListAdd, MIDIEventListInit, MIDIOutputPortCreate,
        MIDIPortDispose, MIDIPortRef, MIDIProtocolID, MIDISendEventList, MIDITimeStamp,
    };
    use std::fmt;
    use std::marker::PhantomData;
    use std::time::Duration;
    use tutti_ump::Ump;
    use tutti_ump::stream::Protocol;

    /// A CoreMIDI output port. Owns its port, which is disposed on drop.
    ///
    /// `Send` and `Sync` without an `unsafe impl`: the port is an opaque `u32`
    /// reference into CoreMIDI, whose objects are internally synchronised.
    pub struct OutputPort {
        port: MIDIPortRef,
    }

    impl fmt::Debug for OutputPort {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("OutputPort")
                .field("port", &self.port)
                .finish()
        }
    }

    impl OutputPort {
        /// Creates a port named `name` on `client`.
        ///
        /// # Errors
        ///
        /// [`Error::Call`] when CoreMIDI refuses the port.
        pub fn new(client: SharedClient, name: &str) -> Result<Self, Error> {
            let name = CFString::new(name);
            let mut port: MIDIPortRef = 0;
            // SAFETY: `client` is a live client, `name` outlives the call and `port` is
            // a valid out-pointer.
            let status = unsafe {
                MIDIOutputPortCreate(client.get(), name.as_concrete_TypeRef(), &mut port)
            };
            OsStatus::check(status)
                .map_err(|status| Error::call(Operation::CreateOutputPort, status))?;
            Ok(Self { port })
        }

        /// Sends `packets` to `destination` as one event list in `protocol`: each is a
        /// UMP message and the time CoreMIDI holds it until, as a duration since the
        /// host clock's origin (the clock [`host_ticks`](crate::host_ticks) reads), or
        /// `None` to deliver it now. CoreMIDI copies the words before the call returns.
        ///
        /// The list is built in a buffer this call allocates, so it is for a control
        /// thread.
        ///
        /// # Errors
        ///
        /// [`Error::EventListFull`]
        /// when a packet does not fit the list (a message is at most 4 words, so the
        /// buffer sized for `packets` holds them all), and [`Error::Call`] when
        /// CoreMIDI refuses the send (the destination went away).
        ///
        /// Only a destination receives; a source is another type:
        ///
        /// ```compile_fail,E0308
        /// use tutti_core_midi::{Endpoint, OutputPort, Source};
        /// use tutti_ump::stream::Protocol;
        ///
        /// fn send_to_a_source(port: &OutputPort, source: &Endpoint<Source>) {
        ///     let _ = port.send(source, Protocol::Midi2, &[]);
        /// }
        /// ```
        pub fn send(
            &self,
            destination: &Endpoint<Destination>,
            protocol: Protocol,
            packets: &[(Option<Duration>, Ump)],
        ) -> Result<(), Error> {
            let protocol = protocol_id(protocol);
            let base = Timebase::get();
            let words: usize = packets.iter().map(|(_, ump)| ump.words().len()).sum();
            let mut buffer = vec![0u32; capacity(packets.len(), words)];
            let list = EventList::new(
                &mut buffer,
                protocol,
                packets.iter().map(|(time, ump)| {
                    // The stamp 0 is "now".
                    (time.map_or(0, |time| base.ticks(time)), ump.words())
                }),
            )?;
            // SAFETY: `self.port` is the live port `new` created, `destination.reference()`
            // an endpoint reference (a removed endpoint returns an error status), and
            // `list` points to an initialised event list that outlives the call.
            let status =
                unsafe { MIDISendEventList(self.port, destination.reference(), list.as_ptr()) };
            OsStatus::check(status).map_err(|status| Error::call(Operation::SendEventList, status))
        }
    }

    impl Drop for OutputPort {
        fn drop(&mut self) {
            // SAFETY: the port is ours, created in `new` and disposed once.
            unsafe {
                MIDIPortDispose(self.port);
            }
        }
    }

    /// Words of a list's header: its protocol and packet count.
    const HEADER_WORDS: usize = 2;
    /// Words of a packet's header: its 64-bit time stamp and its word count.
    const PACKET_HEADER_WORDS: usize = 3;
    /// Words `MIDIEventListInit` writes: the header and the first packet's header.
    const INIT_WORDS: usize = HEADER_WORDS + PACKET_HEADER_WORDS;
    /// Words kept past what the packets need, so a packet's end alignment never decides
    /// whether it fits.
    const SLACK_WORDS: usize = 3;

    /// The words of buffer a list of `packets` packets holding `words` words in all
    /// needs.
    pub(crate) const fn capacity(packets: usize, words: usize) -> usize {
        HEADER_WORDS + packets * PACKET_HEADER_WORDS + words + SLACK_WORDS
    }

    /// An event list built in a buffer, valid while the buffer is borrowed.
    #[derive(Debug)]
    pub(crate) struct EventList<'a> {
        list: *const MIDIEventList,
        buffer: PhantomData<&'a mut [u32]>,
    }

    impl<'a> EventList<'a> {
        /// Zeroes `buffer` and fills it with a list in `protocol` holding each of `packets` (its time
        /// stamp in host ticks, 0 for now, and its UMP words), in order.
        ///
        /// # Errors
        ///
        /// [`Error::EventListFull`] when a packet does not fit the buffer, which is
        /// [`capacity`] words for what it holds.
        pub(crate) fn new<'w>(
            buffer: &'a mut [u32],
            protocol: MIDIProtocolID,
            packets: impl IntoIterator<Item = (MIDITimeStamp, &'w [u32])>,
        ) -> Result<Self, Error> {
            if buffer.len() < INIT_WORDS {
                return Err(Error::EventListFull);
            }
            buffer.fill(0);
            let list = buffer.as_mut_ptr().cast::<MIDIEventList>();
            let size = size_of_val(buffer) as ByteCount;
            // SAFETY: `list` addresses `buffer`, which is four-byte aligned (a `MIDIEventList`
            // is packed to four) and holds at least what `Init` writes (checked above), and
            // is zeroed memory of plain integers.
            let mut packet = unsafe { MIDIEventListInit(list, protocol) };
            for (stamp, words) in packets {
                // SAFETY: `list` was initialised by `Init` over `size` bytes, the real size
                // of `buffer`, so `Add` writes inside it; `packet` is `Init`'s or the last
                // `Add`'s return, and `words` outlives the call.
                packet = unsafe {
                    MIDIEventListAdd(
                        list,
                        size,
                        packet,
                        stamp,
                        words.len() as ByteCount,
                        words.as_ptr(),
                    )
                };
                if packet.is_null() {
                    return Err(Error::EventListFull);
                }
            }
            Ok(Self {
                list,
                buffer: PhantomData,
            })
        }

        /// The list, for a call that reads it before it returns.
        pub(crate) fn as_ptr(&self) -> *const MIDIEventList {
            self.list
        }
    }

    #[cfg(test)]
    mod event_list_tests {
        use super::*;
        use crate::virtual_endpoint::protocol_id;
        use tutti_ump::stream::Protocol;

        fn midi2() -> MIDIProtocolID {
            protocol_id(Protocol::Midi2)
        }

        /// A packet that does not fit the buffer is `EventListFull`, whatever `Add`
        /// does with the words it cannot hold: the first packet of 4 words needs 3 more
        /// words than the header leaves in a 5-word buffer, and a list whose second
        /// packet overflows fails the same way.
        #[test]
        fn a_packet_past_the_buffer_is_refused() {
            let words = [0x5001_0000, 1, 2, 3];
            let mut small = [0u32; INIT_WORDS];
            assert_eq!(
                EventList::new(&mut small, midi2(), [(0, &words[..])]).map(|_| ()),
                Err(Error::EventListFull)
            );
            let mut one = vec![0u32; capacity(1, 4) - SLACK_WORDS];
            assert_eq!(
                EventList::new(&mut one, midi2(), [(0, &words[..]), (0, &words[..])]).map(|_| ()),
                Err(Error::EventListFull)
            );
            let mut tiny = [0u32; 1];
            assert_eq!(
                EventList::new(&mut tiny, midi2(), []).map(|_| ()),
                Err(Error::EventListFull)
            );
        }

        /// A buffer of `capacity` words holds every packet it was sized for.
        #[test]
        fn a_buffer_of_its_capacity_holds_its_packets() {
            let words = [0x5001_0000, 1, 2, 3];
            let packets = [(0, &words[..]), (7, &words[..]), (9, &words[..1])];
            let mut buffer = vec![0u32; capacity(3, 9)];
            assert!(EventList::new(&mut buffer, midi2(), packets).is_ok());
        }
    }
}

#[cfg(target_os = "macos")]
pub use coremidi::*;
