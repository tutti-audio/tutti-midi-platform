//! Creating a UMP Endpoint and its blocks for this process's own client, as a user-space
//! device does (alsa-lib 1.2.13 or newer).

use std::os::raw::c_uint;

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
    /// Creates `endpoint` and its blocks as this client's own UMP Endpoint
    /// (`snd_seq_create_ump_endpoint`, then `snd_seq_create_ump_block` for each
    /// block), as a user-space device does, and returns its Endpoint port.
    ///
    /// Call it right after opening the client, before any other port: alsa-lib
    /// sets the client's protocol from the Endpoint's, renames the client to the
    /// Endpoint's name, and creates the Endpoint port (port 0, with
    /// [`PortCaps::UMP_ENDPOINT`](crate::PortCaps::UMP_ENDPOINT) and
    /// [`PortType::MIDI_UMP`](crate::PortType::MIDI_UMP)) and one port per Group up to the
    /// last one a block spans, at least one (ports 1 on, Group 1 first). A second Endpoint on
    /// the same client is refused with `-EBUSY` ([`Error::is_busy`]). alsa-lib marks every block
    /// it creates active whatever [`Block::active`](tutti_ump::function_block::Block::active)
    /// endpoint_info. A block that declares no MIDI-CI version is recorded with version 1, as seen with
    /// alsa-lib 1.2.16; a declared version is recorded as given.
    ///
    /// # Errors
    ///
    /// [`Error::NulInName`] for a name with a NUL, before anything is created; else the code
    /// of the call that failed.
    pub fn create_ump_endpoint(&self, endpoint: &Endpoint) -> Result<PortId, Error> {
        let info = Record::<sys::snd_ump_endpoint_info_t>::new()?;
        let record = info.as_ptr();
        let endpoint_info = endpoint.endpoint_info();
        let cname = c_name_or_empty(endpoint.name().map(EndpointName::as_str))?;
        let identity_numbers = endpoint.identity().map(IdentityNumbers::from_device);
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
