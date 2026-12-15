//! What the service declares of its endpoints.

use tutti_midi_services::{Endpoint, Loopback, endpoints, ensure_service_available};
use tutti_ump::discovery::Protocols;
use tutti_ump::function_block::Count;
use tutti_ump::reserved::MaybeReserved;
use tutti_ump::stream::UmpVersion;

fn loopback(which: Loopback) -> Endpoint {
    ensure_service_available().expect("the MIDI service is available");
    endpoints()
        .expect("the service lists its endpoints")
        .into_iter()
        .find(|e| e.loopback == Some(which))
        .unwrap_or_else(|| panic!("the service lists diagnostic loopback {which:?}"))
}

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
        let declared = loopback(which)
            .info
            .expect("the service reads a diagnostic loopback endpoint's info");
        assert!(
            declared.info.protocols == Protocols::from_bits(true, true),
            "{which:?}: {declared:?}"
        );
        assert!(
            !declared.info.rx_jr && !declared.info.tx_jr && !declared.info.static_function_blocks
        );
        assert_eq!(declared.info.version, UmpVersion { major: 0, minor: 0 });
        assert_eq!(
            declared.info.number_of_function_blocks,
            MaybeReserved::Value(Count::new(0).unwrap())
        );
        assert!(declared.blocks.is_empty(), "{which:?}: {declared:?}");
        // A loopback endpoint is MIDI 2.0 and nothing on the other side answers its
        // discovery, so `IsEndpointDiscoveryComplete` stays false (read over 35 s on Windows 11
        // 25H2 with MIDI Services Preview 15). Microsoft's `MidiEndpointDeviceInformation` page
        // says it "is true from the moment the endpoint is created" only for "an endpoint that
        // doesn't use discovery in the protocol, such as a MIDI 1.0 device", and calls it "a
        // useful hint, not a promise" that "stays false if discovery was stopped partway".
        assert!(!declared.discovery_complete, "{which:?}: {declared:?}");
    }
}
