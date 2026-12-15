//! Reading what a client's ports receive.

use std::time::Duration;

use crate::client::{Client, EAGAIN};
use crate::error::{Error, Operation, check};
use crate::notification::Notification;
use crate::sys;
use tutti_ump::Ump;

/// One event read from a port, owned: alsa-lib's buffer is valid only until
/// the next read, so nothing here borrows it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Event {
    /// A UMP message.
    Ump {
        /// The message: the words its type takes from the event's fixed field.
        ump: Ump,
        /// When the port timestamped the event, as the time since its queue
        /// started; `None` when the port is not timestamping.
        timestamp: Option<Duration>,
    },
    /// What the system announce port says.
    Notification(Notification),
    /// Any other event: one the sequencer sends that is no message and no
    /// [`Notification`]. Its words are not given.
    Other,
}

impl Event {
    /// Copies what the backend needs out of `ev`.
    pub(crate) fn from_event(ev: &sys::snd_seq_ump_event_t) -> Self {
        // A UMP packet is the event whose `flags` carry `SND_SEQ_EVENT_UMP`
        // (`snd_seq_ev_is_ump`); an event without it is a sequencer event whatever its
        // `type` and words.
        if ev.flags & sys::SND_SEQ_EVENT_UMP != 0 {
            // The fixed field holds four words, which every message fits, so
            // the read always finds one.
            if let Ok(ump) = Ump::from_words(&ev.ump) {
                return Self::Ump {
                    ump,
                    timestamp: ev
                        .real_time()
                        .map(|t| Duration::new(u64::from(t.tv_sec), t.tv_nsec)),
                };
            }
        }
        Notification::of(ev.type_, ev.ump[0].to_ne_bytes()).map_or(Self::Other, Self::Notification)
    }
}

impl Client {
    /// Reads one event. The client answers `None` when none is queued.
    ///
    /// # Errors
    ///
    /// `snd_seq_ump_event_input`'s code for anything but an empty queue. `-ENOSPC` is the
    /// input overrun (alsa-lib's "input FIFO of sequencer overran, and some events are
    /// lost"; the FIFO is cleared), which [`Error::overrun`] names.
    pub fn read_event(&self) -> Result<Option<Event>, Error> {
        let mut ev: *mut sys::snd_seq_ump_event_t = std::ptr::null_mut();
        // SAFETY: `self.raw()` is open; `ev` is a valid out-pointer. On
        // success alsa-lib points it at a buffer it owns, valid until the
        // next call on this client. `ev` is copied by value at once below,
        // before any such call, and a `Client` is `!Sync`, so no other
        // thread calls into it meanwhile.
        let rc = unsafe { sys::snd_seq_ump_event_input(self.raw(), &mut ev) };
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
        Ok(Some(Event::from_event(ev)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ports::{Address, ClientId, PortId};
    use tutti_ump::function_block::Number;

    fn event(kind: u8, client: u8, port: u8) -> Event {
        event_data(kind, [client, port, 0, 0])
    }

    fn event_data(kind: u8, data: [u8; 4]) -> Event {
        Event::from_event(&sys::snd_seq_ump_event_t {
            type_: kind,
            ump: [u32::from_ne_bytes(data), 0, 0, 0],
            ..Default::default()
        })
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
            Event::Notification(Notification::PortSubscribed {
                sender: address(130, 1),
                dest: address(4, 2),
            })
        );
        assert_eq!(
            event_data(sys::SND_SEQ_EVENT_PORT_UNSUBSCRIBED, [4, 2, 130, 1]),
            Event::Notification(Notification::PortUnsubscribed {
                sender: address(4, 2),
                dest: address(130, 1),
            })
        );
        assert_eq!(
            event_data(sys::SND_SEQ_EVENT_UMP_EP_CHANGE, [130, 0, 0, 0]),
            Event::Notification(Notification::UmpEpChange(ClientId::new(130).unwrap()))
        );
        assert_eq!(
            event_data(sys::SND_SEQ_EVENT_UMP_BLOCK_CHANGE, [130, 31, 0, 0]),
            Event::Notification(Notification::UmpBlockChange {
                client: ClientId::new(130).unwrap(),
                block: Number::new(31).unwrap(),
            })
        );
        // A destination or block no table has is no announcement.
        assert_eq!(
            event_data(sys::SND_SEQ_EVENT_PORT_SUBSCRIBED, [130, 1, 255, 2]),
            Event::Other
        );
        assert_eq!(
            event_data(sys::SND_SEQ_EVENT_PORT_UNSUBSCRIBED, [130, 1, 4, 254]),
            Event::Other
        );
        assert_eq!(
            event_data(sys::SND_SEQ_EVENT_UMP_BLOCK_CHANGE, [130, 32, 0, 0]),
            Event::Other
        );
        assert_eq!(
            event_data(sys::SND_SEQ_EVENT_UMP_EP_CHANGE, [192, 0, 0, 0]),
            Event::Other
        );
    }

    /// Each announcement kind names its client, and a port kind its port too.
    #[test]
    fn an_announcement_names_its_client_and_port() {
        assert_eq!(
            event(sys::SND_SEQ_EVENT_CLIENT_START, 130, 9),
            Event::Notification(Notification::ClientStart(ClientId::new(130).unwrap()))
        );
        assert_eq!(
            event(sys::SND_SEQ_EVENT_PORT_START, 130, 9),
            Event::Notification(Notification::PortStart(Address::new(
                ClientId::new(130).unwrap(),
                PortId::new(9).unwrap()
            )))
        );
        assert_eq!(
            event(sys::SND_SEQ_EVENT_PORT_EXIT, 4, 1),
            Event::Notification(Notification::PortExit(Address::new(
                ClientId::new(4).unwrap(),
                PortId::new(1).unwrap()
            )))
        );
        assert_eq!(
            event(sys::SND_SEQ_EVENT_CLIENT_CHANGE, 4, 0),
            Event::Notification(Notification::ClientChange(ClientId::new(4).unwrap()))
        );
        assert_eq!(
            event(sys::SND_SEQ_EVENT_CLIENT_EXIT, 4, 0),
            Event::Notification(Notification::ClientExit(ClientId::new(4).unwrap()))
        );
        assert_eq!(
            event(sys::SND_SEQ_EVENT_PORT_CHANGE, 4, 2),
            Event::Notification(Notification::PortChange(Address::new(
                ClientId::new(4).unwrap(),
                PortId::new(2).unwrap()
            )))
        );
    }

    /// Any other event (a note, say) is `Other`, whatever its first word
    /// holds, and `Other` carries no words to read as music.
    #[test]
    fn another_event_is_other_never_a_message() {
        assert_eq!(event(sys::SND_SEQ_EVENT_NOTEON, 130, 9), Event::Other);
        assert_eq!(event(70, 130, 9), Event::Other);
        // An announcement whose bytes are no client or port says nothing.
        assert_eq!(event(sys::SND_SEQ_EVENT_PORT_START, 255, 255), Event::Other);
        assert_eq!(event(sys::SND_SEQ_EVENT_PORT_START, 5, 254), Event::Other);
        for kind in [
            sys::SND_SEQ_EVENT_CLIENT_START,
            sys::SND_SEQ_EVENT_CLIENT_EXIT,
            sys::SND_SEQ_EVENT_CLIENT_CHANGE,
        ] {
            assert_eq!(event(kind, 192, 0), Event::Other, "{kind}");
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
            ..Default::default()
        };
        assert_eq!(Event::from_event(&ev), Event::Other);
    }

    /// A UMP packet event carries its message, and the timestamp is its real time as
    /// a duration, none when the flags say the timestamp is a tick.
    #[test]
    fn a_ump_event_carries_its_words_and_real_time_timestamp() {
        let mut ev = sys::snd_seq_ump_event_t {
            flags: sys::SND_SEQ_EVENT_UMP,
            ump: [0x2090_4040, 0, 0, 0],
            ..Default::default()
        };
        ev.time[..4].copy_from_slice(&3u32.to_ne_bytes());
        ev.time[4..].copy_from_slice(&500u32.to_ne_bytes());
        ev.flags = sys::SND_SEQ_EVENT_UMP | sys::SND_SEQ_TIME_STAMP_REAL;
        let Event::Ump { ump, timestamp } = Event::from_event(&ev) else {
            panic!("a UMP packet event is a message");
        };
        assert_eq!(ump, Ump::masked([0x2090_4040, 0, 0, 0]));
        assert_eq!(timestamp, Some(Duration::new(3, 500)));
        ev.flags = sys::SND_SEQ_EVENT_UMP;
        assert!(matches!(
            Event::from_event(&ev),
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
        let Event::Ump { ump, .. } = Event::from_event(&ev) else {
            panic!("a UMP packet event is a message");
        };
        assert_eq!(ump, Ump::masked([0x4090_3C00, 0x8000_0000, 0, 0]));
    }
}
