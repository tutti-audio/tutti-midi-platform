//! What the service declares of its endpoints.

use crate::diagnostic::{Loopback, loopback};
use tutti_ump::discovery::Protocols;
use tutti_ump::function_block::Count;
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::UmpVersion;

/// **A diagnostic loopback endpoint declares what the service creates it with**, which is
/// its diagnostics transport's: it supports the MIDI 1.0 and the MIDI 2.0 protocols
/// (`MidiEndpointCapabilities_SupportsMidi1Protocol | ..Midi2Protocol`, which the service
/// keeps as the endpoint's supported protocols until discovery says otherwise), and it runs no
/// UMP Endpoint discovery, so it declares no JR Timestamps, no UMP version, no Function Block
/// and no static flag. What stream configuration it agrees is not pinned: the diagnostics
/// transport sets none, and the service's source does not state the value a client reads.
#[test]
fn a_loopback_endpoint_declares_both_protocols_and_nothing_else() {
    for which in [Loopback::A, Loopback::B] {
        let declared_info = loopback(which)
            .info
            .expect("the service reads a diagnostic loopback endpoint's info");
        assert!(
            declared_info.report.protocols == Protocols::from_bits(true, true),
            "{which:?}: {declared_info:?}"
        );
        assert!(
            !declared_info.report.rx_jr
                && !declared_info.report.tx_jr
                && !declared_info.report.static_function_blocks
        );
        assert_eq!(
            declared_info.report.version,
            Some(UmpVersion { major: 0, minor: 0 })
        );
        assert_eq!(
            declared_info.report.number_of_function_blocks,
            MaybeReserved::Value(Count::new(0).unwrap())
        );
        assert!(
            declared_info.report.blocks.is_empty(),
            "{which:?}: {declared_info:?}"
        );
        // A loopback endpoint is MIDI 2.0 and nothing on the other side answers its
        // discovery, so `IsEndpointDiscoveryComplete` stays false (read over 35 s on Windows 11
        // 25H2 with MIDI Services Preview 15). By Microsoft's
        // `MidiEndpointDeviceInformation` page, only an endpoint with no discovery in its
        // protocol, a MIDI 1.0 device for one, has it true from the start; a discovery that is
        // cut off leaves it false, so it is no guarantee.
        assert!(
            !declared_info.discovery_complete,
            "{which:?}: {declared_info:?}"
        );
    }
}
