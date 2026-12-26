//! The endpoint device monitor against the service's always-present diagnostic loopback pair.

use std::collections::BTreeSet;
use std::sync::mpsc::channel;

use crate::deadline::Deadline;
use crate::diagnostic::loopbacks;
use tutti_midi_services::{
    EndpointDeviceMonitor, MidiEndpointDeviceInformationFilters, Notification, endpoints,
    ensure_service_available,
};

/// The standard endpoints and the loopback pair.
const FILTERS: MidiEndpointDeviceInformationFilters = MidiEndpointDeviceInformationFilters(
    MidiEndpointDeviceInformationFilters::AllStandardEndpoints.0
        | MidiEndpointDeviceInformationFilters::DiagnosticLoopback.0,
);

/// The loopback endpoints' ids, lower case.
fn loopback_ids() -> BTreeSet<String> {
    loopbacks().iter().map(|e| e.id.to_lowercase()).collect()
}

/// **A started monitor reports every endpoint the service lists as added**, so the listing
/// and the monitor agree on the loopback pair's ids and names.
#[test]
fn a_started_monitor_reports_each_listed_endpoint_as_added() {
    ensure_service_available().expect("the MIDI service is available");
    let listed = endpoints(FILTERS).expect("the service lists its endpoints");
    let mut waiting = loopback_ids();
    assert_eq!(waiting.len(), 2, "both loopback endpoints in {listed:?}");
    let (tx, changes) = channel();
    let _monitor = EndpointDeviceMonitor::start(FILTERS, move |change| {
        // The test may have ended: a send to a dropped receiver is the end.
        let _ = tx.send(change);
    })
    .expect("the monitor starts");
    let wait = Deadline::start();
    while !waiting.is_empty() {
        let change = wait
            .recv(&changes)
            .unwrap_or_else(|e| panic!("{waiting:?} never added: {e}"))
            .expect("a change that can be read");
        if let Notification::Added(endpoint) = change {
            let listed = listed
                .iter()
                .find(|e| e.id.eq_ignore_ascii_case(&endpoint.id));
            if let Some(listed) = listed {
                assert_eq!(&endpoint, listed, "the monitor describes it as the listing");
            }
            waiting.remove(&endpoint.id.to_lowercase());
        }
    }
}

/// **A started monitor reports the end of its first pass after every endpoint the service
/// lists**: `EnumerationCompleted` marks the end of the first search for devices (Microsoft's
/// `MidiEndpointDeviceWatcher` page), so each loopback endpoint is `Added` before it, and it is
/// reported once.
#[test]
fn a_started_monitor_reports_the_end_of_its_first_pass_after_the_listed_endpoints() {
    ensure_service_available().expect("the MIDI service is available");
    let mut waiting = loopback_ids();
    assert_eq!(waiting.len(), 2, "both loopback endpoints");
    let (tx, changes) = channel();
    let _monitor = EndpointDeviceMonitor::start(FILTERS, move |change| {
        // The test may have ended: a send to a dropped receiver is the end.
        let _ = tx.send(change);
    })
    .expect("the monitor starts");
    let wait = Deadline::start();
    loop {
        let change = wait
            .recv(&changes)
            .expect("the first pass ends")
            .expect("a change that can be read");
        match change {
            Notification::Added(endpoint) => {
                waiting.remove(&endpoint.id.to_lowercase());
            }
            Notification::EnumerationCompleted => break,
            _ => {}
        }
    }
    assert!(
        waiting.is_empty(),
        "{waiting:?} not added before the end of the first pass"
    );
}
