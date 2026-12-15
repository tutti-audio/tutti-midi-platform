//! The sequencer's announce port: what it says when a client or port starts, exits or
//! changes.

use crate::client::Client;
use crate::error::Error;
use crate::ports::{Address, ClientId, PortId};
use crate::sys;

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
}

impl Notification {
    /// What an event of type `kind` announces, if it says a client or port
    /// started, exited or changed. The event's data begins with `address`, the
    /// client (and port) it is about; one that is no address is no announcement.
    pub(crate) fn of(kind: u8, address: [u8; 2]) -> Option<Self> {
        let client = ClientId::new(address[0]);
        let address = || Some(Address::new(client?, PortId::new(address[1])?));
        match kind {
            sys::SND_SEQ_EVENT_CLIENT_START => client.map(Self::ClientStart),
            sys::SND_SEQ_EVENT_CLIENT_EXIT => client.map(Self::ClientExit),
            sys::SND_SEQ_EVENT_CLIENT_CHANGE => client.map(Self::ClientChange),
            sys::SND_SEQ_EVENT_PORT_START => address().map(Self::PortStart),
            sys::SND_SEQ_EVENT_PORT_EXIT => address().map(Self::PortExit),
            sys::SND_SEQ_EVENT_PORT_CHANGE => address().map(Self::PortChange),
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
