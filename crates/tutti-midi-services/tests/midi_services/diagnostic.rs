//! The service's two diagnostic loopback endpoints, found through the
//! `DiagnosticLoopback` filter.

use tutti_midi_services::{
    Endpoint, MidiEndpointDeviceInformationFilters, endpoints, ensure_service_available,
};

/// Which of the two loopback endpoints: the first and the second in the service's listing
/// by endpoint device id. What is sent to one arrives at the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Loopback {
    A,
    B,
}

/// Both loopback endpoints, `A` then `B`.
pub(crate) fn loopbacks() -> [Endpoint; 2] {
    ensure_service_available().expect("the MIDI service is available");
    let found = endpoints(MidiEndpointDeviceInformationFilters::DiagnosticLoopback)
        .expect("the service lists its endpoints");
    <[Endpoint; 2]>::try_from(found)
        .unwrap_or_else(|found| panic!("the service lists two diagnostic loopbacks: {found:?}"))
}

/// The loopback endpoint `which`.
pub(crate) fn loopback(which: Loopback) -> Endpoint {
    let [a, b] = loopbacks();
    match which {
        Loopback::A => a,
        Loopback::B => b,
    }
}
