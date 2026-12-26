//! Creating a UMP Endpoint and its blocks for this process's own client, as a user-space
//! device does (alsa-lib 1.2.13 or newer).

use std::os::raw::c_uint;

use tutti_midi1::device_inquiry::IdentityReply;
use tutti_ump::discovery::Endpoint;
use tutti_ump::function_block::GroupsSpanned;
use tutti_ump::stream::{EndpointName, ProductInstanceId};

use crate::client::{Client, c_name};
use crate::endpoint_info::{
    BlockFields, IdentityNumbers, c_name_or_empty, endpoint_flags, protocol_bits,
    protocol_caps_bits, version_word,
};
use crate::error::{Error, Operation, check};
use crate::ports::PortId;
use crate::record::Record;
use crate::sys;

/// The Endpoint port of a client that has a UMP Endpoint: the first alsa-lib creates.
const ENDPOINT_PORT: PortId = PortId::new(0).unwrap();

impl Client {
    /// Publishes `endpoint` as this client's own UMP Endpoint, so that the client looks like a
    /// MIDI 2.0 device, and returns its Endpoint port.
    ///
    /// # Platform-specific behavior
    ///
    /// Call it right after opening the client, before making any port. alsa-lib then does the
    /// following:
    ///
    /// - sets the client's protocol from the Endpoint's and renames the client to the Endpoint's name;
    /// - creates the Endpoint port, port 0, with
    ///   [`PortCaps::UMP_ENDPOINT`](crate::PortCaps::UMP_ENDPOINT) and
    ///   [`PortType::MIDI_UMP`](crate::PortType::MIDI_UMP);
    /// - creates one port per Group, from port 1 for Group 1, up to the last Group a block spans and
    ///   at least one.
    ///
    /// alsa-lib marks every block it creates active, whatever
    /// [`Block::active`](tutti_ump::function_block::Block::active) says. A block that declares no
    /// MIDI-CI version is recorded with version 1 (seen with alsa-lib 1.2.16), and a declared
    /// version as given. It calls `snd_seq_create_ump_endpoint`, then `snd_seq_create_ump_block`
    /// for each block.
    ///
    /// The record's Device Identity is the Endpoint's own, else `fallback_identity`; with neither,
    /// the record holds none.
    ///
    /// Needs alsa-lib 1.2.13 or newer.
    ///
    /// # Errors
    ///
    /// Returns [`Error::NulInName`] for a name with a NUL byte, creating nothing, else the code of the
    /// call that failed. A second Endpoint on one client is refused with `-EBUSY`
    /// ([`Error::is_busy`]).
    ///
    /// # Examples
    ///
    /// One block, in and out, on the first Group:
    ///
    /// ```no_run
    /// use tutti_alsa::{Client, MidiVersion};
    /// use tutti_ump::Group;
    /// use tutti_ump::discovery::{Capabilities, Endpoint, Protocols};
    /// use tutti_ump::function_block::{Block, Direction, GroupRange};
    /// use tutti_ump::stream::{EndpointName, Protocol};
    ///
    /// # fn main() -> Result<(), Box<dyn std::error::Error>> {
    /// let block = Block::new(Direction::Bidirectional, GroupRange::single(Group::MIN));
    /// let endpoint = Endpoint::builder(Capabilities::new(Protocols::Both), Protocol::Midi2)
    ///     .name(EndpointName::new("Tutti Piano")?)
    ///     .block(block)
    ///     .build()?;
    ///
    /// let client = Client::open("piano", MidiVersion::Midi2)?;
    /// let port = client.create_ump_endpoint(&endpoint, None)?;
    /// assert_eq!(port.get(), 0);
    /// # Ok(())
    /// # }
    /// ```
    pub fn create_ump_endpoint(
        &self,
        endpoint: &Endpoint,
        fallback_identity: Option<IdentityReply>,
    ) -> Result<PortId, Error> {
        let info = Record::<sys::snd_ump_endpoint_info_t>::new()?;
        let record = info.as_ptr();
        let endpoint_info = endpoint.endpoint_info();
        let cname = c_name_or_empty(endpoint.name().map(EndpointName::as_str))?;
        let identity_numbers = endpoint
            .identity()
            .or(fallback_identity.as_ref())
            .map(IdentityNumbers::from_device);
        let product_id = c_name_or_empty(
            endpoint
                .product_instance_id()
                .map(ProductInstanceId::as_str),
        )?;
        let blocks = endpoint
            .number_of_function_blocks()
            .ids()
            .zip(endpoint.blocks())
            .map(|(number, block)| {
                Ok((
                    BlockFields::from_block(number, block),
                    c_name(block.name().as_str())?,
                ))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        // The end of the last Group any block spans.
        let num_groups = endpoint
            .blocks()
            .iter()
            .map(|block| block.groups().first().get() + block.groups().span().get())
            .max()
            .unwrap_or(GroupsSpanned::MIN.get());
        // SAFETY: `info` is a live record; `cname`, `product_id` and `identity_numbers.revision`
        // outlive the calls that copy them.
        unsafe {
            sys::snd_ump_endpoint_info_set_protocol_caps(
                record,
                protocol_caps_bits(&endpoint_info),
            );
            sys::snd_ump_endpoint_info_set_protocol(record, protocol_bits(endpoint.protocol()));
            sys::snd_ump_endpoint_info_set_version(record, version_word(endpoint_info.version));
            sys::snd_ump_endpoint_info_set_flags(record, endpoint_flags(&endpoint_info));
            sys::snd_ump_endpoint_info_set_num_blocks(
                record,
                c_uint::from(endpoint.number_of_function_blocks().get()),
            );
            sys::snd_ump_endpoint_info_set_name(record, cname.as_ptr());
            sys::snd_ump_endpoint_info_set_product_id(record, product_id.as_ptr());
            if let Some(identity_numbers) = identity_numbers {
                sys::snd_ump_endpoint_info_set_manufacturer_id(
                    record,
                    identity_numbers.manufacturer,
                );
                sys::snd_ump_endpoint_info_set_family_id(
                    record,
                    c_uint::from(identity_numbers.family),
                );
                sys::snd_ump_endpoint_info_set_model_id(
                    record,
                    c_uint::from(identity_numbers.model),
                );
                sys::snd_ump_endpoint_info_set_sw_revision(
                    record,
                    identity_numbers.revision.as_ptr(),
                );
            }
        }
        // SAFETY: `self.as_ptr()` is open and `info` is a live record, which alsa-lib
        // copies.
        let rc = unsafe {
            sys::snd_seq_create_ump_endpoint(self.as_ptr(), record.cast(), c_uint::from(num_groups))
        };
        check(rc, Operation::CreateUmpEndpoint)?;
        for (fields, cname) in &blocks {
            let info = Record::<sys::snd_ump_block_info_t>::new()?;
            let record = info.as_ptr();
            // SAFETY: `info` is a live record; `cname` outlives the call that copies it.
            unsafe {
                sys::snd_ump_block_info_set_block_id(record, fields.id);
                sys::snd_ump_block_info_set_active(record, u32::from(fields.active));
                sys::snd_ump_block_info_set_direction(record, fields.direction);
                sys::snd_ump_block_info_set_first_group(record, fields.first_group);
                sys::snd_ump_block_info_set_num_groups(record, fields.num_groups);
                sys::snd_ump_block_info_set_ui_hint(record, fields.ui_hint);
                sys::snd_ump_block_info_set_flags(record, fields.flags);
                sys::snd_ump_block_info_set_midi_ci_version(record, fields.midi_ci_version);
                sys::snd_ump_block_info_set_sysex8_streams(record, fields.sysex8_streams);
                sys::snd_ump_block_info_set_name(record, cname.as_ptr());
            }
            // SAFETY: `self.as_ptr()` is open and `info` is a live record.
            let rc = unsafe {
                sys::snd_seq_create_ump_block(self.as_ptr(), fields.id.cast_signed(), record.cast())
            };
            check(rc, Operation::CreateUmpBlock)?;
        }
        Ok(ENDPOINT_PORT)
    }
}
