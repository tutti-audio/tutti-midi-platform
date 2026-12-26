//! The sequencer's announce port: what it says when a client or port starts, exits or
//! changes.

use crate::client::ClientId;
use crate::ports::{Address, PortId};
use crate::sys;
use tutti_ump::function_block::Number;

/// What the system announce port says: a client or port started, exited or changed.
///
/// Subscribe a port to [`Address::ANNOUNCE`] and these arrive as
/// [`Event::Notification`](crate::Event::Notification).
///
/// # Examples
///
/// ```no_run
/// use tutti_alsa::{Client, Event, Notification};
///
/// fn changes(client: &Client) -> Result<(), tutti_alsa::Error> {
///     while let Some(event) = client.read_event()? {
///         if let Event::Notification { notification, .. } = event {
///             match notification {
///                 Notification::PortStart(address) => println!("{address} appeared"),
///                 Notification::PortExit(address) => println!("{address} left"),
///                 _ => {}
///             }
///         }
///     }
///     Ok(())
/// }
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Notification {
    /// A client started: its number.
    ClientStart(ClientId),
    /// A client exited: its number.
    ClientExit(ClientId),
    /// A client's info changed (its name, for one): its number.
    ClientChange(ClientId),
    /// A port started: its address.
    PortStart(Address),
    /// A port exited: its address.
    PortExit(Address),
    /// A port's info changed (its name or capabilities): its address.
    PortChange(Address),
    /// `SND_SEQ_EVENT_PORT_SUBSCRIBED`: ports were connected (`snd_seq_connect_t`).
    PortSubscribed {
        /// The sending port.
        sender: Address,
        /// The receiving port.
        dest: Address,
    },
    /// `SND_SEQ_EVENT_PORT_UNSUBSCRIBED`: ports were disconnected (`snd_seq_connect_t`).
    PortUnsubscribed {
        /// The sending port.
        sender: Address,
        /// The receiving port.
        dest: Address,
    },
    /// `SND_SEQ_EVENT_UMP_EP_CHANGE`: a client's UMP Endpoint info changed
    /// (`snd_seq_ev_ump_notify_t`): its number.
    UmpEpChange(ClientId),
    /// `SND_SEQ_EVENT_UMP_BLOCK_CHANGE`: a client's UMP Block info changed
    /// (`snd_seq_ev_ump_notify_t`).
    UmpBlockChange {
        /// The client.
        client: ClientId,
        /// The Function Block.
        block: Number,
    },
}

impl Notification {
    /// What an event of type `kind` announces, if it is one of the sequencer's own
    /// notices. The event's data begins with `data`: an address (`snd_seq_addr_t`) for a
    /// client or port notice, two addresses (`snd_seq_connect_t`) for a subscription and a
    /// client and block (`snd_seq_ev_ump_notify_t`) for a UMP change. Data that is no
    /// address, or no block, is no announcement.
    pub(crate) fn from_event_data(kind: u8, data: [u8; 4]) -> Option<Self> {
        // `snd_seq_addr_t`s, client then port: the sender's or the announced
        // port's, then the destination's.
        let [first_client, first_port, second_client, second_port] = data;
        let client = ClientId::new(first_client);
        let address = |client, port| Some(Address::new(ClientId::new(client)?, PortId::new(port)?));
        let first = || address(first_client, first_port);
        let second = || address(second_client, second_port);
        match kind {
            sys::SND_SEQ_EVENT_CLIENT_START => client.map(Self::ClientStart),
            sys::SND_SEQ_EVENT_CLIENT_EXIT => client.map(Self::ClientExit),
            sys::SND_SEQ_EVENT_CLIENT_CHANGE => client.map(Self::ClientChange),
            sys::SND_SEQ_EVENT_PORT_START => first().map(Self::PortStart),
            sys::SND_SEQ_EVENT_PORT_EXIT => first().map(Self::PortExit),
            sys::SND_SEQ_EVENT_PORT_CHANGE => first().map(Self::PortChange),
            sys::SND_SEQ_EVENT_PORT_SUBSCRIBED => Some(Self::PortSubscribed {
                sender: first()?,
                dest: second()?,
            }),
            sys::SND_SEQ_EVENT_PORT_UNSUBSCRIBED => Some(Self::PortUnsubscribed {
                sender: first()?,
                dest: second()?,
            }),
            sys::SND_SEQ_EVENT_UMP_EP_CHANGE => client.map(Self::UmpEpChange),
            sys::SND_SEQ_EVENT_UMP_BLOCK_CHANGE => Some(Self::UmpBlockChange {
                client: client?,
                block: Number::new(first_port)?,
            }),
            _ => None,
        }
    }
}
