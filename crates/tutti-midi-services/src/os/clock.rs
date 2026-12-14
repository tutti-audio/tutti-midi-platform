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
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };

    fn qpc() -> u64 {
        let mut count = 0;
        // SAFETY: `count` is a live `i64` the call writes; it cannot fail on Windows XP or later.
        assert_ne!(unsafe { QueryPerformanceCounter(&mut count) }, 0);
        u64::try_from(count).expect("a count is not negative")
    }

    fn qpc_frequency() -> u64 {
        let mut frequency = 0;
        // SAFETY: `frequency` is a live `i64` the call writes; it cannot fail on Windows XP or later.
        assert_ne!(unsafe { QueryPerformanceFrequency(&mut frequency) }, 0);
        u64::try_from(frequency).expect("a frequency is not negative")
    }

    /// **The service's clock is `QueryPerformanceCounter`**: its frequency is
    /// `QueryPerformanceFrequency`, and two readings of `Now` taken between two
    /// `QueryPerformanceCounter` reads lie between them and do not decrease, compared in
    /// nanoseconds through the clock's frequency.
    #[test]
    fn the_services_clock_is_the_performance_counter() {
        let clock = Clock::new().expect("the API's clock");
        assert_eq!(clock.frequency.get(), qpc_frequency());
        let service = statics::<MidiClock, IMidiClockStatics>().expect("the clock's statics");
        let before = qpc();
        let first = call!("Now", service, Now() -> u64).expect("a reading");
        let second = call!("Now", service, Now() -> u64).expect("a reading");
        let after = qpc();
        let nanos = |ticks| clock.frequency.nanos(ticks).expect("a reading is in range");
        let (before, first, second, after) =
            (nanos(before), nanos(first), nanos(second), nanos(after));
        assert!(
            before <= first && first <= second && second <= after,
            "{before} {first} {second} {after}"
        );
    }
}
