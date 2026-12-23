//! The service's clock and its timestamps: ticks of the clock, `MidiClock.TimestampFrequency` per
//! second, as `Duration`s and back.
//!
//! The ticks are `QueryPerformanceCounter`'s, so a tick count is a point on the OS
//! monotonic clock, and the two conversions are the whole mapping from a tick count to
//! time since that clock's origin. Pairing it with another clock is the caller's.

#[cfg(windows)]
use crate::call::{call, statics};
#[cfg(windows)]
use crate::sys::Windows::Devices::Midi2::{IMidiClockStatics, MidiClock};
#[cfg(windows)]
use crate::{Error, Operation};
use std::num::NonZeroU64;
use std::time::Duration;

const NANOS_PER_SECOND: u128 = 1_000_000_000;

/// Ticks per second of the service's clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct TimestampFrequency(NonZeroU64);

impl TimestampFrequency {
    /// The frequency `ticks_per_second`; `None` for zero, which no clock has.
    #[must_use]
    pub fn new(ticks_per_second: u64) -> Option<Self> {
        NonZeroU64::new(ticks_per_second).map(Self)
    }

    /// The ticks per second.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0.get()
    }

    /// How long `ticks` ticks last, rounded down to a nanosecond.
    #[must_use]
    pub fn to_duration(self, ticks: u64) -> Duration {
        let hz = self.0.get();
        // The remainder is under `hz`, so its nanoseconds are under a second.
        let nanos = u128::from(ticks % hz) * NANOS_PER_SECOND / u128::from(hz);
        Duration::new(ticks / hz, nanos as u32)
    }

    /// The fewest ticks that last at least `time`, so that `to_duration(to_ticks(t)) >= t`:
    /// a message timestamped with them is never timestamped before `t`. `None` past a `u64`.
    #[must_use]
    pub fn to_ticks(self, time: Duration) -> Option<u64> {
        // A product past a `u128` is past a `u64` of ticks too.
        let scaled = time.as_nanos().checked_mul(u128::from(self.0.get()))?;
        u64::try_from(scaled.div_ceil(NANOS_PER_SECOND)).ok()
    }
}

impl std::fmt::Display for TimestampFrequency {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ticks per second", self.0)
    }
}

impl From<TimestampFrequency> for u64 {
    fn from(frequency: TimestampFrequency) -> Self {
        frequency.get()
    }
}

/// The ticks per second, which are never zero.
impl TryFrom<u64> for TimestampFrequency {
    type Error = std::num::TryFromIntError;

    fn try_from(ticks_per_second: u64) -> Result<Self, Self::Error> {
        NonZeroU64::try_from(ticks_per_second).map(Self)
    }
}

#[cfg(windows)]
/// The service's clock, whose ticks are `QueryPerformanceCounter`'s. A timestamp is a tick
/// count of it; the binding passes them as they are.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Clock {
    pub(crate) frequency: TimestampFrequency,
    /// `MidiClock.TimestampConstantSendImmediately`: the timestamp that asks for a send now.
    immediate: u64,
    /// `MidiClock.TimestampConstantMessageQueueMaximumFutureTicks`: how far ahead of `Now` the
    /// service schedules a message.
    pub(crate) maximum_future_ticks: u64,
}

#[cfg(windows)]
impl Clock {
    /// Reads the clock's frequency from the service's API: `Error::ApiMissing` when the API is
    /// not present, `Error::Os` when a read fails and `Error::ZeroClockFrequency` for a clock that
    /// reports no frequency.
    pub(crate) fn new() -> Result<Self, Error> {
        let clock = statics::<MidiClock, IMidiClockStatics>()?;
        let frequency = call!(Operation::TimestampFrequency, clock, TimestampFrequency() -> u64)?;
        let immediate = call!(
            Operation::TimestampConstantSendImmediately,
            clock,
            TimestampConstantSendImmediately() -> u64
        )?;
        let maximum_future_ticks = call!(
            Operation::TimestampConstantMessageQueueMaximumFutureTicks,
            clock,
            TimestampConstantMessageQueueMaximumFutureTicks() -> u64
        )?;
        Ok(Self {
            frequency: TimestampFrequency::new(frequency).ok_or(Error::ZeroClockFrequency)?,
            immediate,
            maximum_future_ticks,
        })
    }

    /// The service's clock now, in ticks.
    pub(crate) fn now(&self) -> Result<u64, Error> {
        let clock = statics::<MidiClock, IMidiClockStatics>()?;
        call!(Operation::Now, clock, Now() -> u64)
    }

    /// The timestamp that sends at `at` ticks, or now for `None`.
    pub(crate) fn timestamp(&self, at: Option<u64>) -> u64 {
        at.unwrap_or(self.immediate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEN_MHZ: u64 = 10_000_000;

    fn frequency(ticks_per_second: u64) -> TimestampFrequency {
        TimestampFrequency::new(ticks_per_second).expect("a nonzero frequency")
    }

    #[test]
    fn a_frequency_prints_its_ticks_per_second() {
        assert_eq!(frequency(TEN_MHZ).to_string(), "10000000 ticks per second");
    }

    #[test]
    fn a_frequency_converts_to_and_from_its_number_and_refuses_zero() {
        assert_eq!(u64::from(frequency(TEN_MHZ)), TEN_MHZ);
        assert_eq!(
            TimestampFrequency::try_from(TEN_MHZ),
            Ok(frequency(TEN_MHZ))
        );
        assert!(TimestampFrequency::try_from(0).is_err());
    }

    /// **A tick lasts one over the frequency**: a second of ticks is a second, and a tick at
    /// 10 MHz is 100 ns.
    #[test]
    fn a_tick_lasts_one_over_the_frequency() {
        let f = frequency(TEN_MHZ);
        assert_eq!(f.to_duration(TEN_MHZ), Duration::from_secs(1));
        assert_eq!(f.to_duration(1), Duration::from_nanos(100));
        assert_eq!(f.to_ticks(Duration::from_secs(1)), Some(TEN_MHZ));
        assert_eq!(f.to_ticks(Duration::from_nanos(100)), Some(1));
    }

    /// **A time to ticks rounds up and ticks to a time rounds down**: at 3 Hz a tick is
    /// 333,333,333.33 ns.
    #[test]
    fn the_roundings_never_timestamp_a_message_early() {
        let f = frequency(3);
        let ns = Duration::from_nanos;
        assert_eq!(f.to_duration(1), ns(333_333_333));
        assert_eq!(f.to_ticks(ns(1)), Some(1));
        assert_eq!(f.to_ticks(ns(333_333_333)), Some(1));
        assert_eq!(f.to_ticks(ns(333_333_334)), Some(2));
    }

    /// **A time survives the round trip no earlier than it was**, and a tick count survives
    /// it exactly while a tick is at least a nanosecond.
    #[test]
    fn a_round_trip_is_never_early() {
        for hz in [3, 1_000, TEN_MHZ, 1_000_000_000] {
            let f = frequency(hz);
            for nanos in [
                0,
                1,
                99,
                100,
                101,
                999_999_999,
                1_000_000_001,
                86_400_000_000_000,
            ] {
                let time = Duration::from_nanos(nanos);
                let back = f.to_duration(f.to_ticks(time).expect("in range"));
                assert!(back >= time, "{hz} Hz: {time:?} came back as {back:?}");
            }
        }
        for hz in [1_000, TEN_MHZ, 1_000_000_000] {
            let f = frequency(hz);
            for ticks in [0, 1, 2, 1_000_001, 123_456_789_012] {
                assert_eq!(f.to_ticks(f.to_duration(ticks)), Some(ticks));
            }
        }
    }

    /// **What no clock has is refused**: a zero frequency and a count past a `u64` of ticks.
    /// Every `u64` of ticks is a `Duration`.
    #[test]
    fn what_is_out_of_range_is_none() {
        assert_eq!(TimestampFrequency::new(0), None);
        assert_eq!(
            frequency(1).to_duration(u64::MAX),
            Duration::from_secs(u64::MAX)
        );
        assert_eq!(
            frequency(1).to_ticks(Duration::from_secs(u64::MAX)),
            Some(u64::MAX)
        );
        assert_eq!(frequency(2).to_ticks(Duration::from_secs(u64::MAX)), None);
        assert_eq!(frequency(u64::MAX).to_ticks(Duration::MAX), None);
    }
}

#[cfg(all(test, windows, feature = "services-tests"))]
mod service_tests {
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
    /// `QueryPerformanceCounter` reads lie between them and do not decrease, compared as
    /// times through the clock's frequency.
    #[test]
    fn the_services_clock_is_the_performance_counter() {
        let clock = Clock::new().expect("the API's clock");
        assert_eq!(clock.frequency.get(), qpc_frequency());
        let service = statics::<MidiClock, IMidiClockStatics>().expect("the clock's statics");
        let before = qpc();
        let first = call!(Operation::Now, service, Now() -> u64).expect("a reading");
        let second = call!(Operation::Now, service, Now() -> u64).expect("a reading");
        let after = qpc();
        let time = |ticks| clock.frequency.to_duration(ticks);
        let (before, first, second, after) = (time(before), time(first), time(second), time(after));
        assert!(
            before <= first && first <= second && second <= after,
            "{before:?} {first:?} {second:?} {after:?}"
        );
    }
}
