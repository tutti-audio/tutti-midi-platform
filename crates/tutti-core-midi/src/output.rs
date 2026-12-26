//! An output port, and the event lists it sends.

/// Words of a list's header: its protocol and packet count.
const HEADER_WORDS: usize = 2;
/// Words of a packet's header: its 64-bit time timestamp and its word count.
const PACKET_HEADER_WORDS: usize = 3;
/// The most bytes of an event list CoreMIDI takes (`MIDIEventListAdd` in `MIDIServices.h`).
const EVENT_LIST_MAX_BYTES: usize = 65_536;
/// The most 32-bit words of one event list, headers included: 65 536 bytes (`MIDIEventListAdd`).
///
/// See [`event_list_words`].
pub const EVENT_LIST_MAX_WORDS: usize = EVENT_LIST_MAX_BYTES / size_of::<u32>();
/// Words kept past what the packets need, so a packet's end alignment never decides
/// whether it fits.
const SLACK_WORDS: usize = 3;

/// Returns how many words an event list of `packets` messages with `words` UMP words in all takes.
///
/// Use it to cut a long batch before sending: when the result is at most
/// [`EVENT_LIST_MAX_WORDS`], `Output::send`, `send_at` and `send_messages` take that many
/// messages as one list. `words` is the sum of the lengths of `Ump::words`.
///
/// The count includes the list's header, each packet's header and a few spare words.
///
/// # Examples
///
/// ```
/// use tutti_core_midi::{EVENT_LIST_MAX_WORDS, event_list_words};
///
/// // 100 MIDI 2.0 notes of two words each fit one list.
/// assert!(event_list_words(100, 200) <= EVENT_LIST_MAX_WORDS);
/// assert!(event_list_words(10_000, 20_000) > EVENT_LIST_MAX_WORDS);
/// ```
#[must_use]
pub const fn event_list_words(packets: usize, words: usize) -> usize {
    packets
        .saturating_mul(PACKET_HEADER_WORDS)
        .saturating_add(words)
        .saturating_add(HEADER_WORDS + SLACK_WORDS)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A list's two header words, three per packet and the three of slack; counts past
    /// `usize` saturate, so they never read as fitting.
    #[test]
    fn a_list_takes_its_headers_its_words_and_the_slack() {
        assert_eq!(EVENT_LIST_MAX_WORDS, 16_384);
        assert_eq!(event_list_words(0, 0), 5);
        assert_eq!(event_list_words(1, 4), 12);
        assert_eq!(event_list_words(3275, 6554), EVENT_LIST_MAX_WORDS);
        assert_eq!(event_list_words(usize::MAX, 1), usize::MAX);
        assert_eq!(event_list_words(1, usize::MAX), usize::MAX);
    }
}

#[cfg(target_os = "macos")]
mod coremidi {
    use super::*;
    use crate::client::Client;
    use crate::clock::HostTime;
    use crate::endpoint_info::protocol_id;
    use crate::error::{Error, Operation};
    use crate::input::Message;
    use crate::ports::{Destination, Endpoint};
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use coremidi_sys::{
        ByteCount, MIDIEventList, MIDIEventListAdd, MIDIEventListInit, MIDIFlushOutput,
        MIDIOutputPortCreate, MIDIPortDispose, MIDIPortRef, MIDIProtocolID, MIDISendEventList,
        MIDITimeStamp,
    };
    use std::fmt;
    use std::marker::PhantomData;
    use tutti_ump::Ump;
    use tutti_ump::stream::Protocol;

    /// A Core MIDI output port, which sends to any destination.
    ///
    /// Make one with [`new`](Self::new) and send with [`send`](Self::send). Dropping it disposes the
    /// port.
    ///
    /// A send takes `&mut self`: Core MIDI treats a port as one MIDI stream to each destination
    /// (`MIDIOutputPortCreate`), and the port builds each list in a buffer of its own. For a
    /// second stream, make a second `Output`.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// use tutti_core_midi::{Client, Output, destinations};
    /// use tutti_ump::Ump;
    /// use tutti_ump::stream::Protocol;
    ///
    /// let client = Client::new("example", |_| {})?;
    /// let mut output = Output::new(client, "out")?;
    /// let note_on = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
    /// for destination in destinations() {
    ///     output.send(&destination, Protocol::Midi2, &[note_on])?;
    /// }
    /// # Ok::<(), tutti_core_midi::Error>(())
    /// ```
    #[must_use = "dropping it disposes the port"]
    pub struct Output {
        port: MIDIPortRef,
        // Zeroed and filled by each send, up to what its packets need.
        buffer: Box<[u32]>,
    }

    impl fmt::Debug for Output {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("Output").field("port", &self.port).finish()
        }
    }

    impl Output {
        /// Creates an output port named `name` on `client`.
        ///
        /// See [`Output`] for an example.
        ///
        /// # Errors
        ///
        /// Returns [`Error::Os`] when `MIDIOutputPortCreate` fails.
        pub fn new(client: Client, name: &str) -> Result<Self, Error> {
            let name = CFString::new(name);
            let mut port: MIDIPortRef = 0;
            // SAFETY: `client` is a live client, `name` outlives the call and `port` is
            // a valid out-pointer.
            let status = unsafe {
                MIDIOutputPortCreate(client.reference(), name.as_concrete_TypeRef(), &mut port)
            };
            Error::check(Operation::MIDIOutputPortCreate, status)?;
            Ok(Self {
                port,
                buffer: vec![0; EVENT_LIST_MAX_WORDS].into_boxed_slice(),
            })
        }

        /// Sends `umps` to `destination` now, as one event list in `protocol`.
        ///
        /// Core MIDI copies the words before the call returns. "Now" is a timestamp of 0
        /// (`MIDISendEventList`), and a virtual destination reads the stamp as sent, so a message sent
        /// there arrives stamped 0.
        ///
        /// The list is built in the port's own buffer: the call allocates nothing and takes no lock.
        ///
        /// See [`Output`] for an example.
        ///
        /// # Errors
        ///
        /// Returns [`Error::EventListFull`] when the messages and Core MIDI's headers do not fit in
        /// 65 536 bytes. It never does when [`event_list_words`] of them is at most
        /// [`EVENT_LIST_MAX_WORDS`]. A longer batch is refused rather than split, so split it yourself:
        /// a long System Exclusive message goes in several lists (`MIDIEventListAdd` in
        /// `MIDIServices.h`).
        ///
        /// Returns [`Error::Os`] when Core MIDI refuses the send, as when the destination has gone.
        ///
        /// Only a destination receives. A source is another type:
        ///
        /// ```compile_fail,E0308
        /// use tutti_core_midi::{Endpoint, Output, Source};
        /// use tutti_ump::stream::Protocol;
        ///
        /// fn send_to_a_source(port: &mut Output, source: &Endpoint<Source>) {
        ///     let _ = port.send(source, Protocol::Midi2, &[]);
        /// }
        /// ```
        pub fn send(
            &mut self,
            destination: &Endpoint<Destination>,
            protocol: Protocol,
            umps: &[Ump],
        ) -> Result<(), Error> {
            self.send_list(
                destination,
                protocol,
                umps.iter().map(|ump| (HostTime::new(0), ump)),
                umps.len(),
            )
        }

        /// Sends `umps` to `destination` as one event list, which Core MIDI delivers at the host time
        /// `at`.
        ///
        /// It is otherwise as [`send`](Self::send).
        ///
        /// # Errors
        ///
        /// As [`send`](Self::send).
        ///
        /// # Examples
        ///
        /// A note that starts half a second from now:
        ///
        /// ```no_run
        /// use std::time::Duration;
        /// use tutti_core_midi::{Destination, Endpoint, HostTime, Output, Timebase};
        /// use tutti_ump::Ump;
        /// use tutti_ump::stream::Protocol;
        ///
        /// fn later(
        ///     output: &mut Output,
        ///     synth: &Endpoint<Destination>,
        /// ) -> Result<(), tutti_core_midi::Error> {
        ///     let delay = Timebase::current()?.to_host_time(Duration::from_millis(500));
        ///     let at = HostTime::new(HostTime::now().get() + delay.get());
        ///     let note_on = Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]);
        ///     output.send_at(synth, Protocol::Midi2, at, &[note_on])
        /// }
        /// ```
        pub fn send_at(
            &mut self,
            destination: &Endpoint<Destination>,
            protocol: Protocol,
            at: HostTime,
            umps: &[Ump],
        ) -> Result<(), Error> {
            self.send_list(
                destination,
                protocol,
                umps.iter().map(|ump| (at, ump)),
                umps.len(),
            )
        }

        /// Sends `messages` to `destination` as one event list, each at its own timestamp.
        ///
        /// The timestamps must be in ascending order (`MIDIServices.h`, `MIDIEventList`). What Core MIDI
        /// does otherwise is not documented, and the call neither reorders nor checks. It is otherwise as
        /// [`send`](Self::send).
        ///
        /// # Errors
        ///
        /// As [`send`](Self::send).
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_core_midi::{Destination, Endpoint, HostTime, Message, Output};
        /// use tutti_ump::Ump;
        /// use tutti_ump::stream::Protocol;
        ///
        /// fn two_notes(
        ///     output: &mut Output,
        ///     synth: &Endpoint<Destination>,
        ///     first: HostTime,
        ///     second: HostTime,
        /// ) -> Result<(), tutti_core_midi::Error> {
        ///     let on = |key: u32| Ump::masked([0x4090_0000 | key << 8, 0x8000_0000, 0, 0]);
        ///     let messages = [
        ///         Message { timestamp: first, ump: on(60) },
        ///         Message { timestamp: second, ump: on(64) },
        ///     ];
        ///     output.send_messages(synth, Protocol::Midi2, &messages)
        /// }
        /// ```
        pub fn send_messages(
            &mut self,
            destination: &Endpoint<Destination>,
            protocol: Protocol,
            messages: &[Message],
        ) -> Result<(), Error> {
            self.send_list(
                destination,
                protocol,
                messages.iter().map(|m| (m.timestamp, &m.ump)),
                messages.len(),
            )
        }

        /// The one send: `count` messages, each with its time.
        fn send_list<'a>(
            &mut self,
            destination: &Endpoint<Destination>,
            protocol: Protocol,
            messages: impl Iterator<Item = (HostTime, &'a Ump)> + Clone,
            count: usize,
        ) -> Result<(), Error> {
            let protocol = protocol_id(protocol);
            let words: usize = messages.clone().map(|(_, ump)| ump.words().len()).sum();
            let used = event_list_words(count, words).min(self.buffer.len());
            let list = EventList::new(
                &mut self.buffer[..used],
                protocol,
                messages.map(|(time, ump)| (time.get(), ump.words())),
            )?;
            // SAFETY: `self.port` is the live port `new` created, `destination.reference()`
            // an endpoint reference (a removed endpoint returns an error status), and
            // `list` points to an initialised event list that outlives the call.
            let status =
                unsafe { MIDISendEventList(self.port, destination.reference(), list.as_ptr()) };
            Error::check(Operation::MIDISendEventList, status)
        }
    }

    impl Endpoint<Destination> {
        /// Cancels what is still scheduled for this destination (`MIDIFlushOutput`), whichever [`Output`]
        /// sent it.
        ///
        /// A message whose time has come is not affected. [`flush_all_output`] does the same for every
        /// destination.
        ///
        /// # Platform-specific behavior
        ///
        /// On macOS 26 a message sent for 300 ms ahead to a virtual destination of
        /// the same process still arrived after this call. Whether Core MIDI keeps such a message to
        /// schedule is its own choice, and the header does not say.
        ///
        /// # Errors
        ///
        /// Returns [`Error::Os`] when `MIDIFlushOutput` returns a non-zero status.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_core_midi::{Destination, Endpoint};
        ///
        /// fn stop(synth: &Endpoint<Destination>) -> Result<(), tutti_core_midi::Error> {
        ///     synth.flush_output()
        /// }
        /// ```
        pub fn flush_output(&self) -> Result<(), Error> {
            // SAFETY: a plain call on an endpoint reference; a removed endpoint returns
            // an error status.
            let status = unsafe { MIDIFlushOutput(self.reference()) };
            Error::check(Operation::MIDIFlushOutput, status)
        }
    }

    /// Cancels what is still scheduled for any destination (`MIDIFlushOutput` with NULL).
    ///
    /// See [`Endpoint::flush_output`] for one destination.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Os`] when `MIDIFlushOutput` returns a non-zero status.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// tutti_core_midi::flush_all_output()?;
    /// # Ok::<(), tutti_core_midi::Error>(())
    /// ```
    pub fn flush_all_output() -> Result<(), Error> {
        // SAFETY: a plain call; `MIDIServices.h` gives the null reference the meaning of every
        // destination.
        let status = unsafe { MIDIFlushOutput(0) };
        Error::check(Operation::MIDIFlushOutput, status)
    }

    impl Drop for Output {
        fn drop(&mut self) {
            // SAFETY: the port is ours, created in `new` and disposed once.
            unsafe {
                MIDIPortDispose(self.port);
            }
        }
    }

    /// Words `MIDIEventListInit` writes: the header and the first packet's header.
    const INIT_WORDS: usize = HEADER_WORDS + PACKET_HEADER_WORDS;

    /// An event list built in a buffer, valid while the buffer is borrowed.
    #[derive(Debug)]
    pub(crate) struct EventList<'a> {
        list: *const MIDIEventList,
        buffer: PhantomData<&'a mut [u32]>,
    }

    impl<'a> EventList<'a> {
        /// Zeroes `buffer` and fills it with a list in `protocol` holding each of `packets` (its
        /// timestamp in host ticks, and its UMP words), in order. A buffer past
        /// [`EVENT_LIST_MAX_BYTES`] is used up to that size.
        ///
        /// # Errors
        ///
        /// [`Error::EventListFull`] when a packet does not fit the buffer, which is
        /// [`event_list_words`] for what it holds, or the 65 536 bytes of a list.
        pub(crate) fn new<'w>(
            buffer: &'a mut [u32],
            protocol: MIDIProtocolID,
            packets: impl IntoIterator<Item = (MIDITimeStamp, &'w [u32])>,
        ) -> Result<Self, Error> {
            let room = buffer.len().min(EVENT_LIST_MAX_WORDS);
            let buffer = &mut buffer[..room];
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
            for (timestamp, words) in packets {
                // SAFETY: `list` was initialised by `Init` over `size` bytes, the real size
                // of `buffer`, so `Add` writes inside it; `packet` is `Init`'s or the last
                // `Add`'s return, and `words` outlives the call.
                packet = unsafe {
                    MIDIEventListAdd(
                        list,
                        size,
                        packet,
                        timestamp,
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
        use crate::endpoint_info::protocol_id;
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
            let mut one = vec![0u32; event_list_words(1, 4) - SLACK_WORDS];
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

        /// A list is at most 65 536 bytes (`MIDIEventListAdd`): 4 000 two-word packets
        /// (each is its three header words and its words) fill 80 000 bytes, so the
        /// list is refused whatever the buffer holds, and a list that fits is not.
        #[test]
        fn a_list_past_65536_bytes_is_refused() {
            let words = [0x4090_3C00, 0x8000_0000];
            // Distinct times, since `MIDIEventListAdd` joins packets of one time.
            let at = |count: u64| (1..=count).map(|time| (time, &words[..]));
            let packets: Vec<_> = at(4_000).collect();
            let mut big = vec![0u32; event_list_words(packets.len(), packets.len() * 2)];
            assert!(big.len() * 4 > EVENT_LIST_MAX_BYTES);
            assert_eq!(
                EventList::new(&mut big, midi2(), packets).map(|_| ()),
                Err(Error::EventListFull)
            );
            // 3 000 packets are 3 000 * 5 words = 60 000 bytes plus the header.
            let fits: Vec<_> = at(3_000).collect();
            let mut buffer = vec![0u32; event_list_words(fits.len(), fits.len() * 2)];
            assert!(EventList::new(&mut buffer, midi2(), fits).is_ok());
        }

        /// What `event_list_words` says fits, `EventList::new` takes from the port's buffer of
        /// `EVENT_LIST_MAX_WORDS`: 3 275 packets of 6 554 words are exactly that many, at
        /// one time (as `send` stamps them) and at distinct times.
        #[test]
        fn a_list_of_exactly_the_most_words_is_built() {
            const WORDS: [u32; 4] = [0x5001_0000, 1, 2, 3];
            // 3 273 two-word and 2 four-word packets.
            let packets = |time: fn(u64) -> u64| {
                (0..3275u64).map(move |at| (time(at), &WORDS[..if at < 2 { 4 } else { 2 }]))
            };
            assert_eq!(event_list_words(3275, 6554), EVENT_LIST_MAX_WORDS);
            assert_eq!(packets(|_| 0).map(|(_, w)| w.len()).sum::<usize>(), 6554);
            let mut buffer = vec![0u32; EVENT_LIST_MAX_WORDS];
            for time in [(|_| 0) as fn(u64) -> u64, |at| at + 1] {
                assert!(EventList::new(&mut buffer, midi2(), packets(time)).is_ok());
            }
        }

        /// A buffer of `event_list_words` words holds every packet it was sized for.
        #[test]
        fn a_buffer_of_its_words_holds_its_packets() {
            let words = [0x5001_0000, 1, 2, 3];
            let packets = [(0, &words[..]), (7, &words[..]), (9, &words[..1])];
            let mut buffer = vec![0u32; event_list_words(3, 9)];
            assert!(EventList::new(&mut buffer, midi2(), packets).is_ok());
        }
    }
}

#[cfg(target_os = "macos")]
pub use coremidi::*;
