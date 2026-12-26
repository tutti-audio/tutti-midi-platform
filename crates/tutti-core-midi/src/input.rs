//! A native-UMP input port, and the receive side it shares with a virtual destination.

#[cfg(target_os = "macos")]
mod coremidi {
    use crate::client::Client;
    use crate::clock::HostTime;
    use crate::endpoint_info::protocol_id;
    use crate::error::{Error, Operation};
    use crate::ports::{Endpoint, Source};
    use block2::RcBlock;
    use core_foundation::base::TCFType;
    use core_foundation::string::CFString;
    use coremidi_sys::{
        MIDIEndpointRef, MIDIEventList, MIDIEventPacket, MIDIEventPacketNext,
        MIDIInputPortCreateWithProtocol, MIDIPortConnectSource, MIDIPortDisconnectSource,
        MIDIPortDispose, MIDIPortRef, MIDIReceiveBlock, MIDITimeStamp,
    };
    use std::ffi::c_void;
    use std::sync::Arc;
    use std::{fmt, ptr};
    use tutti_rt_lock::Mutex;
    use tutti_rt_metrics::{SharedCounterWriter, shared_counter};
    use tutti_rt_panic::Fuse;
    use tutti_ump::stream::Protocol;
    use tutti_ump::{Ump, packets as split_stream};
    use tutti_units::Losses;

    /// One UMP message that a port or endpoint received, with the time of its packet.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct Message {
        /// The packet's own timestamp (`MIDIEventPacket.timeStamp`), as the sender stamped it.
        ///
        /// A stamp of 0 is the time 0, not "now" (`MIDIReceivedEventList`). A message that
        /// [`Output::send`](crate::Output::send) sent arrives stamped 0.
        pub timestamp: HostTime,
        /// The message.
        pub ump: Ump,
    }

    /// A Core MIDI input port connected to one source.
    ///
    /// It calls your closure for each UMP message the source sends, on Core MIDI's delivery thread,
    /// in the protocol it was made with. Use it to read a device. To be a device that others send to,
    /// use [`VirtualDestination`](crate::VirtualDestination).
    ///
    /// Dropping it disconnects the source (`MIDIPortDisconnectSource`), disposes the port and waits
    /// for a callback in progress. So do not drop it inside the callback.
    ///
    /// See [`connect`](Self::connect) for an example.
    ///
    /// # A panic in the callback
    ///
    /// A panic out of the callback is contained and ends the delivery: the callback is not called
    /// again. [`has_panicked`](Self::has_panicked) reports it and [`losses`](Self::losses) counts what
    /// was not delivered.
    ///
    /// # Memory
    ///
    /// The port's block is never freed, so that a call Core MIDI still has in flight after the drop
    /// finds no callback. Each port keeps a few dozen bytes for the life of the process.
    ///
    /// # Threads
    ///
    /// It is `Send` and not `Sync`: it owns the block Core MIDI calls.
    ///
    /// ```compile_fail,E0277
    /// fn sync<T: Sync>() {}
    /// sync::<tutti_core_midi::Input>();
    /// ```
    #[must_use = "dropping it disconnects and disposes the port"]
    pub struct Input {
        port: MIDIPortRef,
        // The source `port` is connected to, which `Drop` disconnects first.
        source: MIDIEndpointRef,
        // Dropped after `port` is disposed (see `Drop`).
        receiver: Receiver,
    }

    impl fmt::Debug for Input {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.debug_struct("Input")
                .field("port", &self.port)
                .finish_non_exhaustive()
        }
    }

    impl Input {
        /// Creates an input port named `name` that receives `protocol`, and connects it to `source`.
        ///
        /// `on_ump` gets each [`Message`] in order. Core MIDI delivers messages in lists: before a list's
        /// messages, `new_list` makes a state that each of them is handed. Use it for what one list
        /// shares, such as a single reading of a clock, or pass `|| ()`.
        ///
        /// A packet that ends inside a message loses that tail, which [`losses`](Self::losses) counts.
        ///
        /// # Errors
        ///
        /// Returns [`Error::Os`] when Core MIDI refuses the port or the connection, as when the source has
        /// gone.
        ///
        /// # Examples
        ///
        /// Numbering each message within its list:
        ///
        /// ```no_run
        /// use tutti_core_midi::{Client, Endpoint, Input, Source};
        /// use tutti_ump::stream::Protocol;
        ///
        /// fn read(client: Client, source: &Endpoint<Source>) -> Result<Input, tutti_core_midi::Error> {
        ///     Input::connect(
        ///         client,
        ///         "in",
        ///         Protocol::Midi2,
        ///         source,
        ///         // A fresh count for each list.
        ///         || 0,
        ///         |count, message| {
        ///             *count += 1;
        ///             println!("{count}: {:?}", message.ump);
        ///         },
        ///     )
        /// }
        /// ```
        ///
        /// Only a source connects. A destination is another type:
        ///
        /// ```compile_fail,E0308
        /// use tutti_core_midi::{Destination, Endpoint, Input, Client};
        /// use tutti_ump::stream::Protocol;
        ///
        /// fn connect_to_a_destination(client: Client, destination: &Endpoint<Destination>) {
        ///     let _ = Input::connect(
        ///         client,
        ///         "in",
        ///         Protocol::Midi2,
        ///         destination,
        ///         || (),
        ///         |(), _| {},
        ///     );
        /// }
        /// ```
        pub fn connect<S, N, F>(
            client: Client,
            name: &str,
            protocol: Protocol,
            source: &Endpoint<Source>,
            mut new_list: N,
            mut on_ump: F,
        ) -> Result<Self, Error>
        where
            S: Send + 'static,
            N: FnMut() -> S + Send + 'static,
            F: FnMut(&mut S, Message) + Send + 'static,
        {
            let protocol = protocol_id(protocol);
            let mut list: Option<S> = None;
            let mut receiver = Receiver::new(move |event| match event {
                Event::List => list = Some(new_list()),
                Event::Ump(timestamp, ump) => {
                    if let Some(list) = list.as_mut() {
                        on_ump(list, Message { timestamp, ump });
                    }
                }
            });
            let name = CFString::new(name);
            let mut port: MIDIPortRef = 0;
            // SAFETY: `client` is a live client, `name` outlives the call, `port` is a
            // valid out-pointer, and the block is a valid Objective-C block CoreMIDI
            // copies (and so retains) before the call returns; the block never reads
            // its reference-constant argument.
            let status = unsafe {
                MIDIInputPortCreateWithProtocol(
                    client.reference(),
                    name.as_concrete_TypeRef(),
                    protocol,
                    &mut port,
                    receiver.block(),
                )
            };
            Error::check(Operation::MIDIInputPortCreateWithProtocol, status)?;
            // CoreMIDI holds a copy of the block from here.
            receiver.mark_handed_over();
            // From here a failure drops the port, which disposes it.
            let port = Self {
                port,
                source: source.reference(),
                receiver,
            };
            // SAFETY: `port.port` is the live port created above and `source.reference()`
            // an endpoint reference; a reference to a removed endpoint returns an
            // error status. The reference constant is null: the block never reads it.
            let status =
                unsafe { MIDIPortConnectSource(port.port, source.reference(), ptr::null_mut()) };
            Error::check(Operation::MIDIPortConnectSource, status)?;
            Ok(port)
        }

        /// Returns how much this port has lost.
        ///
        /// Each packet that ended inside a message counts one [`lost`](Losses::lost). After a panic in the
        /// callback, so does the message it panicked on and each one after it.
        ///
        /// # Examples
        ///
        /// ```no_run
        /// use tutti_core_midi::Input;
        ///
        /// fn check(input: &Input) {
        ///     if input.has_panicked() || input.losses().total() > 0 {
        ///         println!("lost: {:?}", input.losses());
        ///     }
        /// }
        /// ```
        #[must_use]
        pub fn losses(&self) -> Losses {
            self.receiver.counts().losses()
        }

        /// Returns `true` if the callback panicked. The panic was contained, and the callback is not
        /// called again. See [`losses`](Self::losses) for an example.
        #[must_use]
        pub fn has_panicked(&self) -> bool {
            self.receiver.counts().has_panicked()
        }
    }

    impl Drop for Input {
        fn drop(&mut self) {
            // `MIDIPortDispose` does not say it disconnects the port's sources
            // (`MIDIServices.h`), so the connection is closed first; a failure (the
            // source went away, or the connect never succeeded) leaves nothing to close.
            //
            // SAFETY: the port is ours, created in `connect`, and `source` is the
            // reference it was connected to (a removed endpoint returns an error
            // status).
            unsafe {
                MIDIPortDisconnectSource(self.port, self.source);
            }
            // SAFETY: the port is ours, created in `connect` and disposed once. The
            // receiver, dropped after this, then empties the callback.
            unsafe {
                MIDIPortDispose(self.port);
            }
        }
    }

    /// The receive block CoreMIDI calls with each event list: the list, and the
    /// connection's reference constant, which this block never reads. The list is
    /// typed `*const c_void` here, since a block's arguments must have an
    /// Objective-C encoding and `coremidi-sys` declares none for `MIDIEventList`;
    /// a pointer is a pointer at the ABI, and the block casts it back.
    type ReceiveBlock = RcBlock<dyn Fn(*const c_void, *mut c_void)>;

    /// What a receiver's callback is told: a list has arrived, then each UMP message of
    /// it with its packet's time.
    pub(crate) enum Event {
        /// A delivered event list starts, before any of its messages.
        List,
        /// One message of the current list.
        Ump(HostTime, Ump),
    }

    type OnEvent = Box<dyn FnMut(Event) + Send>;
    #[cfg(test)]
    type OnUmp = Box<dyn FnMut(HostTime, Ump) + Send>;

    /// What the receive block and its [`Receiver`] share: the callback, which the
    /// receiver takes on drop, the losses (packets that ended in a truncated
    /// message), and the fuse the block's body runs in.
    struct Callback {
        on_event: Mutex<Option<OnEvent>>,
        losses: SharedCounterWriter<Losses>,
        // The callback's captured state may be half-updated after a panic, so the
        // first panic ends the delivery: later lists are not handed to it.
        fuse: Fuse,
    }

    /// A receive block and the callback behind it: what an endpoint or port that
    /// receives UMP holds. CoreMIDI calls the block on its delivery thread with each
    /// event list; the callback gets one `Event::List` per list, then one call per UMP
    /// message, in order, with its
    /// packet's [`HostTime`], as the sender stamped it: a stamp of 0 is a time of 0, not
    /// "now" (`MIDIReceivedEventList`), and a list [`Output::send`](crate::Output::send)
    /// sent with no time arrives stamped 0. A packet that ends inside a message drops that
    /// tail and counts it.
    ///
    /// A panic out of the callback is contained by a [`Fuse`]: the message it panicked
    /// on is lost, and so is every later one, which counts one [`lost`](Losses::lost)
    /// each ([`has_panicked`](Self::has_panicked)).
    ///
    /// Dropping it takes the callback out of the state it shares with the block under
    /// the callback's lock: it waits for a call in progress, and afterwards the callback
    /// is neither running nor callable, and is dropped on the dropping thread. An owner
    /// disposes its endpoint or port first (its own `Drop` runs before this field's), and
    /// `MIDIServices.h` does not say whether a call already running on CoreMIDI's thread
    /// has returned when the dispose does, nor whether one can start after it; CoreMIDI's
    /// own copy of the block may outlive the drop and only finds the state empty.
    /// Dropping it from inside its own callback deadlocks, since the callback holds that
    /// lock.
    pub(crate) struct Receiver {
        counts: Counts,
        // Our reference to the block; CoreMIDI holds its own copy once the call that
        // creates the endpoint or port has succeeded.
        block: ReceiveBlock,
        // Whether CoreMIDI holds a copy: `Drop` then leaks a reference to the block.
        handed_over: bool,
    }

    // SAFETY: the block is never called from Rust: it is only retained by CoreMIDI and
    // released by the drop, both atomic on a block's reference count. `Callback` is
    // `Send + Sync`: its closure is `Send` (`new` requires it) and sits behind a mutex.
    // A reference to the block is also leaked on drop once CoreMIDI has kept it, so the
    // block outlives any call CoreMIDI still has in flight.
    unsafe impl Send for Receiver {}

    /// A receiver's counters, readable after the receiver is gone.
    #[derive(Clone)]
    pub(crate) struct Counts(Arc<Callback>);

    impl Counts {
        /// The events lost, in UMP messages and truncated packets: each packet that ended
        /// inside a message, whose tail was dropped, counts one [`lost`](Losses::lost),
        /// and so does the message whose callback panicked and each one delivered after.
        pub(crate) fn losses(&self) -> Losses {
            self.0.losses.reader().get()
        }

        /// Whether the callback panicked: the delivery then ended, and no later list
        /// reaches it.
        pub(crate) fn has_panicked(&self) -> bool {
            self.0.fuse.is_blown()
        }
    }

    impl core::fmt::Debug for Counts {
        fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
            f.debug_struct("Counts")
                .field("losses", &self.losses())
                .field("panicked", &self.has_panicked())
                .finish()
        }
    }

    impl Receiver {
        /// A receiver for callers that take only the messages.
        pub(crate) fn for_messages<F>(mut on_ump: F) -> Self
        where
            F: FnMut(Message) + Send + 'static,
        {
            Self::new(move |event| {
                if let Event::Ump(timestamp, ump) = event {
                    on_ump(Message { timestamp, ump });
                }
            })
        }

        pub(crate) fn new<F>(on_event: F) -> Self
        where
            F: FnMut(Event) + Send + 'static,
        {
            let callback = Arc::new(Callback {
                on_event: Mutex::new(Some(Box::new(on_event))),
                losses: shared_counter().0,
                fuse: Fuse::new(),
            });
            let shared = Arc::clone(&callback);
            let block: ReceiveBlock = RcBlock::new(move |list: *const c_void, _: *mut c_void| {
                // The block's invoke is `extern "C-unwind"`: `receive` runs each call of
                // the callback in the fuse, which ends a panic before CoreMIDI's frames,
                // and `has_panicked` reports it.
                // SAFETY: CoreMIDI passes a valid event list for the length of the
                // call (MIDIServices.h, `MIDIReceiveBlock`), or null, which
                // `packets` reads as empty.
                unsafe { receive(&shared, list.cast::<MIDIEventList>()) };
            });
            Self {
                counts: Counts(callback),
                block,
                handed_over: false,
            }
        }

        /// Records that the call that creates the endpoint or port succeeded, so
        /// CoreMIDI holds a copy of the block. A receiver that was never handed over
        /// (the call failed, so CoreMIDI made no object that can call it) is dropped
        /// whole.
        pub(crate) fn mark_handed_over(&mut self) {
            self.handed_over = true;
        }

        /// The block, for the call that creates the endpoint or port: CoreMIDI copies
        /// (and so retains) it before that call returns.
        pub(crate) fn block(&self) -> MIDIReceiveBlock {
            RcBlock::as_ptr(&self.block).cast::<c_void>() as MIDIReceiveBlock
        }

        /// This receiver's counters; a clone outlives it.
        pub(crate) fn counts(&self) -> &Counts {
            &self.counts
        }
    }

    impl Drop for Receiver {
        fn drop(&mut self) {
            let taken = self.counts.0.on_event.lock().take();
            drop(taken);
            // One retained reference to the block is leaked once CoreMIDI has kept it, and
            // with it the block's clone of the callback: `MIDIServices.h` does not say
            // CoreMIDI holds the block through a call that is running when its endpoint
            // or port is disposed, so nothing can free the block under an in-flight
            // invoke. What stays is the callback's shell (a mutex and a counter), the
            // closure having been taken out above. An owner disposes before this runs.
            if self.handed_over {
                std::mem::forget(self.block.clone());
            }
        }
    }

    /// Hands one delivered event list to the callback, if it is still there.
    ///
    /// # Safety
    ///
    /// `list` must meet [`packets`]'s contract.
    unsafe fn receive(callback: &Callback, list: *const MIDIEventList) {
        let mut slot = callback.on_event.lock();
        let Some(on_event) = slot.as_mut() else {
            return;
        };
        let _ = callback.fuse.run(|| on_event(Event::List));
        // The message whose call panicked and each one the blown fuse skips is lost.
        let mut on_ump = |time, ump| {
            if !callback
                .fuse
                .run(|| on_event(Event::Ump(time, ump)))
                .is_ran()
            {
                callback.losses.add(Losses::lost(1));
            }
        };
        // SAFETY: the caller's contract.
        unsafe {
            packets(list, &mut |timestamp, words| {
                if !split_packet(timestamp, words, &mut on_ump) {
                    callback.losses.add(Losses::lost(1));
                }
            })
        }
    }

    /// Hands `on_ump` each message of a packet's `words`, in order, at `timestamp`.
    /// `false` when `words` ends inside a message: the tail is dropped.
    fn split_packet(
        timestamp: MIDITimeStamp,
        words: &[u32],
        on_ump: &mut dyn FnMut(HostTime, Ump),
    ) -> bool {
        let time = HostTime::new(timestamp);
        let mut umps = split_stream(words);
        for ump in umps.by_ref() {
            on_ump(time, ump);
        }
        umps.remainder().is_empty()
    }

    /// Hands each packet of `list` to `on_packet` as its timestamp and words.
    ///
    /// # Safety
    ///
    /// `list` must be null or point to a valid `MIDIEventList` whose `numPackets`
    /// packets each hold `wordCount` words, as CoreMIDI delivers it.
    unsafe fn packets(
        list: *const MIDIEventList,
        on_packet: &mut dyn FnMut(MIDITimeStamp, &[u32]),
    ) {
        if list.is_null() {
            return;
        }
        // SAFETY: `list` is valid (the caller's contract); the list is packed to
        // four bytes, so its fields are read unaligned.
        let count = unsafe { std::ptr::addr_of!((*list).numPackets).read_unaligned() };
        // SAFETY: the first packet is inside the list.
        let mut packet: *const MIDIEventPacket =
            unsafe { std::ptr::addr_of!((*list).packet).cast() };
        for _ in 0..count {
            // SAFETY: `packet` is one of the list's `count` packets (the first, or
            // `MIDIEventPacketNext` of the one before); its fields are read unaligned
            // for the four-byte packing. A packet is variable-length: its `words` run
            // for `wordCount` words, past the 64 the declaration names when CoreMIDI
            // gathers messages of one time timestamp into one packet, and the list holds
            // them all. The slice and `MIDIEventPacketNext` both take `wordCount` as
            // CoreMIDI wrote it, as the walk takes `numPackets`.
            let (timestamp, words) = unsafe {
                let timestamp = std::ptr::addr_of!((*packet).timeStamp).read_unaligned();
                let len = std::ptr::addr_of!((*packet).wordCount).read_unaligned() as usize;
                let words = std::ptr::addr_of!((*packet).words).cast::<u32>();
                (timestamp, std::slice::from_raw_parts(words, len))
            };
            on_packet(timestamp, words);
            // SAFETY: `packet` is a valid packet of the list (above).
            packet = unsafe { MIDIEventPacketNext(packet) };
        }
    }

    #[cfg(test)]
    mod receive_tests {
        use super::*;
        use crate::endpoint_info::protocol_id;
        use crate::output::{EventList, event_list_words};
        use std::sync::atomic::{AtomicUsize, Ordering};
        use tutti_ump::stream::Protocol;

        /// Runs `f` on an event list holding one packet of `words`.
        fn with_list(words: &[u32], f: impl FnOnce(*const MIDIEventList)) {
            let mut buffer = vec![0u32; event_list_words(1, words.len())];
            let list = EventList::new(&mut buffer, protocol_id(Protocol::Midi2), [(0, words)])
                .expect("one packet fits its capacity");
            f(list.as_ptr());
        }

        fn callback_calling(mut on_ump: OnUmp) -> Callback {
            Callback {
                on_event: Mutex::new(Some(Box::new(move |event| {
                    if let Event::Ump(time, ump) = event {
                        on_ump(time, ump);
                    }
                }))),
                losses: shared_counter().0,
                fuse: Fuse::new(),
            }
        }

        /// A 64-bit MIDI 2.0 Note On followed by a 32-bit MIDI 1.0 Channel Voice
        /// message in one packet are two messages (M2-104 Table 4: type 0x4 is two
        /// words, type 0x2 one), both at the packet's time.
        #[test]
        fn a_packet_of_a_64_bit_and_a_32_bit_message_is_two_messages_at_its_time() {
            let words = [0x4090_3C00, 0x8000_0000, 0x2090_3C64];
            let mut got = Vec::new();
            let whole = split_packet(24_000_000, &words, &mut |time, ump| {
                got.push((time, ump));
            });
            assert!(whole);
            assert_eq!(
                got,
                [
                    (
                        HostTime::new(24_000_000),
                        Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0])
                    ),
                    (
                        HostTime::new(24_000_000),
                        Ump::masked([0x2090_3C64, 0, 0, 0])
                    ),
                ]
            );
        }

        /// A packet that ends inside a 64-bit message drops that tail and reports it;
        /// the whole message before it is delivered.
        #[test]
        fn a_truncated_tail_is_dropped_and_reported() {
            let mut got = Vec::new();
            let whole = split_packet(0, &[0x2090_3C64, 0x4090_3C00], &mut |_, ump| {
                got.push(ump);
            });
            assert!(!whole);
            assert_eq!(got, [Ump::masked([0x2090_3C64, 0, 0, 0])]);
        }

        /// A packet's timestamp is its host time as stamped, and a stamp of 0 is a time
        /// of 0: on a received list it is not "now" (`MIDIReceivedEventList`).
        #[test]
        fn a_timestamp_is_its_host_time_and_zero_is_a_time() {
            let mut times = Vec::new();
            for timestamp in [3, 0] {
                split_packet(timestamp, &[0x2090_3C64], &mut |time, _| {
                    times.push(time);
                });
            }
            assert_eq!(times, [HostTime::new(3), HostTime::new(0)]);
        }

        /// A delivered list with a truncated message is counted once and still
        /// delivers the message before it.
        #[test]
        fn a_truncated_packet_in_a_list_is_counted() {
            let calls = Arc::new(AtomicUsize::new(0));
            let seen = Arc::clone(&calls);
            let callback = callback_calling(Box::new(move |_, _| {
                seen.fetch_add(1, Ordering::Relaxed);
            }));
            with_list(&[0x2090_3C64, 0x4090_3C00], |list| {
                // SAFETY: `list` is a valid event list.
                unsafe { receive(&callback, list) };
            });
            assert_eq!(calls.load(Ordering::Relaxed), 1);
            assert_eq!(callback.losses.reader().get(), Losses::lost(1));
        }

        /// A packet longer than the 64 words its declaration names, as CoreMIDI
        /// delivers 50 64-bit notes of one time timestamp (100 words), hands over every
        /// message, in order, and none is counted truncated.
        #[test]
        fn a_packet_past_64_words_delivers_every_message() {
            let notes: Vec<[u32; 2]> = (0..50u32)
                .map(|i| [0x4090_0000 | (i << 8), (0x1000 + i) << 16])
                .collect();
            let words: Vec<u32> = notes.iter().flatten().copied().collect();
            // The list laid out by hand, packed to four bytes: protocol and packet
            // count, then one packet's 64-bit time timestamp, word count and words.
            let mut list = vec![
                protocol_id(Protocol::Midi2).cast_unsigned(),
                1,
                0,
                0,
                u32::try_from(words.len()).expect("100 words"),
            ];
            list.extend_from_slice(&words);
            let log = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&log);
            let callback = callback_calling(Box::new(move |_, ump| seen.lock().push(ump)));
            // SAFETY: `list` is an event list of one packet of `words.len()` words,
            // laid out as `MIDIEventList` is (packed to four bytes).
            unsafe { receive(&callback, list.as_ptr().cast::<MIDIEventList>()) };
            let expected: Vec<Ump> = notes
                .iter()
                .map(|&[a, b]| Ump::masked([a, b, 0, 0]))
                .collect();
            assert_eq!(*log.lock(), expected);
            assert_eq!(callback.losses.reader().get(), Losses::ZERO);
        }

        /// A list announces itself once, before all its messages, whatever the number
        /// of packets in it: what a caller keeps per list (a clock reading) is made once.
        #[test]
        fn a_list_is_announced_once_before_its_messages() {
            let log = Arc::new(Mutex::new(Vec::new()));
            let seen = Arc::clone(&log);
            let callback = Callback {
                on_event: Mutex::new(Some(Box::new(move |event| {
                    seen.lock().push(matches!(event, Event::List));
                }))),
                losses: shared_counter().0,
                fuse: Fuse::new(),
            };
            with_list(&[0x2090_3C64, 0x2080_3C00], |list| {
                // SAFETY: `list` is a valid event list.
                unsafe { receive(&callback, list) };
                // SAFETY: as above.
                unsafe { receive(&callback, list) };
            });
            assert_eq!(*log.lock(), [true, false, false, true, false, false]);
        }

        /// A receiver whose creating call failed is freed whole: no reference to its
        /// block is leaked, so the callback's state lives in the counters handle alone.
        /// One handed over to CoreMIDI leaves a reference to the block, which holds the
        /// state, for a call still in flight when its owner is disposed.
        #[test]
        fn a_receiver_leaks_its_block_only_once_coremidi_kept_it() {
            let failed = Receiver::new(|_| {});
            let counts = failed.counts().clone();
            drop(failed);
            assert_eq!(Arc::strong_count(&counts.0), 1, "nothing is left behind");
            let mut made = Receiver::new(|_| {});
            made.mark_handed_over();
            let counts = made.counts().clone();
            drop(made);
            assert_eq!(
                Arc::strong_count(&counts.0),
                2,
                "the block's reference to the state stays"
            );
        }

        /// A panic in the callback does not unwind into CoreMIDI: the block returns,
        /// the receiver reports it, and the callback is not called for a later list.
        #[test]
        fn a_panic_in_the_callback_ends_the_delivery_and_is_reported() {
            let calls = Arc::new(AtomicUsize::new(0));
            let seen = Arc::clone(&calls);
            let receiver = Receiver::new(move |event| {
                if matches!(event, Event::List) {
                    seen.fetch_add(1, Ordering::Relaxed);
                    panic!("the callback failed");
                }
            });
            assert!(!receiver.counts().has_panicked());
            for _ in 0..2 {
                receiver
                    .block
                    .call((std::ptr::null::<c_void>(), std::ptr::null_mut::<c_void>()));
            }
            assert!(receiver.counts().has_panicked());
            assert_eq!(calls.load(Ordering::Relaxed), 1);
        }

        /// The message whose callback panicked counts one loss, and so does each message
        /// after it, in the same list and in a later one: of two lists of two messages,
        /// the first message panics, so all four are lost and the callback ran once.
        #[test]
        fn the_panicking_message_and_each_one_after_it_are_counted_lost() {
            let calls = Arc::new(AtomicUsize::new(0));
            let seen = Arc::clone(&calls);
            let callback = Callback {
                on_event: Mutex::new(Some(Box::new(move |event| {
                    if matches!(event, Event::Ump(..)) {
                        seen.fetch_add(1, Ordering::Relaxed);
                        panic!("the callback failed");
                    }
                }))),
                losses: shared_counter().0,
                fuse: Fuse::new(),
            };
            with_list(&[0x2090_3C64, 0x2080_3C00], |list| {
                for _ in 0..2 {
                    // SAFETY: `list` is a valid event list.
                    unsafe { receive(&callback, list) };
                }
            });
            assert!(callback.fuse.is_blown());
            assert_eq!(calls.load(Ordering::Relaxed), 1);
            assert_eq!(callback.losses.reader().get(), Losses::lost(4));
        }
    }
}

#[cfg(target_os = "macos")]
pub use coremidi::*;
