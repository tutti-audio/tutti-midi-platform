//! The service's clock: its frequency and the timestamp that asks for a send now.

use super::Error;
use super::call::{call, statics};
use crate::bindings::Windows::Devices::Midi2::{IMidiClockStatics, MidiClock};
use crate::checks::timestamp::Frequency;

/// The service's clock, whose ticks are `QueryPerformanceCounter`'s. A timestamp is a tick
/// count of it; the binding passes them as they are.
#[derive(Clone, Copy, Debug)]
pub(super) struct Clock {
    pub(super) frequency: Frequency,
    /// `MidiClock.TimestampConstantSendImmediately`: the timestamp that asks for a send now.
    immediate: u64,
}

impl Clock {
    /// Reads the clock's frequency from the service's API: `Error::ApiMissing` when the API is
    /// not present, `Error::Call` when a read fails and `Error::Timestamp` for a clock that
    /// reports no frequency.
    pub(super) fn new() -> Result<Self, Error> {
        let clock = statics::<MidiClock, IMidiClockStatics>()?;
        let frequency = call!("TimestampFrequency", clock, TimestampFrequency() -> u64)?;
        let immediate = call!(
            "TimestampConstantSendImmediately",
            clock,
            TimestampConstantSendImmediately() -> u64
        )?;
        Ok(Self {
            frequency: Frequency::new(frequency).ok_or(Error::Timestamp)?,
            immediate,
        })
    }

    /// The service's clock now, in ticks.
    pub(super) fn now(&self) -> Result<u64, Error> {
        let clock = statics::<MidiClock, IMidiClockStatics>()?;
        call!("Now", clock, Now() -> u64)
    }

    /// The timestamp that sends at `at` ticks, or now for `None`.
    pub(super) fn timestamp(&self, at: Option<u64>) -> u64 {
        at.unwrap_or(self.immediate)
    }
}

#[cfg(all(test, feature = "services-tests"))]
mod tests {
    use super::*;

    /// **The service's clock runs forward at its reported frequency**: two readings of `Now`
    /// never decrease, and the frequency is nonzero.
    #[test]
    fn the_services_clock_does_not_run_backwards() {
        let clock = Clock::new().expect("the API's clock");
        let service = statics::<MidiClock, IMidiClockStatics>().expect("the clock's statics");
        let first = call!("Now", service, Now() -> u64).expect("a reading");
        let second = call!("Now", service, Now() -> u64).expect("a reading");
        assert!(first <= second, "{first} {second}");
        assert!(clock.frequency.get() > 0);
    }
}
