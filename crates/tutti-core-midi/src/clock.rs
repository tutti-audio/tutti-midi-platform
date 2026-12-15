//! The Mach host clock CoreMIDI timestamps its packets with.

#[cfg(target_os = "macos")]
mod coremidi {
    use mach2::kern_return::KERN_SUCCESS;
    use mach2::mach_time::{mach_absolute_time, mach_timebase_info, mach_timebase_info_data_t};
    use std::sync::OnceLock;
    use std::time::Duration;

    /// A host clock time (`MIDITimeStamp`): the Mach host clock's ticks, as
    /// `mach_absolute_time` reads them, which is what CoreMIDI timestamps its packets
    /// with. A tick is not a nanosecond: [`Timebase`] holds the ratio.
    ///
    /// On receive the value is the packet's own timestamp, and 0 is a time like any
    /// other (`MIDIServices.h` for `MIDIReceivedEventList`: a timestamp of 0 is not
    /// "now"). Only [`Output::send`](crate::Output::send) reads "now": it sends with the
    /// timestamp 0, which `MIDISendEventList` reads that way.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct HostTime(u64);

    impl HostTime {
        /// The host time of `ticks` ticks.
        #[must_use]
        pub const fn new(ticks: u64) -> Self {
            Self(ticks)
        }

        /// The ticks.
        #[must_use]
        pub const fn get(self) -> u64 {
            self.0
        }

        /// The host clock now (`mach_absolute_time`). Allocation-free, so it runs in
        /// CoreMIDI's callback.
        #[must_use]
        pub fn now() -> Self {
            // SAFETY: no arguments, no state.
            Self(unsafe { mach_absolute_time() })
        }
    }

    impl std::fmt::Display for HostTime {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "{} ticks", self.0)
        }
    }

    impl From<u64> for HostTime {
        fn from(ticks: u64) -> Self {
            Self::new(ticks)
        }
    }

    impl From<HostTime> for u64 {
        fn from(time: HostTime) -> Self {
            time.get()
        }
    }

    /// The host clock's tick as a ratio of nanoseconds: `nanos = ticks * numer / denom`.
    ///
    /// Both conversions round down, so a time read from a packet and converted
    /// forth and back can come out earlier by up to one tick: at Apple Silicon's 125/3
    /// a tick is 41.67 ns, and a duration of 1 ns is 0 ticks.
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct Timebase {
        numer: u32,
        denom: u32,
    }

    impl Timebase {
        /// A ratio of `numer` to `denom`; `None` when `denom` is 0.
        #[must_use]
        pub(crate) fn new(numer: u32, denom: u32) -> Option<Self> {
            (denom != 0).then_some(Self { numer, denom })
        }

        /// The machine's, read once (`mach_timebase_info`). Read it before the first
        /// callback of a receiver if the callback converts, since the first read is a
        /// system call.
        #[must_use]
        pub fn get() -> Self {
            static BASE: OnceLock<Timebase> = OnceLock::new();
            *BASE.get_or_init(|| {
                let mut info = mach_timebase_info_data_t { numer: 0, denom: 0 };
                // SAFETY: `info` is a valid out-pointer.
                let rc = unsafe { mach_timebase_info(&mut info) };
                // The call cannot fail on a supported macOS; 1:1 is an Intel Mac's base.
                if rc != KERN_SUCCESS {
                    return Timebase { numer: 1, denom: 1 };
                }
                Timebase::new(info.numer, info.denom).unwrap_or(Timebase { numer: 1, denom: 1 })
            })
        }

        /// `time` as a duration since the host clock's origin, rounded down to a
        /// nanosecond; `u128` so a machine's uptime times `numer` cannot overflow.
        #[must_use]
        pub fn duration(self, time: HostTime) -> Duration {
            let nanos = u128::from(time.get()) * u128::from(self.numer) / u128::from(self.denom);
            Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
        }

        /// `duration` since the host clock's origin as host time, rounded down to a
        /// tick: the inverse of [`duration`](Self::duration) only where a tick is a
        /// whole number of nanoseconds. Saturates at `u64::MAX` ticks.
        #[must_use]
        pub fn host_time(self, duration: Duration) -> HostTime {
            let ticks =
                duration.as_nanos() * u128::from(self.denom) / u128::from(self.numer.max(1));
            HostTime::new(u64::try_from(ticks).unwrap_or(u64::MAX))
        }
    }

    #[cfg(test)]
    mod host_clock_tests {
        use super::*;

        fn ticks(n: u64) -> HostTime {
            HostTime::new(n)
        }

        // Apple Silicon's base is 125/3: 3 ticks are 125 ns, so 24 000 000 ticks (one
        // of its seconds is 24 MHz) are 1 s.
        #[test]
        fn a_tick_is_the_timebases_ratio_of_a_nanosecond() {
            let base = Timebase::new(125, 3).unwrap();
            assert_eq!(base.duration(ticks(24_000_000)), Duration::from_secs(1));
            assert_eq!(base.duration(ticks(3)), Duration::from_nanos(125));
            // An uptime of years of ticks does not overflow the product.
            assert!(base.duration(ticks(u64::MAX)) > Duration::from_secs(1 << 30));
        }

        // `host_time` inverts `duration` at Apple Silicon's base: a second is 24 000 000
        // ticks, 125 ns is 3, and a duration saturates rather than wraps.
        #[test]
        fn host_time_inverts_duration_and_is_nanos_by_the_bases_ratio() {
            let base = Timebase::new(125, 3).unwrap();
            assert_eq!(base.host_time(Duration::from_secs(1)), ticks(24_000_000));
            assert_eq!(base.host_time(Duration::from_nanos(125)), ticks(3));
            assert_eq!(
                base.host_time(base.duration(ticks(123_456_789))),
                ticks(123_456_789)
            );
            assert_eq!(base.host_time(Duration::MAX), ticks(u64::MAX));
            // `host_time` is `nanos * denom / numer`, pinned at Apple Silicon's 125/3 and
            // an Intel Mac's 1/1.
            assert_eq!(
                base.host_time(Duration::from_nanos(50_000_000_000)),
                ticks(1_200_000_000)
            );
            assert_eq!(
                base.host_time(Duration::from_nanos(49_990_000_000)),
                ticks(1_199_760_000)
            );
            let intel = Timebase::new(1, 1).unwrap();
            assert_eq!(
                intel.host_time(Duration::from_nanos(50_000_000_000)),
                ticks(50_000_000_000)
            );
        }

        // Both conversions round down: at 125/3 one tick is 41 ns (41.67 floored), and
        // a duration shorter than a tick is no ticks, so a time converted to a
        // duration and back can be a tick early.
        #[test]
        fn both_conversions_round_down() {
            let base = Timebase::new(125, 3).unwrap();
            assert_eq!(base.duration(ticks(1)), Duration::from_nanos(41));
            assert_eq!(base.host_time(Duration::from_nanos(41)), ticks(0));
            assert_eq!(base.host_time(base.duration(ticks(1))), ticks(0));
            assert_eq!(base.host_time(Duration::from_nanos(42)), ticks(1));
        }

        // A host time prints as its ticks, and converts from and to them.
        #[test]
        fn a_host_time_prints_and_converts_as_its_ticks() {
            assert_eq!(ticks(24_000_000).to_string(), "24000000 ticks");
            assert_eq!(HostTime::from(7), ticks(7));
            assert_eq!(u64::from(ticks(7)), 7);
            assert_eq!(u64::from(HostTime::from(u64::MAX)), u64::MAX);
        }

        // A base with no denominator cannot be built, so `duration` never divides by
        // zero.
        #[test]
        fn a_timebase_needs_a_denominator() {
            assert_eq!(Timebase::new(1, 0), None);
        }

        // The machine's base reads a positive duration for the clock's reading.
        #[test]
        fn the_machines_base_is_usable() {
            assert!(Timebase::get().duration(HostTime::now()) > Duration::ZERO);
        }

        // The host clock does not run backwards.
        #[test]
        fn the_host_clock_does_not_run_backwards() {
            let first = HostTime::now();
            assert!(HostTime::now() >= first);
        }
    }
}

#[cfg(target_os = "macos")]
pub use coremidi::*;
