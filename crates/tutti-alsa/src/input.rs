//! Reading what a client's ports receive.

use std::time::Duration;

use crate::client::Client;
use crate::error::EAGAIN;
use crate::error::{Error, Operation, check};
use crate::notification::Notification;
use crate::ports::{Address, read_route};
use crate::sys;
use tutti_ump::Ump;

/// One event read from a UMP client's port.
///
/// It owns its data: alsa-lib's buffer is valid only until the next read. Each variant names the
/// port that sent it (`source`) and the port it arrived at (`dest`).
///
/// # Examples
///
/// ```no_run
/// use tutti_alsa::{Client, Event};
///
/// fn drain(client: &Client) -> Result<(), tutti_alsa::Error> {
///     while let Some(event) = client.read_event()? {
///         match event {
///             Event::Ump { ump, source, .. } => println!("{source}: {:08x?}", ump.words()),
///             Event::Notification { notification, .. } => println!("{notification:?}"),
///             // Also any kind added later: the enum is non-exhaustive.
///             other => println!("something else from {}", other.source()),
///         }
///     }
///     Ok(())
/// }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Event {
    /// A MIDI message.
    Ump {
        /// The message: the words its type takes from the event's fixed field.
        ump: Ump,
        /// When the port timestamped the event, as the time since its queue
        /// started; `None` when the port is not timestamping.
        timestamp: Option<Duration>,
        /// The sending port.
        source: Address,
        /// The receiving port.
        dest: Address,
    },
    /// What the system announce port says.
    Notification {
        /// The announcement.
        notification: Notification,
        /// The sending port: the announce port, for the system's own notices.
        source: Address,
        /// The receiving port.
        dest: Address,
    },
    /// Any other event: one the sequencer sends that is no message and no
    /// [`Notification`]. Its words are not given.
    Other {
        /// The event's type (`snd_seq_ump_event_t::type`, `SND_SEQ_EVENT_*`).
        event_type: u8,
        /// The sending port.
        source: Address,
        /// The receiving port.
        dest: Address,
    },
}

impl Event {
    /// Returns the port that sent the event.
    #[must_use]
    pub fn source(&self) -> Address {
        match self {
            Self::Ump { source, .. }
            | Self::Notification { source, .. }
            | Self::Other { source, .. } => *source,
        }
    }

    /// Returns the port the event arrived at.
    #[must_use]
    pub fn dest(&self) -> Address {
        match self {
            Self::Ump { dest, .. } | Self::Notification { dest, .. } | Self::Other { dest, .. } => {
                *dest
            }
        }
    }

    /// Copies the event out of `ev`.
    ///
    /// # Errors
    ///
    /// [`Error::Number`] when the event's source or destination is no address.
    pub(crate) fn from_event(ev: &sys::snd_seq_ump_event_t) -> Result<Self, Error> {
        let (source, dest) = read_route(ev.source, ev.dest)?;
        // A UMP packet is the event whose `flags` carry `SND_SEQ_EVENT_UMP`
        // (`snd_seq_ev_is_ump`); an event without it is a sequencer event whatever its
        // `type` and words.
        if ev.flags & sys::SND_SEQ_EVENT_UMP != 0 {
            // The fixed field holds four words, which every message fits, so
            // the read always finds one.
            if let Ok(ump) = Ump::from_words(&ev.ump) {
                return Ok(Self::Ump {
                    ump,
                    timestamp: ev
                        .real_time()
                        .map(|t| Duration::new(u64::from(t.tv_sec), t.tv_nsec)),
                    source,
                    dest,
                });
            }
        }
        Ok(
            Notification::from_event_data(ev.type_, ev.ump[0].to_ne_bytes()).map_or(
                Self::Other {
                    event_type: ev.type_,
                    source,
                    dest,
                },
                |notification| Self::Notification {
                    notification,
                    source,
                    dest,
                },
            ),
        )
    }
}

impl Client {
    /// Reads one event, or `None` when none is queued. It never waits.
    ///
    /// To wait for events, see [`input_descriptors`](Self::input_descriptors). See [`Event`] for an
    /// example.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Number`] for an event whose source or destination is no address, else
    /// `snd_seq_ump_event_input`'s code. `-ENOSPC`, which [`Error::is_overrun`] tests, means the input
    /// overran: events were lost and alsa-lib cleared the queue.
    pub fn read_event(&self) -> Result<Option<Event>, Error> {
        let mut ev: *mut sys::snd_seq_ump_event_t = std::ptr::null_mut();
        // SAFETY: `self.as_ptr()` is open; `ev` is a valid out-pointer. On
        // success alsa-lib points it at a buffer it owns, valid until the
        // next call on this client. `ev` is copied by value at once below,
        // before any such call, and a `Client` is `!Sync`, so no other
        // thread calls into it meanwhile.
        let rc = unsafe { sys::snd_seq_ump_event_input(self.as_ptr(), &mut ev) };
        if rc == EAGAIN {
            return Ok(None);
        }
        check(rc, Operation::UmpEventInput)?;
        // SAFETY: `rc >= 0` means alsa-lib wrote a complete event at `ev` (it sets it
        // to NULL only with a negative code), which `as_ref` checks for NULL; it is
        // copied out by value before any other call.
        let ev = unsafe { ev.as_ref() }.ok_or(Error::NullPointer {
            operation: Operation::UmpEventInput,
        })?;
        Event::from_event(ev).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::ClientId;
    use crate::ports::{Address, PortId};
    use tutti_ump::function_block::Number;

    fn event(kind: u8, client: u8, port: u8) -> Event {
        event_data(kind, [client, port, 0, 0])
    }

    /// The route every test event travels: sent by 130:1, delivered to 4:2.
    const SOURCE: sys::snd_seq_addr_t = sys::snd_seq_addr_t {
        client: 130,
        port: 1,
    };
    const DEST: sys::snd_seq_addr_t = sys::snd_seq_addr_t { client: 4, port: 2 };

    fn event_data(kind: u8, data: [u8; 4]) -> Event {
        Event::from_event(&sys::snd_seq_ump_event_t {
            type_: kind,
            ump: [u32::from_ne_bytes(data), 0, 0, 0],
            source: SOURCE,
            dest: DEST,
            ..Default::default()
        })
        .expect("the test route is two addresses")
    }

    /// What an announcement of `notification` over the test route reads as.
    fn notified(notification: Notification) -> Event {
        Event::Notification {
            notification,
            source: address(130, 1),
            dest: address(4, 2),
        }
    }

    /// What an event of type `event_type` that says nothing reads as.
    fn other(event_type: u8) -> Event {
        Event::Other {
            event_type,
            source: address(130, 1),
            dest: address(4, 2),
        }
    }

    fn address(client: u8, port: u8) -> Address {
        Address::new(ClientId::new(client).unwrap(), PortId::new(port).unwrap())
    }

    /// A subscription notice names the sender and then the destination
    /// (`snd_seq_connect_t`), and a UMP change names the client and the block
    /// (`snd_seq_ev_ump_notify_t`).
    #[test]
    fn a_subscription_and_a_ump_change_carry_their_payloads() {
        assert_eq!(
            event_data(sys::SND_SEQ_EVENT_PORT_SUBSCRIBED, [130, 1, 4, 2]),
            notified(Notification::PortSubscribed {
                sender: address(130, 1),
                dest: address(4, 2),
            })
        );
        assert_eq!(
            event_data(sys::SND_SEQ_EVENT_PORT_UNSUBSCRIBED, [4, 2, 130, 1]),
            notified(Notification::PortUnsubscribed {
                sender: address(4, 2),
                dest: address(130, 1),
            })
        );
        assert_eq!(
            event_data(sys::SND_SEQ_EVENT_UMP_EP_CHANGE, [130, 0, 0, 0]),
            notified(Notification::UmpEpChange(ClientId::new(130).unwrap()))
        );
        assert_eq!(
            event_data(sys::SND_SEQ_EVENT_UMP_BLOCK_CHANGE, [130, 31, 0, 0]),
            notified(Notification::UmpBlockChange {
                client: ClientId::new(130).unwrap(),
                block: Number::new(31).unwrap(),
            })
        );
        // A destination or block no table has is no announcement.
        assert_eq!(
            event_data(sys::SND_SEQ_EVENT_PORT_SUBSCRIBED, [130, 1, 255, 2]),
            other(sys::SND_SEQ_EVENT_PORT_SUBSCRIBED)
        );
        assert_eq!(
            event_data(sys::SND_SEQ_EVENT_PORT_UNSUBSCRIBED, [130, 1, 4, 254]),
            other(sys::SND_SEQ_EVENT_PORT_UNSUBSCRIBED)
        );
        assert_eq!(
            event_data(sys::SND_SEQ_EVENT_UMP_BLOCK_CHANGE, [130, 32, 0, 0]),
            other(sys::SND_SEQ_EVENT_UMP_BLOCK_CHANGE)
        );
        assert_eq!(
            event_data(sys::SND_SEQ_EVENT_UMP_EP_CHANGE, [192, 0, 0, 0]),
            other(sys::SND_SEQ_EVENT_UMP_EP_CHANGE)
        );
    }

    /// Each announcement kind names its client, and a port kind its port too.
    #[test]
    fn an_announcement_names_its_client_and_port() {
        assert_eq!(
            event(sys::SND_SEQ_EVENT_CLIENT_START, 130, 9),
            notified(Notification::ClientStart(ClientId::new(130).unwrap()))
        );
        assert_eq!(
            event(sys::SND_SEQ_EVENT_PORT_START, 130, 9),
            notified(Notification::PortStart(Address::new(
                ClientId::new(130).unwrap(),
                PortId::new(9).unwrap()
            )))
        );
        assert_eq!(
            event(sys::SND_SEQ_EVENT_PORT_EXIT, 4, 1),
            notified(Notification::PortExit(Address::new(
                ClientId::new(4).unwrap(),
                PortId::new(1).unwrap()
            )))
        );
        assert_eq!(
            event(sys::SND_SEQ_EVENT_CLIENT_CHANGE, 4, 0),
            notified(Notification::ClientChange(ClientId::new(4).unwrap()))
        );
        assert_eq!(
            event(sys::SND_SEQ_EVENT_CLIENT_EXIT, 4, 0),
            notified(Notification::ClientExit(ClientId::new(4).unwrap()))
        );
        assert_eq!(
            event(sys::SND_SEQ_EVENT_PORT_CHANGE, 4, 2),
            notified(Notification::PortChange(Address::new(
                ClientId::new(4).unwrap(),
                PortId::new(2).unwrap()
            )))
        );
    }

    /// Any other event (a note, say) is `Other`, whatever its first word
    /// holds, and `Other` carries no words to read as music.
    #[test]
    fn another_event_is_other_never_a_message() {
        assert_eq!(
            event(sys::SND_SEQ_EVENT_NOTEON, 130, 9),
            other(sys::SND_SEQ_EVENT_NOTEON)
        );
        assert_eq!(event(70, 130, 9), other(70));
        // An announcement whose bytes are no client or port says nothing.
        assert_eq!(
            event(sys::SND_SEQ_EVENT_PORT_START, 255, 255),
            other(sys::SND_SEQ_EVENT_PORT_START)
        );
        assert_eq!(
            event(sys::SND_SEQ_EVENT_PORT_START, 5, 254),
            other(sys::SND_SEQ_EVENT_PORT_START)
        );
        for kind in [
            sys::SND_SEQ_EVENT_CLIENT_START,
            sys::SND_SEQ_EVENT_CLIENT_EXIT,
            sys::SND_SEQ_EVENT_CLIENT_CHANGE,
        ] {
            assert_eq!(event(kind, 192, 0), other(kind), "{kind}");
        }
    }

    /// An event without the UMP flag is `Other` even when its type is 0 and its words
    /// are a valid packet: `snd_seq_ev_is_ump` is the flag, not the type.
    #[test]
    fn type_0_without_the_ump_flag_is_other() {
        let ev = sys::snd_seq_ump_event_t {
            type_: 0,
            flags: 0,
            ump: [0x2090_4040, 0, 0, 0],
            source: SOURCE,
            dest: DEST,
            ..Default::default()
        };
        assert_eq!(Event::from_event(&ev).unwrap(), other(0));
    }

    /// A UMP packet event carries its message, and the timestamp is its real time as
    /// a duration, none when the flags say the timestamp is a tick.
    #[test]
    fn a_ump_event_carries_its_words_and_real_time_timestamp() {
        let mut ev = sys::snd_seq_ump_event_t {
            flags: sys::SND_SEQ_EVENT_UMP,
            ump: [0x2090_4040, 0, 0, 0],
            source: SOURCE,
            dest: DEST,
            ..Default::default()
        };
        ev.time[..4].copy_from_slice(&3u32.to_ne_bytes());
        ev.time[4..].copy_from_slice(&500u32.to_ne_bytes());
        ev.flags = sys::SND_SEQ_EVENT_UMP | sys::SND_SEQ_TIME_STAMP_REAL;
        let Event::Ump {
            ump,
            timestamp,
            source,
            dest,
        } = Event::from_event(&ev).unwrap()
        else {
            panic!("a UMP packet event is a message");
        };
        assert_eq!(ump, Ump::masked([0x2090_4040, 0, 0, 0]));
        assert_eq!(timestamp, Some(Duration::new(3, 500)));
        assert_eq!((source, dest), (address(130, 1), address(4, 2)));
        ev.flags = sys::SND_SEQ_EVENT_UMP;
        assert!(matches!(
            Event::from_event(&ev).unwrap(),
            Event::Ump {
                timestamp: None,
                ..
            }
        ));
    }

    /// A message takes only the words its type has (M2-104 Table 4: type 0x4 is
    /// two words): what follows in the fixed field is not part of it.
    #[test]
    fn a_ump_event_reads_the_words_of_its_message_type_only() {
        let ev = sys::snd_seq_ump_event_t {
            flags: sys::SND_SEQ_EVENT_UMP,
            ump: [0x4090_3C00, 0x8000_0000, 0xDEAD_BEEF, 0xFFFF_FFFF],
            ..Default::default()
        };
        let Event::Ump { ump, .. } = Event::from_event(&ev).unwrap() else {
            panic!("a UMP packet event is a message");
        };
        assert_eq!(ump, Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]));
    }

    /// A source or destination outside the sequencer's tables is no address, and the
    /// event is refused with the number named, never read with a made-up route.
    #[test]
    fn a_route_that_is_no_address_is_refused() {
        let bad = |source, dest| {
            Event::from_event(&sys::snd_seq_ump_event_t {
                source,
                dest,
                ..Default::default()
            })
        };
        let good = sys::snd_seq_addr_t { client: 1, port: 1 };
        assert!(matches!(
            bad(
                sys::snd_seq_addr_t {
                    client: 192,
                    port: 0
                },
                good
            ),
            Err(crate::Error::Number {
                what: "source client",
                id: 192
            })
        ));
        assert!(matches!(
            bad(
                sys::snd_seq_addr_t {
                    client: 1,
                    port: 254
                },
                good
            ),
            Err(crate::Error::Number {
                what: "source port",
                id: 254
            })
        ));
        assert!(matches!(
            bad(
                good,
                sys::snd_seq_addr_t {
                    client: 255,
                    port: 0
                }
            ),
            Err(crate::Error::Number {
                what: "destination client",
                id: 255
            })
        ));
        assert!(matches!(
            bad(
                good,
                sys::snd_seq_addr_t {
                    client: 1,
                    port: 255
                }
            ),
            Err(crate::Error::Number {
                what: "destination port",
                id: 255
            })
        ));
        let ev = bad(good, good).unwrap();
        assert_eq!((ev.source(), ev.dest()), (address(1, 1), address(1, 1)));
    }
}
