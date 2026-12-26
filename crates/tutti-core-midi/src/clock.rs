//! The Mach host clock CoreMIDI timestamps its packets with.

#[cfg(target_os = "macos")]
mod coremidi {
    use crate::error::{Error, Operation};
    use mach2::kern_return::KERN_SUCCESS;
    use mach2::mach_time::{mach_absolute_time, mach_timebase_info, mach_timebase_info_data_t};
    use std::sync::OnceLock;
    use std::time::Duration;

    /// A time on the Mach host clock, in ticks: what Core MIDI stamps its packets with.
    ///
    /// It is a `MIDITimeStamp`, the value of `mach_absolute_time`. A tick is not a nanosecond:
    /// [`Timebase`] holds the ratio.
    ///
    /// On receive, the value is the packet's own timestamp, and 0 is a time like any other
    /// (`MIDIReceivedEventList` does not read it as "now"). Only
    /// [`Output::send`](crate::Output::send) reads "now": it sends with 0, which `MIDISendEventList`
    /// reads that way.
    ///
    /// # Examples
    ///
    /// ```
    /// use tutti_core_midi::HostTime;
    ///
    /// let before = HostTime::now();
    /// assert!(HostTime::now() >= before);
    /// assert_eq!(HostTime::new(480).get(), 480);
    /// ```
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct HostTime(u64);

    impl HostTime {
        /// Creates the host time of `ticks` ticks.
        ///
        /// See [`HostTime`](Self) for an example.
        #[must_use]
        pub const fn new(ticks: u64) -> Self {
            Self(ticks)
        }

        /// Returns the ticks.
        ///
        /// See [`HostTime`](Self) for an example.
        #[must_use]
        pub const fn get(self) -> u64 {
            self.0
        }

        /// Returns the host clock's time now (`mach_absolute_time`).
        ///
        /// It does not allocate, so you can call it in a Core MIDI callback. See [`HostTime`] for an
        /// example.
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

    /// The length of a host clock tick, as a ratio: `nanos = ticks * numer / denom`.
    ///
    /// Both conversions round down, so a time converted forth and back can come out earlier by up to
    /// one tick. At Apple Silicon's ratio of 125/3 a tick is 41.67 ns, and 1 ns is 0 ticks.
    ///
    /// # Examples
    ///
    /// A time half a second from now, to send a message later:
    ///
    /// ```
    /// use std::time::Duration;
    /// use tutti_core_midi::{HostTime, Timebase};
    ///
    /// # fn main() -> Result<(), tutti_core_midi::Error> {
    /// let timebase = Timebase::current()?;
    /// let half = Duration::from_millis(500);
    /// let at = HostTime::new(HostTime::now().get() + timebase.to_host_time(half).get());
    /// // Rounding goes down, never up.
    /// assert!(timebase.to_duration(timebase.to_host_time(half)) <= half);
    /// # Ok(())
    /// # }
    /// ```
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

        /// Returns this machine's ratio (`mach_timebase_info`).
        ///
        /// It is read once and kept for the life of the process. The first read is a system call, which
        /// [`Client::new`](crate::Client::new) makes, so a callback of the client's ports does not.
        ///
        /// # Errors
        ///
        /// Returns [`Error::Os`] with `mach_timebase_info`'s `kern_return_t` when it is not
        /// `KERN_SUCCESS`, and [`Error::NoObject`] when it reports a denominator of 0. No ratio is assumed
        /// instead.
        pub fn current() -> Result<Self, Error> {
            static BASE: OnceLock<Result<Timebase, Error>> = OnceLock::new();
            BASE.get_or_init(|| {
                let mut info = mach_timebase_info_data_t { numer: 0, denom: 0 };
                // SAFETY: `info` is a valid out-pointer.
                let rc = unsafe { mach_timebase_info(&mut info) };
                Timebase::from_call(rc, info.numer, info.denom)
            })
            .clone()
        }

        /// What `mach_timebase_info` returned: its `kern_return_t` and the ratio it wrote.
        fn from_call(rc: i32, numer: u32, denom: u32) -> Result<Self, Error> {
            if rc != KERN_SUCCESS {
                return Err(Error::Os {
                    operation: Operation::MachTimebaseInfo,
                    code: rc,
                });
            }
            Self::new(numer, denom).ok_or(Error::NoObject(Operation::MachTimebaseInfo))
        }

        /// Returns `time` as the duration since the host clock's zero, rounded down to a nanosecond.
        ///
        /// A result past `u64::MAX` nanoseconds saturates. See [`Timebase`] for an example.
        #[must_use]
        pub fn to_duration(self, time: HostTime) -> Duration {
            let nanos = u128::from(time.get()) * u128::from(self.numer) / u128::from(self.denom);
            Duration::from_nanos(u64::try_from(nanos).unwrap_or(u64::MAX))
        }

        /// Returns the host time `duration` after the clock's zero, rounded down to a tick.
        ///
        /// It undoes [`to_duration`](Self::to_duration) exactly only where a tick is a whole number of
        /// nanoseconds. It saturates at `u64::MAX` ticks. See [`Timebase`] for an example.
        #[must_use]
        pub fn to_host_time(self, duration: Duration) -> HostTime {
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
            assert_eq!(base.to_duration(ticks(24_000_000)), Duration::from_secs(1));
            assert_eq!(base.to_duration(ticks(3)), Duration::from_nanos(125));
            // An uptime of years of ticks does not overflow the product.
            assert!(base.to_duration(ticks(u64::MAX)) > Duration::from_secs(1 << 30));
        }

        // `to_host_time` inverts `to_duration` at Apple Silicon's base: a second is 24 000 000
        // ticks, 125 ns is 3, and a duration saturates rather than wraps.
        #[test]
        fn to_host_time_inverts_to_duration_by_the_bases_ratio_of_nanoseconds() {
            let base = Timebase::new(125, 3).unwrap();
            assert_eq!(base.to_host_time(Duration::from_secs(1)), ticks(24_000_000));
            assert_eq!(base.to_host_time(Duration::from_nanos(125)), ticks(3));
            assert_eq!(
                base.to_host_time(base.to_duration(ticks(123_456_789))),
                ticks(123_456_789)
            );
            assert_eq!(base.to_host_time(Duration::MAX), ticks(u64::MAX));
            // `to_host_time` is `nanos * denom / numer`, pinned at Apple Silicon's 125/3 and
            // an Intel Mac's 1/1.
            assert_eq!(
                base.to_host_time(Duration::from_nanos(50_000_000_000)),
                ticks(1_200_000_000)
            );
            assert_eq!(
                base.to_host_time(Duration::from_nanos(49_990_000_000)),
                ticks(1_199_760_000)
            );
            let intel = Timebase::new(1, 1).unwrap();
            assert_eq!(
                intel.to_host_time(Duration::from_nanos(50_000_000_000)),
                ticks(50_000_000_000)
            );
        }

        // Both conversions round down: at 125/3 one tick is 41 ns (41.67 floored), and
        // a duration shorter than a tick is no ticks, so a time converted to a
        // duration and back can be a tick early.
        #[test]
        fn both_conversions_round_down() {
            let base = Timebase::new(125, 3).unwrap();
            assert_eq!(base.to_duration(ticks(1)), Duration::from_nanos(41));
            assert_eq!(base.to_host_time(Duration::from_nanos(41)), ticks(0));
            assert_eq!(base.to_host_time(base.to_duration(ticks(1))), ticks(0));
            assert_eq!(base.to_host_time(Duration::from_nanos(42)), ticks(1));
        }

        // A host time prints as its ticks, and converts from and to them.
        #[test]
        fn a_host_time_prints_and_converts_as_its_ticks() {
            assert_eq!(ticks(24_000_000).to_string(), "24000000 ticks");
            assert_eq!(HostTime::from(7), ticks(7));
            assert_eq!(u64::from(ticks(7)), 7);
            assert_eq!(u64::from(HostTime::from(u64::MAX)), u64::MAX);
        }

        // A base with no denominator cannot be built, so `to_duration` never divides by
        // zero.
        #[test]
        fn a_timebase_needs_a_denominator() {
            assert_eq!(Timebase::new(1, 0), None);
        }

        // A failed call is its status, and a ratio with no denominator is no ratio: no
        // base is assumed in their place.
        #[test]
        fn a_failed_read_is_an_error_and_no_assumed_ratio() {
            // `KERN_FAILURE` is 5.
            assert_eq!(
                Timebase::from_call(5, 125, 3),
                Err(Error::Os {
                    operation: Operation::MachTimebaseInfo,
                    code: 5
                })
            );
            assert_eq!(
                Timebase::from_call(0, 125, 0),
                Err(Error::NoObject(Operation::MachTimebaseInfo))
            );
            assert_eq!(
                Timebase::from_call(0, 125, 3),
                Ok(Timebase::new(125, 3).unwrap())
            );
        }

        // The machine's base reads a positive duration for the clock's reading.
        #[test]
        fn the_machines_base_is_usable() {
            let base = Timebase::current().expect("mach_timebase_info");
            assert!(base.to_duration(HostTime::now()) > Duration::ZERO);
        }
    }
}

#[cfg(target_os = "macos")]
pub use coremidi::*;
