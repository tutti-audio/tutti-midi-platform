//! Creating a UMP Endpoint and its blocks for this process's own client, as a user-space
//! device does (alsa-lib 1.2.13 or newer).

use std::os::raw::c_uint;

use tutti_ump::function_block::GroupsSpanned;
use tutti_ump::stream::ProductInstanceId;

use crate::client::Client;
use crate::endpoint_info::{
    BlockFields, EndpointInfo, IdentityNumbers, block_number, c_name_of, endpoint_flags,
    protocol_bits, protocol_caps_bits, version_word,
};

use crate::error::{Error, Operation, check};
use crate::record::Record;
use crate::sys;

impl Client {
    /// Creates `endpoint` and its blocks as this client's own UMP Endpoint
    /// (`snd_seq_create_ump_endpoint`, then `snd_seq_create_ump_block` for each
    /// block), as a user-space device does.
    ///
    /// Call it right after opening the client, before any other port: alsa-lib
    /// sets the client's protocol from the Endpoint's, renames the client to the
    /// Endpoint's name, and creates the Endpoint port (port 0, with
    /// [`PortCaps::UMP_ENDPOINT`](crate::PortCaps::UMP_ENDPOINT) and
    /// [`PortType::MIDI_UMP`](crate::PortType::MIDI_UMP)) and one port per Group
    /// (ports 1 to `num_groups`, Group 1 first). A second Endpoint on the same
    /// client is refused with `-EBUSY`. Each block must lie within the `num_groups`
    /// Groups, and alsa-lib marks every block it creates active whatever
    /// [`Info::active`](tutti_ump::function_block::Info::active) says.
    ///
    /// # Errors
    ///
    /// [`crate::Error::NulInName`] for a name with a NUL, [`crate::Error::BlockId`] for a
    /// block past number 31 and [`crate::Error::Reserved`] for a reserved protocol or
    /// MIDI 1.0 port, all before anything is created; else the code of the
    /// call that failed.
    pub fn create_ump_endpoint(
        &self,
        endpoint: &EndpointInfo,
        num_groups: GroupsSpanned,
    ) -> Result<(), Error> {
        let info = Record::<sys::snd_ump_endpoint_info_t>::new()?;
        let p = info.as_ptr();
        let cname = c_name_of(endpoint.name.as_deref())?;
        let protocol = protocol_bits(endpoint.protocol)?;
        let words = endpoint.device.as_ref().map(IdentityNumbers::from_device);
        let product_id = c_name_of(endpoint.instance.as_ref().map(ProductInstanceId::as_str))?;
        let mut numbered = Vec::with_capacity(endpoint.blocks.len());
        for block in &endpoint.blocks {
            let fields = BlockFields::from_info(&block.info)?;
            numbered.push((
                fields,
                block_number(fields.id)?,
                c_name_of(block.name.as_deref())?,
            ));
        }
        // The count is the highest block number plus one: the sequencer refuses a
        // block numbered at or past it.
        let count = numbered
            .iter()
            .map(|(fields, ..)| fields.id + 1)
            .max()
            .unwrap_or(0);
        // SAFETY: `info` is a live record; `cname`, `product_id` and `words.revision`
        // outlive the calls that copy them.
        unsafe {
            sys::snd_ump_endpoint_info_set_protocol_caps(p, protocol_caps_bits(&endpoint.info));
            sys::snd_ump_endpoint_info_set_protocol(p, protocol);
            sys::snd_ump_endpoint_info_set_version(p, version_word(endpoint.info.version));
            sys::snd_ump_endpoint_info_set_flags(p, endpoint_flags(&endpoint.info));
            sys::snd_ump_endpoint_info_set_num_blocks(p, count);
            sys::snd_ump_endpoint_info_set_name(p, cname.as_ptr());
            sys::snd_ump_endpoint_info_set_product_id(p, product_id.as_ptr());
            if let Some(words) = words {
                sys::snd_ump_endpoint_info_set_manufacturer_id(p, words.manufacturer);
                sys::snd_ump_endpoint_info_set_family_id(p, c_uint::from(words.family));
                sys::snd_ump_endpoint_info_set_model_id(p, c_uint::from(words.model));
                sys::snd_ump_endpoint_info_set_sw_revision(p, words.revision.as_ptr());
            }
        }
        // SAFETY: `self.raw()` is open and `info` is a live record, which alsa-lib
        // copies.
        let rc = unsafe {
            sys::snd_seq_create_ump_endpoint(self.raw(), p.cast(), c_uint::from(num_groups.get()))
        };
        check(rc, Operation::CreateUmpEndpoint)?;
        for (fields, id, cname) in &numbered {
            let info = Record::<sys::snd_ump_block_info_t>::new()?;
            let p = info.as_ptr();
            // SAFETY: `info` is a live record; `cname` outlives the call that copies it.
            unsafe {
                sys::snd_ump_block_info_set_block_id(p, fields.id);
                sys::snd_ump_block_info_set_active(p, u32::from(fields.active));
                sys::snd_ump_block_info_set_direction(p, fields.direction);
                sys::snd_ump_block_info_set_first_group(p, fields.first_group);
                sys::snd_ump_block_info_set_num_groups(p, fields.num_groups);
                sys::snd_ump_block_info_set_ui_hint(p, fields.ui_hint);
                sys::snd_ump_block_info_set_flags(p, fields.flags);
                sys::snd_ump_block_info_set_midi_ci_version(p, fields.midi_ci_version);
                sys::snd_ump_block_info_set_sysex8_streams(p, fields.sysex8_streams);
                sys::snd_ump_block_info_set_name(p, cname.as_ptr());
            }
            // SAFETY: `self.raw()` is open and `info` is a live record.
            let rc = unsafe { sys::snd_seq_create_ump_block(self.raw(), *id, p.cast()) };
            check(rc, Operation::CreateUmpBlock)?;
        }
        Ok(())
    }
}
