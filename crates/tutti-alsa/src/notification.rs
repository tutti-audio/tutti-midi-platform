//! The sequencer's announce port: what it says when a client or port starts, exits or
//! changes.

use crate::client::Client;
use crate::error::Error;
use crate::ports::{Address, ClientId, PortId};
use crate::sys;
use tutti_ump::function_block::Number;

/// An announcement from the system announce port, with the client (and port)
/// it names.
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
    pub(crate) fn of(kind: u8, data: [u8; 4]) -> Option<Self> {
        let client = ClientId::new(data[0]);
        let address = |at: usize| {
            Some(Address::new(
                ClientId::new(data[at])?,
                PortId::new(data[at + 1])?,
            ))
        };
        match kind {
            sys::SND_SEQ_EVENT_CLIENT_START => client.map(Self::ClientStart),
            sys::SND_SEQ_EVENT_CLIENT_EXIT => client.map(Self::ClientExit),
            sys::SND_SEQ_EVENT_CLIENT_CHANGE => client.map(Self::ClientChange),
            sys::SND_SEQ_EVENT_PORT_START => address(0).map(Self::PortStart),
            sys::SND_SEQ_EVENT_PORT_EXIT => address(0).map(Self::PortExit),
            sys::SND_SEQ_EVENT_PORT_CHANGE => address(0).map(Self::PortChange),
            sys::SND_SEQ_EVENT_PORT_SUBSCRIBED => Some(Self::PortSubscribed {
                sender: address(0)?,
                dest: address(2)?,
            }),
            sys::SND_SEQ_EVENT_PORT_UNSUBSCRIBED => Some(Self::PortUnsubscribed {
                sender: address(0)?,
                dest: address(2)?,
            }),
            sys::SND_SEQ_EVENT_UMP_EP_CHANGE => client.map(Self::UmpEpChange),
            sys::SND_SEQ_EVENT_UMP_BLOCK_CHANGE => Some(Self::UmpBlockChange {
                client: client?,
                block: Number::new(data[1])?,
            }),
            _ => None,
        }
    }
}

impl Client {
    /// Subscribes `port` to the system announce port, which sends an event
    /// whenever a client or port starts, exits or changes.
    ///
    /// # Errors
    ///
    /// `snd_seq_connect_from`'s code.
    pub fn connect_from_announce(&self, port: PortId) -> Result<(), Error> {
        self.connect_from(port, Address::ANNOUNCE)
    }
}
